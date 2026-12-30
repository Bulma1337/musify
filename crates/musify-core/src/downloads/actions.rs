//! What the user does with downloads: download and remove tracks and collections, cancel, retry,
//! and hand unfinished ones back to the manager after a restart. All of it blocks (database, files).

use std::sync::Arc;

use crate::model::{Track, Tracks};
use crate::provider::{self, MusicProvider};
use crate::settings::QualityPreset;

use super::catalog::{CollectionEntry, DownloadEntry, DownloadState, preset_name};
use super::collections::CollectionKind;
use super::manager::{CoverJob, EnqueueJob};
use super::paths::TrackLayout;
use super::specs::CollectionSpec;
use super::store::{self, CollectionInput, TrackKey};
use super::transfer::Source;
use super::{DownloadError, DownloadEvent, Downloads};

/// The size a cover is saved in: big enough for page headers and the player.
const COVER_SIZE: u32 = 1000;

/// Result of removing single downloads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub removed: Vec<String>,
    /// Still part of a downloaded album, playlist or the favorites.
    pub kept: Vec<String>,
}

/// Everything the manager needs for one track. The URL carries credentials: memory only.
pub fn build_job(
    provider: &dyn MusicProvider,
    track: &Track,
    individual: bool,
    quality: QualityPreset,
    disc_total: Option<u32>,
) -> provider::Result<EnqueueJob> {
    let preset = quality.quality();
    let server = provider.server();
    let allow_insecure_tls = server.allow_insecure_tls.unwrap_or(false);
    let source = provider.download_source(track, preset)?;
    let container = source.container.or_else(|| {
        if source.transcoded {
            preset.format.map(str::to_owned)
        } else {
            track.format.container.clone()
        }
    });
    let album_artist = track
        .album_artists
        .first()
        .or_else(|| track.artists.first());
    Ok(EnqueueJob {
        server_id: server.id.clone(),
        track_id: track.id.clone(),
        quality: preset_name(quality).into(),
        track_json: serde_json::to_string(track).unwrap_or_default(),
        individual,
        source: Source {
            url: source.url,
            headers: source.headers,
            allow_insecure_tls,
        },
        layout: TrackLayout {
            server_name: server.name.clone(),
            album_artist: album_artist.map(|a| a.name.clone()).unwrap_or_default(),
            album: track
                .album
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            title: track.title.clone(),
            disc_number: track.disc_number,
            track_number: track.track_number,
            disc_total,
        },
        container,
        cover: track.cover.as_ref().map(|cover| CoverJob {
            cover_ref: cover.clone(),
            source: Source {
                url: provider.cover_url(cover, Some(COVER_SIZE)),
                headers: Vec::new(),
                allow_insecure_tls,
            },
        }),
    })
}

/// The number of discs as far as the tracks tell.
fn disc_total(tracks: &[Arc<Track>]) -> Option<u32> {
    tracks
        .iter()
        .filter_map(|t| t.disc_number)
        .max()
        .filter(|max| *max > 0)
}

impl Downloads {
    /// Downloads single tracks (the context menu action).
    pub fn download_tracks(
        &self,
        provider: &dyn MusicProvider,
        tracks: &[Arc<Track>],
    ) -> Result<(), DownloadError> {
        if tracks.is_empty() {
            return Ok(());
        }
        let server_id = &provider.server().id;
        let quality = self.download_quality();
        let jobs = tracks
            .iter()
            .map(|t| build_job(provider, t, true, quality, None))
            .collect::<provider::Result<Vec<_>>>()?;
        let _op = self.shared.ops.lock();
        self.load_locked(server_id, false)?;
        self.edit(server_id, |c| c.mark_queued(tracks, quality, true));
        self.announce_tracks(server_id, tracks.iter().map(|t| t.id.clone()).collect());
        if let Err(e) = self.shared.manager.enqueue(jobs) {
            // Show the truth again: some may have been queued before it failed.
            self.load_locked(server_id, true)?;
            return Err(e.into());
        }
        Ok(())
    }

