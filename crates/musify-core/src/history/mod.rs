//! Local listening history: what was played, the statistics over it and the pure maths behind the
//! Stats page (ranges, calendar, months).
//!
//! Rows hold server id, item ids and a metadata snapshot, never URLs or credentials. They live in
//! the `play_history` table of `musify.db`, so everything here that touches [`History`] blocks and
//! belongs on an I/O thread.

pub mod heatmap;
pub mod months;
mod queries;
pub mod ranges;
pub mod recorder;
pub mod store;

pub use store::{History, HistoryError};

use crate::auto_playlists::{AutoEntry, resolve_tracks};
use crate::model::Tracks;
use crate::provider::MusicProvider;

/// One finished playback, as stored. Times are Unix ms (UTC).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayRecord {
    pub server_id: String,
    pub track_id: String,
    pub started_at: i64,
    /// Time actually heard (pauses excluded, seeks not counted).
    pub played_ms: u64,
    pub duration_ms: u64,
    pub completed: bool,
    /// Not completed and not counted as a play.
    pub skipped: bool,
    /// Counts as a play by the scrobble rule.
    pub counted: bool,
    pub context_type: Option<String>,
    pub context_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub genre: Option<String>,
    pub cover: Option<String>,
    /// Local UTC offset in minutes when the track was played.
    pub tz_offset_min: i32,
}

/// One entry of a top list. The meaning of `id`/`title` depends on the list:
/// track (track id, title), artist (artist id, name), album (album id, name), genre (-, name).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatRow {
    pub id: Option<String>,
    pub title: String,
    pub artist: Option<String>,
    pub artist_id: Option<String>,
    pub album: Option<String>,
    pub album_id: Option<String>,
    pub genre: Option<String>,
    pub cover: Option<String>,
    pub plays: u64,
    pub played_ms: u64,
    pub last_played_at: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Streak {
    pub days: u64,
    /// Local day numbers (days since 1970-01-01); 0/0 when there is no listening.
    pub start_day: i64,
    pub end_day: i64,
}

/// Listening time of one local day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DayStat {
    /// Local day number (days since 1970-01-01).
    pub day: i64,
    pub played_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MonthStat {
    /// "2026-03" in local time.
    pub month: String,
    pub played_ms: u64,
    pub plays: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Discoveries {
    /// Tracks whose first play ever falls into the range.
    pub tracks: u64,
    /// Artists whose first play ever falls into the range.
    pub artists: u64,
    /// The most played of the newly discovered tracks.
    pub top: Vec<StatRow>,
}

/// Everything the Stats page and the Recap show for one range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Sum over all rows, skips included: skipped music was still heard.
    pub played_ms: u64,
    pub plays: u64,
    pub skips: u64,
    pub distinct_tracks: u64,
    pub active_days: u64,
    pub top_tracks: Vec<StatRow>,
    pub top_artists: Vec<StatRow>,
    pub top_albums: Vec<StatRow>,
    pub top_genres: Vec<StatRow>,
    /// Listening time in ms by weekday (Monday = 0) and local hour.
    pub heatmap: [[u64; 24]; 7],
    pub longest_streak: Streak,
    pub discoveries: Discoveries,
    pub months: Vec<MonthStat>,
    /// Days with any listening, ascending (the listening calendar).
    pub daily: Vec<DayStat>,
}

/// Which ranked local tracks to read (for the automatic playlists).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackListQuery {
    /// Most played in the last 30 days before `now_ms`.
    HeavyRotation { now_ms: i64 },
    /// Played a lot more than ~6 months before `now_ms`, not at all in the last ~2 months.
    Rediscovered { now_ms: i64 },
    /// Most played inside `[from_ms, to_ms)` (a calendar year or all time).
    Range { from_ms: i64, to_ms: i64 },
}

/// The tracks of a top list and the position of `start` among them, ready to be played. History
/// rows only hold a snapshot, so the full tracks are fetched; those the server no longer has are
/// left out. Blocks.
pub fn track_rows(
    provider: &dyn MusicProvider,
    rows: &[StatRow],
    start: &StatRow,
) -> (Tracks, usize) {
    let entries: Vec<AutoEntry> = rows
        .iter()
        .filter_map(|row| {
            row.id.clone().map(|track_id| AutoEntry {
                track_id,
                plays: row.plays,
                track: None,
                row: None,
            })
        })
        .collect();
    let (tracks, _) = resolve_tracks(provider, &entries);
    let index = tracks
        .iter()
        .position(|track| start.id.as_deref() == Some(track.id.as_str()))
        .unwrap_or(0);
    (tracks, index)
}

/// Rows and tracks shared by the tests of the history, the Recap and the automatic playlists.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;

    use super::recorder::{PlayInfo, build_play_record};
    use super::{History, PlayRecord};
    use crate::db::Db;
    use crate::model::{AlbumRef, ArtistRef, Track};

    pub const SERVER: &str = "srv1";

    /// Track `t<n>` of a small library: t1-t6 are by "Aurora Lane", t7-t9 by "Kollektiv Nord",
    /// three tracks per album.
    pub fn track(n: u32) -> Track {
        let (artist_id, artist) = if n <= 6 {
            ("ar1", "Aurora Lane")
        } else {
            ("ar2", "Kollektiv Nord")
        };
        let (album_id, album) = match (n - 1) / 3 {
            0 => ("al1", "Morning Static"),
            1 => ("al2", "Night Drive"),
            _ => ("al3", "Nordlicht"),
        };
        Track {
            id: format!("t{n}"),
            server_id: SERVER.into(),
            title: format!("Song {n}"),
            artists: vec![ArtistRef {
                id: Some(artist_id.into()),
                name: artist.into(),
            }],
            artist_line: artist.into(),
            album: Some(AlbumRef {
                id: album_id.into(),
                name: album.into(),
            }),
            duration_ms: 180_000 + u64::from(n) * 1000,
            genres: vec!["Electronic".into()],
            cover: Some(album_id.into()),
            play_count: Some(u64::from(n)),
            ..Track::default()
        }
    }

    /// A counted, complete play of `t<n>` with the device's UTC offset.
    pub fn play_row(n: u32, started_at: i64) -> PlayRecord {
        let track = track(n);
        build_play_record(
            &track,
            &PlayInfo {
                started_at,
                played_ms: track.duration_ms,
                completed: true,
                counted: true,
                ..PlayInfo::default()
            },
        )
    }

    /// A skip of `t<n>` after eight seconds.
    pub fn skip_row(n: u32, started_at: i64) -> PlayRecord {
        PlayRecord {
            played_ms: 8_000,
            completed: false,
            counted: false,
            skipped: true,
            ..play_row(n, started_at)
        }
    }

    pub fn history(rows: &[PlayRecord]) -> History {
        let history = History::new(Arc::new(Db::open_in_memory().unwrap()));
        for row in rows {
            history.record(row).unwrap();
        }
        history
    }
}
