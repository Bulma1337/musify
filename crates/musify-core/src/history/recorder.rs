//! Turns a finished listen into a history row.

use chrono::Local;

use super::ranges::utc_offset_min_in;
use super::{History, PlayRecord};
use crate::model::Track;

/// Shorter listens carry no signal (instant skips, engine hiccups) and are not stored.
pub const MIN_RECORDED_MS: u64 = 1000;

/// Where the playback came from, as captured when the track started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaybackContextInfo {
    pub kind: Option<String>,
    pub id: Option<String>,
}

/// What is known about a listen when it ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayInfo {
    pub started_at: i64,
    pub played_ms: u64,
    pub completed: bool,
    /// Counts as a play by the scrobble rule (`player::should_scrobble`), so that the statistics
    /// agree with what the server was told.
    pub counted: bool,
    pub context: PlaybackContextInfo,
    /// `None`: the offset of this device at `started_at`.
    pub tz_offset_min: Option<i32>,
}

/// Builds the stored row for a finished playback (metadata snapshot, no URLs).
pub fn build_play_record(track: &Track, info: &PlayInfo) -> PlayRecord {
    let artist = track.artists.first();
    PlayRecord {
        server_id: track.server_id.clone(),
        track_id: track.id.clone(),
        started_at: info.started_at,
        played_ms: info.played_ms,
        duration_ms: track.duration_ms,
        completed: info.completed,
        counted: info.counted,
        skipped: !info.completed && !info.counted,
        context_type: info.context.kind.clone(),
        context_id: info.context.id.clone(),
        title: track.title.clone(),
        artist: artist.map_or_else(|| track.artist_line.clone(), |a| a.name.clone()),
        artist_id: artist.and_then(|a| a.id.clone()),
        album: track.album.as_ref().map(|a| a.name.clone()),
        album_id: track.album.as_ref().map(|a| a.id.clone()),
        genre: track.genres.first().cloned(),
        cover: track.cover.clone(),
        tz_offset_min: info
            .tz_offset_min
            .unwrap_or_else(|| utc_offset_min_in(&Local, info.started_at)),
    }
}

/// Records a finished playback. Blocks, so run it on an I/O thread and forget about it: failures
/// are only logged and never reach playback.
pub fn record_play(history: &History, track: &Track, info: &PlayInfo) {
    if info.played_ms < MIN_RECORDED_MS {
        return;
    }
    if let Err(e) = history.record(&build_play_record(track, info)) {
        log::warn!("could not record the play: {e}");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::db::Db;
    use crate::history::test_support::{SERVER, history, track};

    fn info(played_ms: u64, completed: bool, counted: bool) -> PlayInfo {
        PlayInfo {
            started_at: 1,
            played_ms,
            completed,
            counted,
            tz_offset_min: Some(0),
            ..PlayInfo::default()
        }
    }

    #[test]
    fn snapshots_metadata_without_any_url() {
        let t1 = track(1);
        let row = build_play_record(
            &t1,
            &PlayInfo {
                started_at: 1_000,
                context: PlaybackContextInfo {
                    kind: Some("album".into()),
                    id: Some("al1".into()),
                },
                tz_offset_min: Some(120),
                ..info(150_000, true, true)
            },
        );
        assert_eq!(row.server_id, SERVER);
        assert_eq!(row.track_id, "t1");
        assert_eq!(row.started_at, 1_000);
        assert_eq!(row.played_ms, 150_000);
        assert_eq!(row.duration_ms, t1.duration_ms);
        assert_eq!(row.title, "Song 1");
        assert_eq!(row.artist, "Aurora Lane");
        assert_eq!(row.artist_id.as_deref(), Some("ar1"));
        assert_eq!(row.album.as_deref(), Some("Morning Static"));
        assert_eq!(row.album_id.as_deref(), Some("al1"));
        assert_eq!(row.genre.as_deref(), Some("Electronic"));
        assert_eq!(row.cover.as_deref(), Some("al1"));
        assert_eq!(row.context_type.as_deref(), Some("album"));
        assert_eq!(row.context_id.as_deref(), Some("al1"));
        assert_eq!(row.tz_offset_min, 120);
        assert!(!format!("{row:?}").contains("http"));
    }

    #[test]
    fn falls_back_to_the_artist_line() {
        let mut t = track(1);
        t.artists.clear();
        let row = build_play_record(&t, &info(2_000, false, false));
        assert_eq!(row.artist, "Aurora Lane");
        assert_eq!(row.artist_id, None);
    }

    #[test]
    fn marks_an_early_stop_as_skipped_and_a_counted_listen_as_not_skipped() {
        let t1 = track(1);
        assert!(build_play_record(&t1, &info(5_000, false, false)).skipped);
        assert!(!build_play_record(&t1, &info(120_000, false, true)).skipped);
        // Completed but too short to count (a 20 s track): neither a play nor a skip.
        let short = build_play_record(&t1, &info(20_000, true, false));
        assert!(!short.counted && !short.skipped && short.completed);
    }

    #[test]
    fn uses_the_offset_of_this_device_by_default() {
        let now = chrono::Utc::now().timestamp_millis();
        let row = build_play_record(
            &track(1),
            &PlayInfo {
                started_at: now,
                played_ms: 1_000,
                ..PlayInfo::default()
            },
        );
        assert_eq!(row.tz_offset_min, utc_offset_min_in(&Local, now));
    }

    #[test]
    fn stores_a_row_but_ignores_listens_shorter_than_a_second() {
        let history = history(&[]);
        record_play(&history, &track(1), &info(400, false, false));
        record_play(&history, &track(1), &info(200_000, true, true));
        let summary = history.summary(SERVER, 0, i64::MAX, 10).unwrap();
        assert_eq!((summary.plays, summary.played_ms), (1, 200_000));
    }

    #[test]
    fn a_broken_database_never_reaches_the_caller() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        db.with(|c| c.execute_batch("DROP TABLE play_history"))
            .unwrap();
        record_play(&History::new(db), &track(1), &info(5_000, false, false));
    }
}
