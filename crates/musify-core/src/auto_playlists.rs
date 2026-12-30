//! Automatic playlists computed from the listening history (and, for the all-time list, the
//! server's own play counts). They are not stored anywhere: each is a query that can be played as a
//! context or saved as a normal server playlist. Everything that takes a provider or the history
//! blocks.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::history::heatmap::local_day_number;
use crate::history::ranges::{StatsRange, local_date, local_year, range_bounds};
use crate::history::{History, HistoryError, StatRow, TrackListQuery};
use crate::model::{AlbumListOptions, AlbumListType, Playlist, Track, Tracks};
use crate::provider::{self, ErrorKind, MusicProvider};
use crate::recap::availability::{RecapPhase, recap_phase};
use crate::settings::home::AutoPlaylistPrefs;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoRef {
    HeavyRotation,
    Rediscovered,
    AllTime,
    /// The top songs of a calendar year.
    TopYear(i32),
}

impl AutoRef {
    /// Name of the kind in the text keys (`autoPlaylists.title.<kind>`).
    pub fn kind_key(self) -> &'static str {
        match self {
            Self::HeavyRotation => "heavyRotation",
            Self::Rediscovered => "rediscovered",
            Self::AllTime => "allTime",
            Self::TopYear(_) => "topYear",
        }
    }

    /// Entries per list.
    fn limit(self) -> u32 {
        match self {
            Self::HeavyRotation | Self::Rediscovered => 50,
            Self::AllTime | Self::TopYear(_) => 100,
        }
    }
}

/// How many of the server's most played albums are walked for the all-time list.
const SERVER_ALBUMS: u32 = 40;
/// A list needs this many entries to be offered on the home page.
pub const MIN_SHOWN: usize = 5;
/// Days of local history a list needs before it means anything: "heavy rotation" covers 30 days,
/// "rediscovered" looks for favorites not played for a while.
pub const MIN_DAYS_HEAVY_ROTATION: i64 = 14;
pub const MIN_DAYS_REDISCOVERED: i64 = 60;

/// URL segment and part of the player context id: "heavy-rotation", "top-2026" …
pub fn auto_slug(auto: AutoRef) -> String {
    match auto {
        AutoRef::HeavyRotation => "heavy-rotation".into(),
        AutoRef::Rediscovered => "rediscovered".into(),
        AutoRef::AllTime => "all-time".into(),
        AutoRef::TopYear(year) => format!("top-{year}"),
    }
}

pub fn parse_auto_slug(slug: &str) -> Option<AutoRef> {
    match slug {
        "heavy-rotation" => Some(AutoRef::HeavyRotation),
        "rediscovered" => Some(AutoRef::Rediscovered),
        "all-time" => Some(AutoRef::AllTime),
        _ => {
            let year = slug.strip_prefix("top-")?;
            let four_digits = year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit());
            four_digits
                .then(|| year.parse::<i32>().ok())
                .flatten()
                .map(AutoRef::TopYear)
        }
    }
}

pub fn auto_context_id(auto: AutoRef) -> String {
    format!("auto:{}", auto_slug(auto))
}

/// One ranked track of an automatic playlist.
#[derive(Clone, Debug, PartialEq)]
pub struct AutoEntry {
    pub track_id: String,
    pub plays: u64,
    /// Full track when the server walk already returned it.
    pub track: Option<Arc<Track>>,
    /// Local history snapshot, if the track was played here.
    pub row: Option<StatRow>,
}