    /// Removes the individual download of tracks. Tracks that a downloaded album, playlist or the
    /// favorites still contain stay; the result lists them.
    pub fn remove_track_downloads(
        &self,
        server_id: &str,
        track_ids: &[String],
    ) -> Result<Removed, DownloadError> {
        let _op = self.shared.ops.lock();
        let mut result = Removed::default();
        for id in track_ids {
            if self
                .shared
                .manager
                .remove_individual(&TrackKey::new(server_id, id))?
            {
                result.removed.push(id.clone());
            } else {
                result.kept.push(id.clone());
            }
        }
        self.shared.manager.flush();
        self.edit(server_id, |c| {
            c.drop_entries(&result.removed);
            for id in &result.kept {
                c.set_individual(id, false);
            }
        });
        self.announce_tracks(server_id, track_ids.to_vec());
        Ok(result)
    }

    /// Stops and deletes downloads that are queued, running or failed, whatever collection they
    /// belong to (cancel on the downloads page).
    pub fn cancel_downloads(
        &self,
        server_id: &str,
        track_ids: &[String],
    ) -> Result<(), DownloadError> {
        let _op = self.shared.ops.lock();
        let keys: Vec<TrackKey> = track_ids
            .iter()
            .map(|id| TrackKey::new(server_id, id))
            .collect();
        self.shared.manager.remove_tracks(&keys)?;
        // The removals arrive before anything can queue these tracks again.
        self.shared.manager.flush();
        self.edit(server_id, |c| c.drop_entries(track_ids));
        self.announce_tracks(server_id, track_ids.to_vec());
        Ok(())
    }

    /// Queues a failed download again.
    pub fn retry(&self, provider: &dyn MusicProvider, track_id: &str) -> Result<(), DownloadError> {
        let entry = self.entry(&provider.server().id, track_id);
        self.retry_entries(provider, entry.into_iter().collect())
    }

    /// Queues all failed downloads again.
    pub fn retry_all_failed(&self, provider: &dyn MusicProvider) -> Result<(), DownloadError> {
        let mut failed = self.entries(&provider.server().id);
        failed.retain(|e| e.state == DownloadState::Failed);
        self.retry_entries(provider, failed)
    }

    /// After a restart unfinished downloads are queued in the database but nothing is running:
    /// builds their sources again and hands them to the manager.
    pub fn resume_pending(&self, provider: &dyn MusicProvider) -> Result<(), DownloadError> {
        let server_id = &provider.server().id;
        self.load(server_id)?;
        let mut pending = self.entries(server_id);
        pending.retain(|e| matches!(e.state, DownloadState::Queued | DownloadState::Downloading));
        self.retry_entries(provider, pending)
    }

    fn retry_entries(
        &self,
        provider: &dyn MusicProvider,
        mut entries: Vec<DownloadEntry>,
    ) -> Result<(), DownloadError> {
        let server_id = &provider.server().id;
        let _op = self.shared.ops.lock();
        // Cancelled while waiting for the lock: stays cancelled.
        entries.retain(|e| self.state_of(server_id, &e.track.id).is_some());
        if entries.is_empty() {
            return Ok(());
        }
        let jobs = entries
            .iter()
            .map(|e| {
                // The quality it was asked for, not today's setting.
                build_job(provider, &e.track, e.individual, e.quality, None)
            })
            .collect::<provider::Result<Vec<_>>>()?;
        self.edit(server_id, |c| {
            for e in &entries {
                c.mark_queued(std::slice::from_ref(&e.track), e.quality, e.individual);
            }
        });
        self.announce_tracks(
            server_id,
            entries.iter().map(|e| e.track.id.clone()).collect(),
        );
        if let Err(e) = self.shared.manager.enqueue(jobs) {
            self.load_locked(server_id, true)?;
            return Err(e.into());
        }
        Ok(())
    }

    /// Downloads (or updates) an album, playlist or the favorites.
    pub fn download_collection(
        &self,
        provider: &dyn MusicProvider,
        spec: &CollectionSpec,
    ) -> Result<(), DownloadError> {
        let _op = self.shared.ops.lock();
        self.download_collection_locked(provider, spec)
    }

