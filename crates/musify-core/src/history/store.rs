//! The history as the rest of the app sees it: records plays and answers the statistics queries.
//! Every method blocks on the database; call them from `crate::io`.

use std::sync::Arc;

use super::{PlayRecord, StatRow, Summary, TrackListQuery, queries};
use crate::db::Db;

#[derive(Debug, thiserror::Error)]
pub enum HistoryError {
    #[error("listening history database: {0}")]
    Database(String),
}

/// A cheap handle: clones share the database connection.
#[derive(Clone)]
pub struct History {
    db: Arc<Db>,
}

impl History {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    fn with<T>(
        &self,
        f: impl FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Result<T, HistoryError> {
        self.db.with(f).map_err(HistoryError::Database)
    }

    /// Stores one finished playback.
    pub fn record(&self, play: &PlayRecord) -> Result<(), HistoryError> {
        self.with(|conn| queries::insert_play(conn, play))
    }

    /// Everything the Stats page and the Recap show for `[from_ms, to_ms)`, with top lists of at
    /// most `top_limit` entries.
    pub fn summary(
        &self,
        server_id: &str,
        from_ms: i64,
        to_ms: i64,
        top_limit: u32,
    ) -> Result<Summary, HistoryError> {
        self.with(|conn| queries::summary(conn, server_id, from_ms, to_ms, i64::from(top_limit)))
    }

    /// Ranked local tracks for the automatic playlists.
    pub fn tracks(
        &self,
        server_id: &str,
        query: TrackListQuery,
        limit: u32,
    ) -> Result<Vec<StatRow>, HistoryError> {
        self.with(|conn| queries::track_list(conn, server_id, query, i64::from(limit)))
    }

    /// Local calendar years with plays, ascending.
    pub fn years(&self, server_id: &str) -> Result<Vec<i32>, HistoryError> {
        self.with(|conn| queries::years(conn, server_id))
    }

    /// The local day number of the first listening in `[from_ms, to_ms)`, skips included.
    pub fn first_day(
        &self,
        server_id: &str,
        from_ms: i64,
        to_ms: i64,
    ) -> Result<Option<i64>, HistoryError> {
        self.with(|conn| queries::first_day(conn, server_id, from_ms, to_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ranges::local_ms;
    use crate::history::test_support::{SERVER, history, play_row, skip_row};

    const DAY_MS: i64 = 86_400_000;

    fn noon(y: i32, m: u32, d: u32) -> i64 {
        local_ms(y, m, d, 12, 0)
    }

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .and_then(|date| date.and_hms_opt(h, min, 0))
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn ids(rows: &[StatRow]) -> Vec<&str> {
        rows.iter().filter_map(|r| r.id.as_deref()).collect()
    }

    #[test]
    fn ranks_the_fake_library_like_musify_1() {
        let mut rows = vec![
            play_row(1, noon(2025, 5, 1)),
            play_row(1, noon(2025, 5, 2)),
            play_row(1, noon(2025, 5, 3)),
            play_row(7, noon(2026, 1, 1)),
            play_row(7, noon(2026, 1, 2)),
            play_row(8, noon(2026, 1, 5)),
        ];
        rows.push(PlayRecord {
            played_ms: 900_000,
            ..play_row(4, noon(2026, 1, 6))
        });
        let history = history(&rows);
        let all = history.summary(SERVER, 0, i64::MAX, 10).unwrap();
        assert_eq!(ids(&all.top_tracks), ["t1", "t7", "t4", "t8"]);
        assert_eq!(all.top_artists[0].title, "Aurora Lane");
        assert_eq!(all.top_artists[0].plays, 4);
        assert!(all.top_albums.len() > 1);
        assert_eq!(all.top_genres[0].title, "Electronic");
        assert_eq!(all.top_genres[0].plays, 7);
    }

    #[test]
    fn a_skip_on_the_first_day_starts_the_calendar() {
        let at = noon(2026, 3, 1);
        let history = history(&[skip_row(1, at), play_row(1, noon(2026, 3, 4))]);
        let summary = history.summary(SERVER, 0, i64::MAX, 1).unwrap();
        let first = history.first_day(SERVER, 0, i64::MAX).unwrap();
        assert_eq!(first, summary.daily.first().map(|d| d.day));
        assert_eq!(summary.active_days, 1);
    }

    #[test]
    fn heavy_rotation_is_the_last_30_days_with_at_least_two_plays() {
        let now = noon(2026, 6, 30);
        let ago = |days: i64| now - days * DAY_MS;
        let mut rows = Vec::new();
        rows.extend([0, 1, 2].map(|i| play_row(1, ago(i))));
        rows.extend([5, 6].map(|i| play_row(2, ago(i))));
        // Only once: not enough. Old plays do not count.
        rows.push(play_row(3, ago(1)));
        rows.extend([40, 41, 42, 43, 44].map(|i| play_row(4, ago(i))));
        let found = history(&rows)
            .tracks(SERVER, TrackListQuery::HeavyRotation { now_ms: now }, 50)
            .unwrap();
        assert_eq!(ids(&found), ["t1", "t2"]);
    }

    #[test]
    fn rediscovered_needs_old_plays_and_a_quiet_period() {
        let now = noon(2026, 6, 30);
        let ago = |days: i64| now - days * DAY_MS;
        let mut rows = Vec::new();
        // Classic: five plays 8 months ago, nothing since.
        rows.extend([240, 241, 242, 243, 244].map(|i| play_row(1, ago(i))));
        // Played a lot back then but again last month: not rediscovered, it is current.
        rows.extend([200, 201, 202, 203].map(|i| play_row(2, ago(i))));
        rows.push(play_row(2, ago(20)));
        // Not "a lot": two plays only.
        rows.extend([220, 221].map(|i| play_row(3, ago(i))));
        // Quiet since 3 months (> 2 months): still rediscovered.
        rows.extend([210, 211, 212].map(|i| play_row(4, ago(i))));
        rows.push(play_row(4, ago(90)));
        let found = history(&rows)
            .tracks(SERVER, TrackListQuery::Rediscovered { now_ms: now }, 50)
            .unwrap();
        assert_eq!(ids(&found), ["t1", "t4"]);
        assert_eq!(found[0].plays, 5);
    }

    #[test]
    fn range_track_list_is_the_top_of_the_range() {
        let history = history(&[
            play_row(1, noon(2025, 12, 31)),
            play_row(2, noon(2026, 1, 1)),
            play_row(2, noon(2026, 1, 2)),
        ]);
        let query = TrackListQuery::Range {
            from_ms: local_ms(2026, 1, 1, 0, 0),
            to_ms: local_ms(2027, 1, 1, 0, 0),
        };
        let found = history.tracks(SERVER, query, 50).unwrap();
        assert_eq!(ids(&found), ["t2"]);
        assert_eq!(found[0].plays, 2);
    }

    #[test]
    fn latest_metadata_wins_in_a_group() {
        let renamed = PlayRecord {
            title: "Renamed".into(),
            album: None,
            album_id: None,
            ..play_row(1, noon(2026, 1, 2))
        };
        let history = history(&[play_row(1, noon(2026, 1, 1)), renamed]);
        let query = TrackListQuery::Range {
            from_ms: 0,
            to_ms: i64::MAX,
        };
        let found = history.tracks(SERVER, query, 5).unwrap();
        assert_eq!(found[0].title, "Renamed");
        assert_eq!(found[0].plays, 2);
    }

    #[test]
    fn years_lists_local_years_with_plays() {
        let at = |y, m, d, h, min, tz| PlayRecord {
            tz_offset_min: tz,
            ..play_row(1, utc(y, m, d, h, min))
        };
        let history = history(&[
            at(2024, 7, 1, 12, 0, 0),
            at(2026, 7, 1, 12, 0, 0),
            // New Year's Eve 23:30 UTC at UTC+1 is the next year locally.
            at(2026, 12, 31, 23, 30, 60),
            at(2028, 12, 31, 23, 30, 60),
        ]);
        assert_eq!(history.years(SERVER).unwrap(), [2024, 2026, 2027, 2029]);
        assert!(history.years("other").unwrap().is_empty());
    }
}
