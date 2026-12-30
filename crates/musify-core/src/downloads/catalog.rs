//! The downloads of one server as they are shown: tracks with their state and progress, and the
//! downloaded collections. Built from the database listing and kept up to date by the manager's
//! updates; reading it never touches the disk.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::model::Track;
use crate::settings::QualityPreset;

use super::collections::CollectionKind;
use super::manager::{DownloadUpdate, ListedTrack, Listing};
use super::specs::CollectionSnapshot;
use super::store::{self, CollectionRow};

/// State of one downloaded (or downloading) track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DownloadState {
    Queued,
    Downloading,
    Done,
    Failed,
}

impl DownloadState {
    fn parse(state: &str) -> Option<Self> {
        match state {
            store::STATE_QUEUED => Some(Self::Queued),
            store::STATE_DOWNLOADING => Some(Self::Downloading),
            store::STATE_DONE => Some(Self::Done),
            store::STATE_FAILED => Some(Self::Failed),
            _ => None,
        }
    }
}

/// The name of a quality preset in the database and in the names of partial files.
pub(crate) fn preset_name(preset: QualityPreset) -> &'static str {
    match preset {
        QualityPreset::Original => "original",
        QualityPreset::High => "high",
        QualityPreset::Normal => "normal",
        QualityPreset::Low => "low",
    }
}