    /// `download_collection` for callers that hold `ops`.
    pub(super) fn download_collection_locked(
        &self,
        provider: &dyn MusicProvider,
        spec: &CollectionSpec,
    ) -> Result<(), DownloadError> {
        let server_id = &provider.server().id;
        self.load_locked(server_id, false)?;
        let quality = self.download_quality();
        let discs = match spec.kind {
            CollectionKind::Album => disc_total(&spec.tracks),
            CollectionKind::Playlist | CollectionKind::Favorites => None,
        };
        let wanted: Tracks = spec
            .tracks
            .iter()
            .filter(|t| self.state_of(server_id, &t.id) != Some(DownloadState::Done))
            .cloned()
            .collect();
        let previous = self.collection(server_id, spec.kind, &spec.item_id);
        let jobs = wanted
            .iter()
            .map(|t| build_job(provider, t, false, quality, discs))
            .collect::<provider::Result<Vec<_>>>()?;
        let track_ids: Vec<String> = spec.tracks.iter().map(|t| t.id.clone()).collect();
        let input = CollectionInput {
            server_id: server_id.clone(),
            kind: spec.kind.as_str().into(),
            item_id: spec.item_id.clone(),
            name: spec.name.clone(),
            json: serde_json::to_string(&spec.snapshot)
                .map_err(|e| DownloadError::Failed(e.to_string()))?,
            track_ids: track_ids.clone(),
        };
        let now = store::now_ms();
        let entry = CollectionEntry {
            kind: spec.kind,
            item_id: spec.item_id.clone(),
            name: spec.name.clone(),
            snapshot: spec.snapshot.clone(),
            track_ids,
            added_at: previous.as_ref().map_or(now, |p| p.added_at),
            synced_at: Some(now),
        };
        self.edit(server_id, |c| {
            c.mark_queued(&wanted, quality, false);
            c.put_collection(entry);
        });
        self.announce_listing(server_id);
        if let Err(e) = self.shared.manager.set_collection(input, jobs) {
            // Reload the truth from the database.
            self.load_locked(server_id, true)?;
            return Err(e.into());
        }
        // An update may have deleted tracks that dropped out of the collection.
        if previous.is_some() {
            self.shared.manager.flush();
            self.load_locked(server_id, true)?;
        }
        Ok(())
    }

    /// Removes a downloaded collection; tracks that something else keeps stay.
    pub fn remove_collection_download(
        &self,
        server_id: &str,
        kind: CollectionKind,
        item_id: &str,
    ) -> Result<(), DownloadError> {
        let _op = self.shared.ops.lock();
        self.shared
            .manager
            .remove_collection(server_id, kind.as_str(), item_id)?;
        self.shared.manager.flush();
        self.edit(server_id, |c| c.drop_collection(kind, item_id));
        self.load_locked(server_id, true)
    }

    /// Deletes every download of every server.
    pub fn remove_all(&self) -> Result<(), DownloadError> {
        self.cancel_scheduled_syncs();
        let _op = self.shared.ops.lock();
        let result = self.shared.manager.remove_all();
        self.shared.manager.flush();
        // Also after a failure: what is left is shown.
        self.reload_loaded();
        result.map_err(DownloadError::from)
    }

    fn announce_tracks(&self, server_id: &str, track_ids: Vec<String>) {
        self.emit(DownloadEvent::Tracks {
            server_id: server_id.to_owned(),
            track_ids,
        });
    }