/// Combines the server's play counts with the local history for the all-time ranking.
///
/// The server count already includes the plays Musify scrobbled, so adding both would count them
/// twice. The larger of the two wins per track: the server count covers other devices and the time
/// before Musify, the local count covers plays the server never learned about (scrobbling off,
/// servers that derive plays differently). Ties keep the server order, then the local order.
pub fn merge_play_counts(
    server: &[Arc<Track>],
    local: Vec<StatRow>,
    limit: usize,
) -> Vec<AutoEntry> {
    let mut entries: Vec<AutoEntry> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for track in server {
        let Some(plays) = track.play_count.filter(|&plays| plays > 0) else {
            continue;
        };
        let entry = AutoEntry {
            track_id: track.id.clone(),
            plays,
            track: Some(Arc::clone(track)),
            row: None,
        };
        match index.get(&track.id) {
            Some(&at) => entries[at] = entry,
            None => {
                index.insert(track.id.clone(), entries.len());
                entries.push(entry);
            }
        }
    }
    for row in local {
        let Some(id) = row.id.clone() else {
            continue;
        };
        match index.get(&id) {
            Some(&at) => {
                entries[at].plays = entries[at].plays.max(row.plays);
                entries[at].row = Some(row);
            }
            None => {
                index.insert(id.clone(), entries.len());
                entries.push(AutoEntry {
                    track_id: id,
                    plays: row.plays,
                    track: None,
                    row: Some(row),
                });
            }
        }
    }
    // A stable sort, so insertion order (server first, then local) breaks ties.
    entries.sort_by_key(|entry| Reverse(entry.plays));
    entries.truncate(limit);
    entries
}

/// Runs `f` over `items` with at most `limit` calls in flight; results keep the input order.
pub fn map_limit<T: Sync, R: Send>(
    items: &[T],
    limit: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                break done;
            };
            done.push((index, f(item)));
        }
    };
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for _ in 0..limit.max(1).min(items.len()) {
            workers.push(scope.spawn(&work));
        }
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    done.sort_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Tracks with play counts from the server. Servers have no "top songs" endpoint, so this walks the
/// most played albums and reads the per-track play count. Failures give fewer or no tracks: the
/// all-time ranking then simply rests on the local history.
pub fn server_top_tracks(provider: &dyn MusicProvider) -> Tracks {
    let options = AlbumListOptions {
        size: Some(SERVER_ALBUMS),
        ..AlbumListOptions::default()
    };
    let Ok(albums) = provider.album_list(AlbumListType::MostPlayed, &options) else {
        return Vec::new();
    };
    map_limit(&albums, 5, |album| provider.album(&album.id).ok())
        .into_iter()
        .flatten()
        .flat_map(|detail| detail.tracks)
        .collect()
}

/// The history query behind a list.
fn local_query(auto: AutoRef, now_ms: i64) -> TrackListQuery {
    match auto {
        AutoRef::HeavyRotation => TrackListQuery::HeavyRotation { now_ms },
        AutoRef::Rediscovered => TrackListQuery::Rediscovered { now_ms },
        AutoRef::TopYear(year) => {
            let bounds = range_bounds(StatsRange::Year(year), now_ms);
            TrackListQuery::Range {
                from_ms: bounds.from,
                to_ms: bounds.to,
            }
        }
        AutoRef::AllTime => TrackListQuery::Range {
            from_ms: 0,
            to_ms: now_ms.saturating_add(1),
        },
    }
}

pub fn load_auto_entries(
    provider: &dyn MusicProvider,
    history: &History,
    auto: AutoRef,
    now_ms: i64,
) -> Result<Vec<AutoEntry>, HistoryError> {
    let server_id = &provider.server().id;
    let rows = history.tracks(server_id, local_query(auto, now_ms), auto.limit())?;
    if auto == AutoRef::AllTime {
        let server = server_top_tracks(provider);
        return Ok(merge_play_counts(&server, rows, auto.limit() as usize));
    }
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            row.id.clone().map(|track_id| AutoEntry {
                track_id,
                plays: row.plays,
                track: None,
                row: Some(row),
            })
        })
        .collect())
}

/// Number of local entries (capped by the list size), for deciding whether to show a list. Cheap:
/// no server calls.
pub fn count_local_entries(
    history: &History,
    server_id: &str,
    auto: AutoRef,
    now_ms: i64,
) -> Result<usize, HistoryError> {
    let limit = if auto == AutoRef::AllTime {
        MIN_SHOWN as u32
    } else {
        auto.limit()
    };
    Ok(history
        .tracks(server_id, local_query(auto, now_ms), limit)?
        .len())
}