/// Unknown names fall back to the original file.
pub(crate) fn preset_of(name: &str) -> QualityPreset {
    QualityPreset::ALL
        .into_iter()
        .find(|p| preset_name(*p) == name)
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct DownloadEntry {
    pub track: Arc<Track>,
    pub state: DownloadState,
    pub quality: QualityPreset,
    /// Downloaded on its own, not only as part of an album, playlist or the favorites.
    pub individual: bool,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub error: Option<String>,
    /// Absolute path of the finished file.
    pub path: Option<PathBuf>,
    pub size_bytes: u64,
    /// Ms since the epoch.
    pub added_at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CollectionEntry {
    pub kind: CollectionKind,
    pub item_id: String,
    pub name: String,
    pub snapshot: CollectionSnapshot,
    pub track_ids: Vec<String>,
    pub added_at: i64,
    pub synced_at: Option<i64>,
}

/// What an update did.
#[derive(Debug, PartialEq)]
pub(crate) enum Applied {
    /// It was about a track that is not listed.
    Ignored,
    Changed,
    /// The download of this track just finished.
    Finished(Arc<Track>, PathBuf),
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Catalog {
    /// Track id → entry, with its place in the order of adding.
    entries: HashMap<String, (u64, DownloadEntry)>,
    collections: Vec<CollectionEntry>,
    next: u64,
}

/// Rows with a damaged snapshot are left out.
fn entry_from_row(listed: ListedTrack) -> Option<DownloadEntry> {
    let ListedTrack { row, absolute_path } = listed;
    let track: Track = serde_json::from_str(&row.track_json).ok()?;
    if track.id.is_empty() {
        return None;
    }
    let state = DownloadState::parse(&row.state)?;
    let done = state == DownloadState::Done;
    let size = row.size_bytes.max(0) as u64;
    Some(DownloadEntry {
        track: Arc::new(track),
        state,
        quality: preset_of(&row.quality),
        individual: row.individual,
        bytes_done: if done { size } else { 0 },
        bytes_total: done.then_some(size),
        error: row.error,
        path: absolute_path.filter(|_| done).map(PathBuf::from),
        size_bytes: size,
        added_at: row.added_at,
    })
}

fn collection_from_row(row: CollectionRow) -> Option<CollectionEntry> {
    Some(CollectionEntry {
        kind: CollectionKind::parse(&row.kind)?,
        snapshot: serde_json::from_str(&row.json).ok()?,
        item_id: row.item_id,
        name: row.name,
        track_ids: row.track_ids,
        added_at: row.added_at,
        synced_at: row.synced_at,
    })
}

impl Catalog {
    pub fn from_listing(listing: Listing) -> Self {
        let mut catalog = Self::default();
        for listed in listing.tracks {
            let track_id = listed.row.track_id.clone();
            if let Some(entry) = entry_from_row(listed) {
                catalog.insert(track_id, entry);
            }
        }
        catalog.collections = listing
            .collections
            .into_iter()
            .filter_map(collection_from_row)
            .collect();
        catalog
    }

    /// Adds or replaces an entry; a replaced one keeps its place.
    fn insert(&mut self, track_id: String, entry: DownloadEntry) {
        let place = match self.entries.get(&track_id) {
            Some((place, _)) => *place,
            None => {
                self.next += 1;
                self.next
            }
        };
        self.entries.insert(track_id, (place, entry));
    }

    pub fn get(&self, track_id: &str) -> Option<&DownloadEntry> {
        self.entries.get(track_id).map(|(_, e)| e)
    }

    /// All entries in the order they were added.
    pub fn entries(&self) -> Vec<&DownloadEntry> {
        let mut slots: Vec<&(u64, DownloadEntry)> = self.entries.values().collect();
        slots.sort_unstable_by_key(|(place, _)| *place);
        slots.into_iter().map(|(_, e)| e).collect()
    }

    /// Finished tracks, oldest download first.
    pub fn done_entries(&self) -> Vec<&DownloadEntry> {
        let mut done = self.entries();
        done.retain(|e| e.state == DownloadState::Done);
        done.sort_by_key(|e| e.added_at);
        done
    }

    pub fn collections(&self) -> &[CollectionEntry] {
        &self.collections
    }

    pub fn collection(&self, kind: CollectionKind, item_id: &str) -> Option<&CollectionEntry> {
        self.collections
            .iter()
            .find(|c| c.kind == kind && c.item_id == item_id)
    }

    pub fn apply(&mut self, update: &DownloadUpdate) -> Applied {
        if update.state == "removed" {
            return match self.entries.remove(&update.track_id) {
                Some(_) => Applied::Changed,
                None => Applied::Ignored,
            };
        }
        // Updates for tracks that are not listed yet are picked up by the next load.
        let Some((_, entry)) = self.entries.get_mut(&update.track_id) else {
            return Applied::Ignored;
        };
        let Some(state) = DownloadState::parse(&update.state) else {
            return Applied::Ignored;
        };
        let was_done = entry.state == DownloadState::Done;
        let done = state == DownloadState::Done;
        entry.state = state;
        if done {
            entry.bytes_done = update.size_bytes;
            entry.bytes_total = Some(update.size_bytes);
            entry.size_bytes = update.size_bytes;
        } else {
            // A state change without numbers keeps what is known.
            if update.bytes_done > 0 {
                entry.bytes_done = update.bytes_done;
            }
            entry.bytes_total = update.bytes_total.or(entry.bytes_total);
        }
        entry.error = update
            .error
            .clone()
            .filter(|_| state == DownloadState::Failed);
        entry.path = update.path.as_ref().filter(|_| done).map(PathBuf::from);
        match &entry.path {
            Some(path) if !was_done => Applied::Finished(Arc::clone(&entry.track), path.clone()),
            _ => Applied::Changed,
        }
    }

    /// Shows tracks as queued right away, before the manager confirms.
    pub fn mark_queued(&mut self, tracks: &[Arc<Track>], quality: QualityPreset, individual: bool) {
        for track in tracks {
            let current = self.entries.get_mut(&track.id);
            if let Some((_, entry)) = &current
                && entry.state == DownloadState::Done
            {
                if individual && let Some((_, entry)) = current {
                    entry.individual = true;
                }
                continue;
            }
            let entry = DownloadEntry {
                track: Arc::clone(track),
                state: DownloadState::Queued,
                quality,
                individual: individual || current.as_ref().is_some_and(|(_, e)| e.individual),
                bytes_done: 0,
                bytes_total: None,
                error: None,
                path: None,
                size_bytes: 0,
                added_at: current.map_or_else(store::now_ms, |(_, e)| e.added_at),
            };
            self.insert(track.id.clone(), entry);
        }
    }

    pub fn put_collection(&mut self, entry: CollectionEntry) {
        match self
            .collections
            .iter_mut()
            .find(|c| c.kind == entry.kind && c.item_id == entry.item_id)
        {
            Some(existing) => *existing = entry,
            None => self.collections.push(entry),
        }
    }

    pub fn drop_collection(&mut self, kind: CollectionKind, item_id: &str) {
        self.collections
            .retain(|c| !(c.kind == kind && c.item_id == item_id));
    }

    pub fn drop_entries(&mut self, track_ids: &[String]) {
        for id in track_ids {
            self.entries.remove(id);
        }
    }

    pub fn set_individual(&mut self, track_id: &str, individual: bool) {
        if let Some((_, entry)) = self.entries.get_mut(track_id) {
            entry.individual = individual;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::testing::{albums, catalog, collection_row, track, track_row};

    fn update(track_id: &str, state: &str) -> DownloadUpdate {
        DownloadUpdate {
            server_id: "srv1".into(),
            track_id: track_id.into(),
            state: state.into(),
            bytes_done: 0,
            bytes_total: None,
            error: None,
            path: None,
            size_bytes: 0,
        }
    }

    #[test]
    fn loads_rows_and_snapshots_from_the_database_listing() {
        let snapshot = CollectionSnapshot::Album {
            album: crate::downloads::specs::AlbumSnapshot {
                album: albums().remove(0),
                ..Default::default()
            },
        };
        let c = catalog(
            vec![track_row(1, "done"), track_row(2, "queued")],
            vec![collection_row(
                "album",
                "al1",
                "Morning Static",
                &snapshot,
                &["t1", "t2"],
            )],
        );
        let done = c.get("t1").unwrap();
        assert_eq!(done.state, DownloadState::Done);
        assert!(done.path.as_ref().unwrap().ends_with("t1.flac"));
        let queued = c.get("t2").unwrap();
        assert_eq!(
            (queued.state, queued.path.clone()),
            (DownloadState::Queued, None)
        );
        let collection = c.collection(CollectionKind::Album, "al1").unwrap();
        assert_eq!(collection.track_ids, ["t1", "t2"]);
        assert_eq!(collection.snapshot, snapshot);
    }

    #[test]
    fn skips_rows_with_damaged_snapshots_instead_of_failing() {
        let mut broken = track_row(1, "done");
        broken.row.track_json = "{broken".into();
        let mut nameless = track_row(3, "done");
        nameless.row.track_json = "{}".into();
        let mut strange = collection_row(
            "album",
            "al1",
            "x",
            &CollectionSnapshot::Favorites { username: None },
            &[],
        );
        strange.json = "nope".into();
        let c = catalog(vec![broken, track_row(2, "done"), nameless], vec![strange]);
        let ids: Vec<&str> = c.entries().iter().map(|e| e.track.id.as_str()).collect();
        assert_eq!(ids, ["t2"]);
        assert!(c.collections().is_empty());
    }

    #[test]
    fn moves_a_track_from_queued_to_done_with_the_updates() {
        let mut c = Catalog::default();
        c.mark_queued(&[track(1)], QualityPreset::Original, true);
        let entry = c.get("t1").unwrap();
        assert_eq!(
            (entry.state, entry.individual),
            (DownloadState::Queued, true)
        );

        let mut progress = update("t1", "downloading");
        (progress.bytes_done, progress.bytes_total) = (40, Some(100));
        assert_eq!(c.apply(&progress), Applied::Changed);
        // A state change without numbers keeps them.
        assert_eq!(c.apply(&update("t1", "downloading")), Applied::Changed);
        let entry = c.get("t1").unwrap();
        assert_eq!(
            (entry.state, entry.bytes_done, entry.bytes_total),
            (DownloadState::Downloading, 40, Some(100))
        );

        let mut done = update("t1", "done");
        done.path = Some("D:/x/t1.flac".into());
        done.size_bytes = 100;
        assert_eq!(
            c.apply(&done),
            Applied::Finished(track(1), PathBuf::from("D:/x/t1.flac"))
        );
        // Telling it again (a new path after a move) is not another finish.
        assert_eq!(c.apply(&done), Applied::Changed);
        let entry = c.get("t1").unwrap();
        assert_eq!(
            (entry.state, entry.size_bytes, entry.path.clone()),
            (
                DownloadState::Done,
                100,
                Some(PathBuf::from("D:/x/t1.flac"))
            )
        );
    }

    #[test]
    fn records_failures_and_removals_and_ignores_unknown_tracks() {
        let mut c = Catalog::default();
        c.mark_queued(&[track(1), track(2)], QualityPreset::Original, false);
        let mut failed = update("t1", "failed");
        failed.error = Some("HTTP status 404".into());
        c.apply(&failed);
        c.apply(&update("t2", "removed"));
        let entry = c.get("t1").unwrap();
        assert_eq!(entry.state, DownloadState::Failed);
        assert_eq!(entry.error.as_deref(), Some("HTTP status 404"));
        assert!(entry.path.is_none());
        assert!(c.get("t2").is_none());
        assert_eq!(c.apply(&update("unknown", "done")), Applied::Ignored);
        assert_eq!(c.apply(&update("unknown", "removed")), Applied::Ignored);
    }

    #[test]
    fn keeps_a_finished_track_finished_when_it_is_queued_again() {
        let mut c = catalog(vec![track_row(1, "done")], vec![]);
        c.mark_queued(&[track(1)], QualityPreset::Low, true);
        let entry = c.get("t1").unwrap();
        assert_eq!(
            (entry.state, entry.individual, entry.quality),
            (DownloadState::Done, true, QualityPreset::Original)
        );
    }

    #[test]
    fn a_track_queued_again_keeps_its_place() {
        let mut c = catalog(vec![track_row(1, "failed"), track_row(2, "queued")], vec![]);
        c.mark_queued(&[track(1)], QualityPreset::High, false);
        let ids: Vec<&str> = c.entries().iter().map(|e| e.track.id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2"]);
        assert_eq!(c.get("t1").unwrap().added_at, 1_700_000_000_000);
        assert_eq!(c.get("t1").unwrap().error, None);
    }

    #[test]
    fn preset_names_round_trip() {
        for preset in QualityPreset::ALL {
            assert_eq!(preset_of(preset_name(preset)), preset);
            // The same names the settings are saved with.
            assert_eq!(
                serde_json::to_value(preset).unwrap(),
                serde_json::Value::from(preset_name(preset))
            );
        }
        assert_eq!(preset_of("lossy"), QualityPreset::Original);
    }
}