    fn announce_listing(&self, server_id: &str) {
        self.emit(DownloadEvent::Listing {
            server_id: server_id.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::specs::{album_spec, favorites_spec};
    use crate::downloads::testing::{FakeProvider, Fixture, albums, track, tracks};
    use crate::provider::ErrorKind;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_job_describes_the_track_its_source_and_where_the_file_belongs() {
        let provider = FakeProvider::new();
        let job = build_job(&provider, &track(1), true, QualityPreset::Original, None).unwrap();
        assert_eq!(
            (job.server_id.as_str(), job.track_id.as_str()),
            ("srv1", "t1")
        );
        assert_eq!((job.quality.as_str(), job.individual), ("original", true));
        assert_eq!(job.source.url, "http://test.local/download/t1");
        assert!(job.source.headers.is_empty() && !job.source.allow_insecure_tls);
        assert_eq!(job.layout.server_name, "Test Server");
        assert_eq!(job.layout.album_artist, "Aurora Lane");
        assert_eq!(job.layout.album, "Morning Static");
        assert_eq!(job.layout.title, "Song 1");
        assert_eq!(
            (job.layout.disc_number, job.layout.track_number),
            (Some(1), Some(1))
        );
        assert_eq!(job.container.as_deref(), Some("flac"));
        let cover = job.cover.unwrap();
        assert_eq!(cover.cover_ref, "al1");
        assert_eq!(cover.source.url, "http://test.local/cover/al1?size=1000");
        // The stored snapshot keeps the credentials out.
        assert!(!job.track_json.contains("http://test.local/download"));
        let stored: Track = serde_json::from_str(&job.track_json).unwrap();
        assert_eq!(stored, *track(1));
    }

    #[test]
    fn a_transcoded_job_expects_the_format_of_the_preset() {
        let provider = FakeProvider::new();
        let job = build_job(&provider, &track(1), false, QualityPreset::High, None).unwrap();
        assert_eq!(job.container.as_deref(), Some("opus"));
    }

    #[test]
    fn a_job_passes_the_tls_exception_of_the_server_along() {
        let mut provider = FakeProvider::new();
        provider.server.allow_insecure_tls = Some(true);
        let job = build_job(&provider, &track(1), false, QualityPreset::Original, None).unwrap();
        assert!(job.source.allow_insecure_tls);
        assert!(job.cover.unwrap().source.allow_insecure_tls);
    }

    #[test]
    fn tracks_are_queued_as_individual_downloads_in_the_chosen_quality() {
        let f = Fixture::new();
        f.downloads.set_download_quality(QualityPreset::High);
        f.downloads
            .download_tracks(&f.provider, &tracks(&[1, 2]))
            .unwrap();
        let jobs: Vec<(String, bool, String)> = f
            .waiting()
            .into_iter()
            .map(|j| (j.track_id, j.individual, j.quality))
            .collect();
        assert_eq!(
            jobs,
            [
                ("t1".to_string(), true, "high".to_string()),
                ("t2".to_string(), true, "high".to_string()),
            ]
        );
        let entry = f.downloads.entry("srv1", "t1").unwrap();
        assert_eq!(
            (entry.state, entry.individual, entry.quality),
            (DownloadState::Queued, true, QualityPreset::High)
        );
    }

    #[test]
    fn the_listed_entries_are_taken_back_when_the_manager_refuses() {
        let f = Fixture::new();
        f.downloads.load("srv1").unwrap();
        f.downloads.shared.manager.hold_as_moving(true);
        assert_eq!(
            f.downloads.download_tracks(&f.provider, &tracks(&[1])),
            Err(DownloadError::Moving)
        );
        assert!(f.downloads.entry("srv1", "t1").is_none());
    }

    #[test]
    fn nothing_is_queued_when_the_server_cannot_be_reached() {
        let f = Fixture::new();
        f.provider.fail("download_source", ErrorKind::Network, None);
        let result = f.downloads.download_tracks(&f.provider, &tracks(&[1]));
        assert!(matches!(result, Err(DownloadError::Provider(_))));
        assert!(f.waiting().is_empty());
    }

    #[test]
    fn removing_reports_which_tracks_stay_because_a_collection_holds_them() {
        let f = Fixture::new();
        f.seed_done(1, true);
        f.seed_done(2, false);
        f.seed_collection("playlist", "pl1", &["t2"]);
        f.downloads.load("srv1").unwrap();

        let result = f
            .downloads
            .remove_track_downloads("srv1", &ids(&["t1", "t2"]))
            .unwrap();

        assert_eq!(
            result,
            Removed {
                removed: ids(&["t1"]),
                kept: ids(&["t2"])
            }
        );
        assert!(f.downloads.entry("srv1", "t1").is_none());
        assert!(!f.downloads.entry("srv1", "t2").unwrap().individual);
    }

    #[test]
    fn downloading_an_album_queues_only_the_tracks_that_are_not_there_yet() {
        let f = Fixture::new();
        f.seed_done(4, false);
        let detail = f.provider.album("al2").unwrap(); // t4, t5 on disc 1, t6 on disc 2

        f.downloads
            .download_collection(&f.provider, &album_spec(detail))
            .unwrap();

        let jobs = f.waiting();
        let queued: Vec<&str> = jobs.iter().map(|j| j.track_id.as_str()).collect();
        assert_eq!(queued, ["t5", "t6"]);
        // Collection downloads are not "individual"; the disc count lets file names carry the disc.
        assert!(
            jobs.iter()
                .all(|j| !j.individual && j.layout.disc_total == Some(2))
        );
        let collection = f
            .downloads
            .collection("srv1", CollectionKind::Album, "al2")
            .unwrap();
        assert_eq!(collection.name, "Night Drive");
        assert_eq!(collection.track_ids, ids(&["t4", "t5", "t6"]));
        assert_eq!(
            f.downloads.state_of("srv1", "t5"),
            Some(DownloadState::Queued)
        );
        assert_eq!(
            f.downloads.state_of("srv1", "t4"),
            Some(DownloadState::Done)
        );
        let status = f
            .downloads
            .collection_status("srv1", CollectionKind::Album, "al2");
        assert_eq!((status.total, status.done, status.active), (3, 1, 2));
    }

    #[test]
    fn the_favorites_are_registered_under_a_fixed_id() {
        let f = Fixture::new();
        let spec = favorites_spec(tracks(&[4, 8]), "Favorites", Some("tester"));
        f.downloads.download_collection(&f.provider, &spec).unwrap();
        f.downloads.reload("srv1").unwrap();
        let collection = f
            .downloads
            .collection(
                "srv1",
                CollectionKind::Favorites,
                crate::downloads::FAVORITES_ID,
            )
            .unwrap();
        assert_eq!(collection.track_ids, ids(&["t4", "t8"]));
        assert_eq!(collection.snapshot, spec.snapshot);
    }

    #[test]
    fn removing_a_collection_drops_the_registration() {
        let f = Fixture::new();
        let spec = album_spec(crate::model::AlbumDetail {
            album: albums().remove(0),
            ..Default::default()
        });
        f.downloads.download_collection(&f.provider, &spec).unwrap();
        f.downloads
            .remove_collection_download("srv1", CollectionKind::Album, "al1")
            .unwrap();
        assert!(f.downloads.collections("srv1").is_empty());
    }

    #[test]
    fn a_failed_track_is_queued_again_with_its_original_settings() {
        let f = Fixture::new();
        f.seed_failed(1, "low", true);
        f.downloads.load("srv1").unwrap();
        f.downloads.retry(&f.provider, "t1").unwrap();
        let jobs = f.waiting();
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            (
                jobs[0].track_id.as_str(),
                jobs[0].individual,
                jobs[0].quality.as_str()
            ),
            ("t1", true, "low")
        );
        assert_eq!(
            f.downloads.state_of("srv1", "t1"),
            Some(DownloadState::Queued)
        );
        // A track that is not listed is nothing to retry.
        f.downloads.retry(&f.provider, "t9").unwrap();
        assert_eq!(f.waiting().len(), 1);
    }

    #[test]
    fn unfinished_downloads_are_handed_to_the_manager_again_after_a_restart() {
        let f = Fixture::new();
        f.seed_done(1, false);
        f.seed_queued(2, false);
        f.seed_failed(3, "original", false);
        f.downloads.resume_pending(&f.provider).unwrap();
        let queued: Vec<String> = f.waiting().into_iter().map(|j| j.track_id).collect();
        assert_eq!(queued, ids(&["t2"]));
    }

    #[test]
    fn cancelling_drops_the_entry_and_the_job() {
        let f = Fixture::new();
        f.downloads
            .download_tracks(&f.provider, &tracks(&[1, 2]))
            .unwrap();
        f.downloads.cancel_downloads("srv1", &ids(&["t1"])).unwrap();
        assert!(f.downloads.entry("srv1", "t1").is_none());
        assert_eq!(f.waiting().len(), 1);
        f.downloads.remove_all().unwrap();
        assert!(f.downloads.entries("srv1").is_empty());
        assert!(!f.downloads.is_busy());
    }

    #[test]
    fn changes_are_announced_to_subscribers() {
        let f = Fixture::new();
        let events = f.downloads.subscribe();
        f.downloads
            .download_tracks(&f.provider, &tracks(&[1]))
            .unwrap();
        let seen: Vec<DownloadEvent> = events.try_iter().collect();
        assert!(seen.contains(&DownloadEvent::Listing {
            server_id: "srv1".into()
        }));
        assert!(seen.contains(&DownloadEvent::Tracks {
            server_id: "srv1".into(),
            track_ids: ids(&["t1"]),
        }));
    }
}
