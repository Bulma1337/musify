//! What the pages derive from the downloads of a server: how far a collection is, the summary of the
//! queue, the sidebar entry of a downloaded collection and the size format.

use crate::model::CoverRef;

use super::catalog::{Catalog, CollectionEntry, DownloadEntry, DownloadState};
use super::specs::CollectionSnapshot;

/// What can be downloaded as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CollectionKind {
    Album,
    Playlist,
    /// The favorite tracks (one per server, id [`super::FAVORITES_ID`]).
    Favorites,
}

impl CollectionKind {
    /// The name in the database.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Playlist => "playlist",
            Self::Favorites => "favorites",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Album, Self::Playlist, Self::Favorites]
            .into_iter()
            .find(|k| k.as_str() == name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CollectionStatus {
    /// The collection is registered for download (even if its tracks are still coming in).
    pub registered: bool,
    pub total: usize,
    pub done: usize,
    pub failed: usize,
    /// Tracks still queued or downloading.
    pub active: usize,
    /// 0…1 over all tracks, counting partial progress of running downloads.
    pub progress: f64,
}

/// The share of a running download that is on disk.
fn fraction(entry: &DownloadEntry) -> f64 {
    match entry.bytes_total {
        Some(total) if entry.state == DownloadState::Downloading && total > 0 => {
            (entry.bytes_done as f64 / total as f64).min(1.0)
        }
        _ => 0.0,
    }
}

pub(crate) fn collection_status(
    catalog: &Catalog,
    kind: CollectionKind,
    item_id: &str,
) -> CollectionStatus {
    let Some(collection) = catalog.collection(kind, item_id) else {
        return CollectionStatus::default();
    };
    let mut status = CollectionStatus {
        registered: true,
        total: collection.track_ids.len(),
        ..CollectionStatus::default()
    };
    let mut progress = 0.0;
    for entry in collection.track_ids.iter().filter_map(|id| catalog.get(id)) {
        match entry.state {
            DownloadState::Done => {
                status.done += 1;
                progress += 1.0;
            }
            DownloadState::Failed => status.failed += 1,
            DownloadState::Queued | DownloadState::Downloading => {
                status.active += 1;
                progress += fraction(entry);
            }
        }
    }
    // An empty collection is complete.
    status.progress = if status.total > 0 {
        progress / status.total as f64
    } else {
        1.0
    };
    status
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DownloadSummary {
    pub active: usize,
    pub failed: usize,
    pub done: usize,
    /// Size of the finished files.
    pub done_bytes: u64,
    /// 0…1 over everything queued or running.
    pub progress: f64,
}

pub fn summarize<'a>(entries: impl IntoIterator<Item = &'a DownloadEntry>) -> DownloadSummary {
    let mut summary = DownloadSummary::default();
    let mut progress = 0.0;
    for entry in entries {
        match entry.state {
            DownloadState::Done => {
                summary.done += 1;
                summary.done_bytes += entry.size_bytes;
            }
            DownloadState::Failed => summary.failed += 1,
            DownloadState::Queued | DownloadState::Downloading => {
                summary.active += 1;
                progress += fraction(entry);
            }
        }
    }
    if summary.active > 0 {
        summary.progress = progress / summary.active as f64;
    }
    summary
}

/// A downloaded collection as the sidebar shows it under "Downloaded" (also offline). The UI turns
/// this into its texts and routes.
#[derive(Clone, Debug, PartialEq)]
pub struct LibraryItem {
    /// Stable list key: `liked`, `p:<id>` or `al:<id>`.
    pub key: String,
    pub kind: CollectionKind,
    pub item_id: String,
    pub title: String,
    /// The playlist's owner or the album's artists; empty when unknown.
    pub owner: String,
    pub track_count: usize,
    pub cover: Option<CoverRef>,
    /// ISO date used for sorting.
    pub date: Option<String>,
    pub read_only: bool,
}

pub fn library_item(c: &CollectionEntry) -> LibraryItem {
    let mut item = LibraryItem {
        key: "liked".into(),
        kind: c.kind,
        item_id: c.item_id.clone(),
        title: c.name.clone(),
        owner: String::new(),
        track_count: c.track_ids.len(),
        cover: None,
        date: None,
        read_only: false,
    };
    match &c.snapshot {
        CollectionSnapshot::Favorites { .. } => {}
        CollectionSnapshot::Playlist { playlist } => {
            item.key = format!("p:{}", c.item_id);
            item.owner = playlist.owner.clone().unwrap_or_default();
            item.cover = playlist.cover.clone();
            item.date = playlist
                .changed_at
                .clone()
                .or_else(|| playlist.created_at.clone());
            item.read_only = true;
        }
        CollectionSnapshot::Album { album } => {
            item.key = format!("al:{}", c.item_id);
            item.owner = album.album.artist_line.clone();
            item.cover = album.album.cover.clone();
            item.date = super::specs::iso_date(c.added_at);
        }
    }
    item
}

/// Percent (0–100, rounded) of a 0…1 fraction.
pub fn percent(fraction: f64) -> u8 {
    (fraction * 100.0).round().clamp(0.0, 100.0) as u8
}

const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// `1.5 GB`, `320 KB` …; `number(value, max_fraction_digits)` formats the number for the UI
/// language.
pub fn format_bytes(bytes: u64, number: impl FnOnce(f64, usize) -> String) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if unit == 0 || value >= 100.0 { 0 } else { 1 };
    format!("{} {}", number(value, digits), UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::manager::DownloadUpdate;
    use crate::downloads::testing::{catalog, collection_row, playlist, track, track_row};

    fn progress(track_id: &str, done: u64, total: u64) -> DownloadUpdate {
        DownloadUpdate {
            server_id: "srv1".into(),
            track_id: track_id.into(),
            state: "downloading".into(),
            bytes_done: done,
            bytes_total: Some(total),
            error: None,
            path: None,
            size_bytes: 0,
        }
    }

    #[test]
    fn derives_the_status_of_a_collection_counting_partial_progress() {
        let snapshot = CollectionSnapshot::Playlist {
            playlist: playlist().playlist,
        };
        let mut c = catalog(
            vec![
                track_row(1, "done"),
                track_row(2, "downloading"),
                track_row(3, "failed"),
                track_row(4, "queued"),
            ],
            vec![collection_row(
                "playlist",
                "pl1",
                "Road Trip",
                &snapshot,
                &["t1", "t2", "t3", "t4"],
            )],
        );
        c.apply(&progress("t2", 50, 100));
        let status = collection_status(&c, CollectionKind::Playlist, "pl1");
        assert!(status.registered);
        assert_eq!(
            (status.total, status.done, status.failed, status.active),
            (4, 1, 1, 2)
        );
        assert!((status.progress - (1.0 + 0.5) / 4.0).abs() < 1e-9);
        assert!(!collection_status(&c, CollectionKind::Album, "nope").registered);
    }

    #[test]
    fn summarizes_the_queue_for_the_title_bar() {
        let mut c = catalog(
            vec![
                track_row(1, "done"),
                track_row(2, "downloading"),
                track_row(3, "failed"),
            ],
            vec![],
        );
        c.apply(&progress("t2", 25, 100));
        assert_eq!(
            summarize(c.entries()),
            DownloadSummary {
                done: 1,
                done_bytes: 30_000_000,
                failed: 1,
                active: 1,
                progress: 0.25,
            }
        );
        let done: Vec<&str> = c
            .done_entries()
            .iter()
            .map(|e| e.track.id.as_str())
            .collect();
        assert_eq!(done, [track(1).id.as_str()]);
    }

    #[test]
    fn formats_sizes_with_one_decimal_below_a_hundred() {
        let number = |value: f64, digits: usize| {
            let text = format!("{value:.digits$}");
            text.strip_suffix(".0").map(str::to_owned).unwrap_or(text)
        };
        assert_eq!(format_bytes(0, number), "0 B");
        assert_eq!(format_bytes(1023, number), "1023 B");
        assert_eq!(format_bytes(1536, number), "1.5 KB");
        assert_eq!(format_bytes(10 * 1024, number), "10 KB");
        assert_eq!(format_bytes(100 * 1024 * 1024 + 500_000, number), "100 MB");
        assert_eq!(format_bytes(3 << 30, number), "3 GB");
        assert_eq!((percent(0.256), percent(-1.0), percent(2.0)), (26, 0, 100));
    }

    #[test]
    fn describes_downloaded_collections_for_the_sidebar() {
        let playlist = playlist().playlist;
        let c = catalog(
            vec![],
            vec![collection_row(
                "playlist",
                "pl1",
                "Road Trip",
                &CollectionSnapshot::Playlist { playlist },
                &["t1"],
            )],
        );
        let item = library_item(&c.collections()[0]);
        assert_eq!(item.key, "p:pl1");
        assert_eq!(
            (item.owner.as_str(), item.date.as_deref(), item.read_only),
            ("tester", Some("2026-03-01T00:00:00Z"), true)
        );
    }
}