/// Full tracks for the entries, in order, and how many could not be loaded. Tracks the server no
/// longer knows are left out and not counted.
pub fn resolve_tracks(provider: &dyn MusicProvider, entries: &[AutoEntry]) -> (Tracks, usize) {
    let results = map_limit(entries, 6, |entry| match &entry.track {
        Some(track) => Ok(Arc::clone(track)),
        None => provider.track(&entry.track_id),
    });
    let mut tracks = Tracks::new();
    let mut failed = 0;
    for result in results {
        match result {
            Ok(track) => tracks.push(track),
            Err(e) if e.kind == ErrorKind::NotFound => {}
            Err(_) => failed += 1,
        }
    }
    (tracks, failed)
}

#[derive(Clone, Debug, PartialEq)]
pub struct AutoPlaylist {
    pub entries: Vec<AutoEntry>,
    pub tracks: Tracks,
    /// Tracks missing because a request failed: the list is incomplete and should be loaded again
    /// rather than kept or saved without a word.
    pub failed: usize,
}

pub fn load_auto_playlist(
    provider: &dyn MusicProvider,
    history: &History,
    auto: AutoRef,
    now_ms: i64,
) -> Result<AutoPlaylist, HistoryError> {
    let entries = load_auto_entries(provider, history, auto, now_ms)?;
    let (tracks, failed) = resolve_tracks(provider, &entries);
    Ok(AutoPlaylist {
        entries,
        tracks,
        failed,
    })
}

/// Name of the server playlist created by "save": year lists are stable, the others get the date
/// (formatted by the caller in the UI language).
pub fn saved_playlist_name(title: &str, auto: AutoRef, date: &str) -> String {
    match auto {
        AutoRef::TopYear(_) => title.to_owned(),
        _ => format!("{title} · {date}"),
    }
}

/// Creates a normal server playlist from the tracks of an automatic one. The caller refreshes its
/// playlist list.
pub fn save_auto_playlist(
    provider: &dyn MusicProvider,
    name: &str,
    tracks: &[Arc<Track>],
) -> provider::Result<Playlist> {
    let ids: Vec<String> = tracks.iter().map(|track| track.id.clone()).collect();
    provider.create_playlist(name, &ids)
}

/// Whether an automatic playlist may be offered: switched on, enough history, and a year's top
/// songs only once that year's Recap is out (from 1 December; past years always).
pub fn auto_playlist_allowed(
    auto: AutoRef,
    prefs: &AutoPlaylistPrefs,
    history_days: i64,
    now_ms: i64,
) -> bool {
    if !prefs.enabled {
        return false;
    }
    match auto {
        AutoRef::HeavyRotation => prefs.heavy_rotation && history_days >= MIN_DAYS_HEAVY_ROTATION,
        AutoRef::Rediscovered => prefs.rediscovered && history_days >= MIN_DAYS_REDISCOVERED,
        AutoRef::AllTime => prefs.all_time,
        AutoRef::TopYear(year) => prefs.top_year && recap_phase(year, now_ms) != RecapPhase::Locked,
    }
}

/// Days since the first listening in the local history, counting both ends (0 without history).
pub fn history_days(history: &History, server_id: &str, now_ms: i64) -> Result<i64, HistoryError> {
    let bounds = range_bounds(StatsRange::All, now_ms);
    let first = history.first_day(server_id, bounds.from, bounds.to)?;
    let today = local_day_number(local_date(now_ms));
    Ok(first.map_or(0, |first| today - first + 1))
}

/// The lists of the home shelf, in order. `server_has_plays`: the server's most played albums are
/// not empty, so it can fill the all-time list without any local history.
pub fn available_auto_playlists(
    history: &History,
    server_id: &str,
    prefs: &AutoPlaylistPrefs,
    server_has_plays: bool,
    now_ms: i64,
) -> Result<Vec<AutoRef>, HistoryError> {
    let days = history_days(history, server_id, now_ms)?;
    let year = local_year(now_ms);
    let candidates = [
        AutoRef::HeavyRotation,
        AutoRef::Rediscovered,
        AutoRef::AllTime,
        AutoRef::TopYear(year),
        AutoRef::TopYear(year - 1),
    ];
    let mut available = Vec::new();
    for auto in candidates {
        if !auto_playlist_allowed(auto, prefs, days, now_ms) {
            continue;
        }
        let from_server = auto == AutoRef::AllTime && server_has_plays;
        if from_server || count_local_entries(history, server_id, auto, now_ms)? >= MIN_SHOWN {
            available.push(auto);
        }
    }
    Ok(available)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ranges::local_ms;
    use crate::history::test_support::{SERVER, history, play_row, track};
    use crate::history::track_rows;
    use crate::model::*;
    use crate::provider::{PlaylistChanges, ProviderError};

    /// Knows t1-t9: the album list and albums drive the server walk, "t9" cannot be loaded.
    struct Fake {
        server: ServerConfig,
        capabilities: Capabilities,
        created: parking_lot::Mutex<Vec<(String, Vec<String>)>>,
    }

    fn fake() -> Fake {
        Fake {
            server: ServerConfig {
                id: SERVER.into(),
                kind: ServerKind::Subsonic,
                name: "Test".into(),
                url: "http://localhost".into(),
                username: "u".into(),
                user_id: None,
                server_type: None,
                server_version: None,
                allow_insecure_tls: None,
                auth_mode: None,
                added_at: String::new(),
            },
            capabilities: Capabilities::default(),
            created: Default::default(),
        }
    }

    fn no<T>() -> provider::Result<T> {
        Err(ProviderError::unsupported("this"))
    }

    impl MusicProvider for Fake {
        fn server(&self) -> &ServerConfig {
            &self.server
        }
        fn capabilities(&self) -> &Capabilities {
            &self.capabilities
        }
        fn ping(&self) -> provider::Result<()> {
            Ok(())
        }
        fn album_list(
            &self,
            _: AlbumListType,
            _: &AlbumListOptions,
        ) -> provider::Result<Vec<Album>> {
            Ok(vec![Album {
                id: "al3".into(),
                ..Album::default()
            }])
        }
        fn album(&self, _: &str) -> provider::Result<AlbumDetail> {
            Ok(AlbumDetail {
                tracks: [7, 8].map(|n| Arc::new(track(n))).to_vec(),
                ..AlbumDetail::default()
            })
        }
        fn artists(&self) -> provider::Result<Vec<Artist>> {
            no()
        }
        fn artist(&self, _: &str) -> provider::Result<ArtistDetail> {
            no()
        }
        fn artist_info(&self, _: &str) -> provider::Result<Option<ArtistInfo>> {
            no()
        }
        fn top_tracks(&self, _: &ArtistRef, _: u32) -> provider::Result<Tracks> {
            no()
        }
        fn similar_tracks(&self, _: &str, _: u32) -> provider::Result<Tracks> {
            no()
        }
        fn random_tracks(&self, _: &RandomOptions) -> provider::Result<Tracks> {
            no()
        }
        fn track(&self, id: &str) -> provider::Result<Arc<Track>> {
            match id.strip_prefix('t').and_then(|n| n.parse::<u32>().ok()) {
                Some(9) => Err(ProviderError::new(ErrorKind::Network, "offline")),
                Some(n @ 1..=8) => Ok(Arc::new(track(n))),
                _ => Err(ProviderError::new(ErrorKind::NotFound, "no such track")),
            }
        }
        fn genres(&self) -> provider::Result<Vec<Genre>> {
            no()
        }
        fn tracks_by_genre(&self, _: &str, _: PageOptions) -> provider::Result<Tracks> {
            no()
        }
        fn search(&self, _: &str, _: SearchLimits) -> provider::Result<SearchResult> {
            no()
        }
        fn starred(&self) -> provider::Result<Starred> {
            no()
        }
        fn set_starred(&self, _: StarrableKind, _: &str, _: bool) -> provider::Result<()> {
            no()
        }
        fn playlists(&self) -> provider::Result<Vec<Playlist>> {
            no()
        }
        fn playlist(&self, _: &str) -> provider::Result<PlaylistDetail> {
            no()
        }
        fn create_playlist(&self, name: &str, ids: &[String]) -> provider::Result<Playlist> {
            self.created.lock().push((name.into(), ids.to_vec()));
            Ok(Playlist {
                name: name.into(),
                ..Playlist::default()
            })
        }
        fn update_playlist(&self, _: &str, _: &PlaylistChanges) -> provider::Result<()> {
            no()
        }
        fn add_to_playlist(&self, _: &str, _: &[String]) -> provider::Result<()> {
            no()
        }
        fn remove_from_playlist(&self, _: &str, _: &[usize]) -> provider::Result<()> {
            no()
        }
        fn reorder_playlist(&self, _: &str, _: &[Arc<Track>]) -> provider::Result<()> {
            no()
        }
        fn delete_playlist(&self, _: &str) -> provider::Result<()> {
            no()
        }
        fn lyrics(&self, _: &Track) -> provider::Result<Option<Lyrics>> {
            no()
        }
        fn stream_source(&self, _: &Track, _: StreamQuality) -> provider::Result<StreamSource> {
            no()
        }
        fn download_source(&self, _: &Track, _: StreamQuality) -> provider::Result<StreamSource> {
            no()
        }
        fn cover_url(&self, _: &CoverRef, _: Option<u32>) -> String {
            String::new()
        }
        fn report_playback(&self, _: &PlaybackEvent) -> provider::Result<()> {
            no()
        }
    }

    fn row(id: &str, plays: u64) -> StatRow {
        StatRow {
            id: Some(id.into()),
            plays,
            ..StatRow::default()
        }
    }

    fn ids(entries: &[AutoEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.track_id.as_str()).collect()
    }

    #[test]
    fn slugs_round_trip() {
        for auto in [
            AutoRef::HeavyRotation,
            AutoRef::Rediscovered,
            AutoRef::AllTime,
            AutoRef::TopYear(2026),
        ] {
            assert_eq!(parse_auto_slug(&auto_slug(auto)), Some(auto));
        }
        assert_eq!(auto_context_id(AutoRef::TopYear(2026)), "auto:top-2026");
        for bad in ["", "top-26", "top-20266", "top-abcd", "top-+202", "other"] {
            assert_eq!(parse_auto_slug(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_larger_play_count_wins_and_ties_keep_the_server_first() {
        // Server counts: t2 = 2, t5 = 5, t3 = 3.
        let server: Tracks = [2, 5, 3].map(|n| Arc::new(track(n))).to_vec();
        let local = vec![row("t2", 7), row("t1", 5), row("t3", 1)];
        let merged = merge_play_counts(&server, local, 10);
        assert_eq!(ids(&merged), ["t2", "t5", "t1", "t3"]);
        assert_eq!(merged[0].plays, 7);
        assert!(merged[0].track.is_some() && merged[0].row.is_some());
        assert_eq!(merged[3].plays, 3);
        assert_eq!(merge_play_counts(&server, Vec::new(), 2).len(), 2);
    }

    #[test]
    fn map_limit_keeps_the_order() {
        let items: Vec<u32> = (0..50).collect();
        let doubled = map_limit(&items, 6, |n| n * 2);
        assert_eq!(doubled, items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!(map_limit(&Vec::<u32>::new(), 6, |n| *n).is_empty());
    }

    #[test]
    fn the_all_time_list_merges_the_server_with_the_history() {
        let now = local_ms(2026, 6, 30, 12, 0);
        let history = history(&[
            play_row(1, local_ms(2026, 6, 1, 12, 0)),
            play_row(1, local_ms(2026, 6, 2, 12, 0)),
        ]);
        let list = load_auto_playlist(&fake(), &history, AutoRef::AllTime, now).unwrap();
        // The server counts 8 plays of t8 and 7 of t7.
        assert_eq!(ids(&list.entries), ["t8", "t7", "t1"]);
        assert_eq!(list.tracks.len(), 3);
        assert_eq!(list.failed, 0);
    }

    #[test]
    fn missing_tracks_are_left_out_and_failed_ones_counted() {
        let entry = |id: &str| AutoEntry {
            track_id: id.into(),
            plays: 1,
            track: None,
            row: None,
        };
        let (tracks, failed) = resolve_tracks(&fake(), &["t1", "gone", "t9", "t2"].map(entry));
        let found: Vec<_> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(found, ["t1", "t2"]);
        assert_eq!(failed, 1);
    }

    #[test]
    fn a_top_list_plays_from_the_chosen_row() {
        let rows = [row("t1", 3), row("gone", 2), row("t2", 1)];
        let (tracks, index) = track_rows(&fake(), &rows, &rows[2]);
        assert_eq!((tracks.len(), index), (2, 1));
    }

    #[test]
    fn saves_with_a_date_except_for_years() {
        let provider = fake();
        let tracks: Tracks = [1, 2].map(|n| Arc::new(track(n))).to_vec();
        let name = saved_playlist_name("Mix", AutoRef::HeavyRotation, "1 May 2026");
        assert_eq!(name, "Mix · 1 May 2026");
        assert_eq!(
            saved_playlist_name("Top songs 2026", AutoRef::TopYear(2026), "x"),
            "Top songs 2026"
        );
        save_auto_playlist(&provider, &name, &tracks).unwrap();
        assert_eq!(
            provider.created.lock()[0],
            (name, vec!["t1".to_string(), "t2".to_string()])
        );
    }

    #[test]
    fn lists_need_switches_history_and_a_published_year() {
        let now = local_ms(2026, 6, 30, 12, 0);
        let prefs = AutoPlaylistPrefs::default();
        let allowed = |auto, days| auto_playlist_allowed(auto, &prefs, days, now);
        assert!(!allowed(AutoRef::HeavyRotation, 13));
        assert!(allowed(AutoRef::HeavyRotation, 14));
        assert!(!allowed(AutoRef::Rediscovered, 59));
        assert!(allowed(AutoRef::Rediscovered, 60));
        assert!(allowed(AutoRef::AllTime, 0));
        assert!(!allowed(AutoRef::TopYear(2026), 500));
        assert!(allowed(AutoRef::TopYear(2025), 0));
        let off = AutoPlaylistPrefs {
            enabled: false,
            ..prefs
        };
        assert!(!auto_playlist_allowed(AutoRef::AllTime, &off, 500, now));
        let no_all_time = AutoPlaylistPrefs {
            all_time: false,
            ..prefs
        };
        assert!(!auto_playlist_allowed(
            AutoRef::AllTime,
            &no_all_time,
            500,
            now
        ));
    }

    #[test]
    fn the_shelf_offers_lists_with_enough_entries() {
        let now = local_ms(2026, 12, 30, 12, 0);
        let mut rows = Vec::new();
        for n in 1..=5 {
            rows.push(play_row(n, local_ms(2026, 12, 1, 12, 0)));
            rows.push(play_row(n, local_ms(2026, 12, 2, 12, 0)));
        }
        let history = history(&rows);
        assert_eq!(history_days(&history, SERVER, now).unwrap(), 30);
        let prefs = AutoPlaylistPrefs::default();
        let shown = available_auto_playlists(&history, SERVER, &prefs, false, now).unwrap();
        assert_eq!(
            shown,
            [
                AutoRef::HeavyRotation,
                AutoRef::AllTime,
                AutoRef::TopYear(2026)
            ]
        );
        assert_eq!(history_days(&history, "other", now).unwrap(), 0);
        let server_only = available_auto_playlists(&history, "other", &prefs, true, now).unwrap();
        assert_eq!(server_only, [AutoRef::AllTime]);
    }
}
