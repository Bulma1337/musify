//! Fixtures of the download tests: a small library (2 artists, 3 albums, 9 tracks, 1 playlist), a
//! provider serving it, and a paused [`Downloads`] so that queued jobs stay where they can be seen.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::db::Db;
use crate::model::*;
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

use super::Downloads;
use super::catalog::Catalog;
use super::manager::{EnqueueJob, ListedTrack, Listing, Manager, RetryPolicy};
use super::specs::{AlbumSnapshot, CollectionSnapshot};
use super::store::{self, CollectionInput, CollectionRow, QueuedTrack, TrackKey, TrackRow};

pub fn fake_server() -> ServerConfig {
    ServerConfig {
        id: "srv1".into(),
        kind: ServerKind::Subsonic,
        name: "Test Server".into(),
        url: "http://test.local".into(),
        username: "tester".into(),
        user_id: None,
        server_type: Some("navidrome".into()),
        server_version: None,
        allow_insecure_tls: None,
        auth_mode: None,
        added_at: "2026-01-01T00:00:00Z".into(),
    }
}

fn artist_of_album(album_id: &str) -> (&'static str, &'static str) {
    if album_id == "al3" {
        ("ar2", "Kollektiv Nord")
    } else {
        ("ar1", "Aurora Lane")
    }
}

fn artist_ref(id: &str, name: &str) -> ArtistRef {
    ArtistRef {
        id: Some(id.into()),
        name: name.into(),
    }
}

/// Track `t<n>` (1–9): three per album, t6 on the second disc of its album.
pub fn track(n: u32) -> Arc<Track> {
    let (album_id, album_name) = match (n - 1) / 3 {
        0 => ("al1", "Morning Static"),
        1 => ("al2", "Night Drive"),
        _ => ("al3", "Nordlicht"),
    };
    let (artist_id, artist_name) = artist_of_album(album_id);
    Arc::new(Track {
        id: format!("t{n}"),
        server_id: "srv1".into(),
        title: format!("Song {n}"),
        artists: vec![artist_ref(artist_id, artist_name)],
        artist_line: artist_name.into(),
        album_artists: vec![artist_ref(artist_id, artist_name)],
        album: Some(AlbumRef {
            id: album_id.into(),
            name: album_name.into(),
        }),
        duration_ms: 180_000 + u64::from(n) * 1000,
        track_number: Some((n - 1) % 3 + 1),
        disc_number: Some(if n == 6 { 2 } else { 1 }),
        year: Some(2024),
        genres: vec!["Electronic".into()],
        cover: Some(album_id.into()),
        format: AudioFormat {
            container: Some("flac".into()),
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            bit_rate: Some(900.0),
            ..AudioFormat::default()
        },
        starred: n % 4 == 0,
        play_count: Some(u64::from(n)),
        ..Track::default()
    })
}

pub fn tracks(numbers: &[u32]) -> Tracks {
    numbers.iter().map(|n| track(*n)).collect()
}

pub fn albums() -> Vec<Album> {
    [
        ("al1", "Morning Static", 2024, 1),
        ("al2", "Night Drive", 2022, 4),
        ("al3", "Nordlicht", 2023, 7),
    ]
    .into_iter()
    .map(|(id, name, year, first)| {
        let (artist_id, artist_name) = artist_of_album(id);
        Album {
            id: id.into(),
            server_id: "srv1".into(),
            name: name.into(),
            artists: vec![artist_ref(artist_id, artist_name)],
            artist_line: artist_name.into(),
            year: Some(year),
            genres: vec!["Electronic".into()],
            cover: Some(id.into()),
            track_count: 3,
            duration_ms: (first..first + 3).map(|n| track(n).duration_ms).sum(),
            added_at: Some("2026-03-13T10:00:00Z".into()),
            starred: id == "al1",
            release_type: Some(ReleaseType::Album),
            ..Album::default()
        }
    })
    .collect()
}

pub fn playlist() -> PlaylistDetail {
    let tracks = tracks(&[1, 5, 7, 9]);
    PlaylistDetail {
        playlist: Playlist {
            id: "pl1".into(),
            server_id: "srv1".into(),
            name: "Road Trip".into(),
            comment: Some("Songs for the highway".into()),
            owner: Some("tester".into()),
            public: false,
            track_count: 4,
            duration_ms: tracks.iter().map(|t| t.duration_ms).sum(),
            cover: Some("pl-pl1".into()),
            created_at: Some("2026-02-01T00:00:00Z".into()),
            changed_at: Some("2026-03-01T00:00:00Z".into()),
            read_only: false,
        },
        tracks,
    }
}

// --- Rows as the database returns them -----------------------------------------------------------

pub fn track_row(n: u32, state: &str) -> ListedTrack {
    let done = state == "done";
    let id = format!("t{n}");
    ListedTrack {
        absolute_path: done.then(|| format!("D:/Music/Musify/Test Server/x/{id}.flac")),
        row: TrackRow {
            server_id: "srv1".into(),
            state: state.into(),
            path: done.then(|| format!("Test Server/x/{id}.flac")),
            quality: "original".into(),
            container: Some("flac".into()),
            size_bytes: if done { 30_000_000 } else { 0 },
            error: (state == "failed").then(|| "HTTP status 500".into()),
            individual: false,
            track_json: serde_json::to_string(&*track(n)).unwrap(),
            added_at: 1_700_000_000_000,
            completed_at: done.then_some(1_700_000_100_000),
            track_id: id,
        },
    }
}

pub fn collection_row(
    kind: &str,
    item_id: &str,
    name: &str,
    snapshot: &CollectionSnapshot,
    track_ids: &[&str],
) -> CollectionRow {
    CollectionRow {
        server_id: "srv1".into(),
        kind: kind.into(),
        item_id: item_id.into(),
        name: name.into(),
        json: serde_json::to_string(snapshot).unwrap(),
        added_at: 1_700_000_000_000,
        synced_at: None,
        track_ids: track_ids.iter().map(|t| t.to_string()).collect(),
    }
}

pub(crate) fn catalog(tracks: Vec<ListedTrack>, collections: Vec<CollectionRow>) -> Catalog {
    Catalog::from_listing(Listing {
        dir: "D:/Music/Musify".into(),
        tracks,
        collections,
    })
}

// --- Provider ------------------------------------------------------------------------------------

struct State {
    calls: Vec<String>,
    failures: HashMap<String, ProviderError>,
    playlist: PlaylistDetail,
    /// Track id → when it was favorited.
    starred_at: HashMap<String, String>,
    lyrics: Option<String>,
}

/// A provider serving the fixtures. Every request is recorded by the name of its method.
pub struct FakeProvider {
    pub server: ServerConfig,
    capabilities: Capabilities,
    state: Mutex<State>,
}

impl FakeProvider {
    pub fn new() -> Self {
        Self {
            server: fake_server(),
            capabilities: Capabilities {
                lyrics: true,
                synced_lyrics: true,
                similar_tracks: true,
                artist_info: true,
                top_tracks: true,
                play_queue_sync: true,
                transcode_offset: true,
                public_playlists: true,
                ratings: true,
                transcoding: true,
                ..Capabilities::default()
            },
            state: Mutex::new(State {
                calls: Vec::new(),
                failures: HashMap::new(),
                playlist: playlist(),
                starred_at: HashMap::new(),
                lyrics: None,
            }),
        }
    }

    /// Makes every further request of `method` fail.
    pub fn fail(&self, method: &str, kind: ErrorKind, code: Option<i64>) {
        let mut error = ProviderError::new(kind, "failure of the test");
        error.code = code;
        self.state.lock().failures.insert(method.into(), error);
    }

    pub fn calls(&self) -> Vec<String> {
        self.state.lock().calls.clone()
    }

    pub fn clear_calls(&self) {
        self.state.lock().calls.clear();
    }

    pub fn set_playlist(&self, playlist: PlaylistDetail) {
        self.state.lock().playlist = playlist;
    }

    /// Favorites a track (t4 and t8 are favorites from the start).
    pub fn star(&self, n: u32, at: &str) {
        self.state
            .lock()
            .starred_at
            .insert(format!("t{n}"), at.into());
    }

    pub fn set_lyrics(&self, text: &str) {
        self.state.lock().lyrics = Some(text.into());
    }

    fn request(&self, method: &str) -> Result<()> {
        let mut state = self.state.lock();
        state.calls.push(method.into());
        match state.failures.get(method) {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn source(&self, path: &str, track: &Track, quality: StreamQuality) -> StreamSource {
        StreamSource {
            url: format!("http://test.local/{path}/{}", track.id),
            headers: Vec::new(),
            cache_key: format!("srv1:{}:raw:0", track.id),
            transcoded: quality.max_bit_rate_kbps.is_some(),
            container: None,
            time_offset: None,
        }
    }
}

fn not_found(what: &str) -> ProviderError {
    ProviderError::new(ErrorKind::NotFound, format!("{what} not found"))
}

fn every_track() -> Tracks {
    (1..=9).map(track).collect()
}

fn artists() -> Vec<Artist> {
    [("ar1", "Aurora Lane", 2), ("ar2", "Kollektiv Nord", 1)]
        .into_iter()
        .map(|(id, name, albums)| Artist {
            id: id.into(),
            server_id: "srv1".into(),
            name: name.into(),
            album_count: Some(albums),
            ..Artist::default()
        })
        .collect()
}

impl MusicProvider for FakeProvider {
    fn server(&self) -> &ServerConfig {
        &self.server
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn ping(&self) -> Result<()> {
        self.request("ping")
    }

    fn album_list(&self, _kind: AlbumListType, _options: &AlbumListOptions) -> Result<Vec<Album>> {
        self.request("album_list")?;
        Ok(albums())
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        self.request("album")?;
        let album = albums()
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| not_found("album"))?;
        let mut tracks = every_track();
        tracks.retain(|t| t.album.as_ref().is_some_and(|a| a.id == id));
        Ok(AlbumDetail {
            album,
            tracks,
            disc_titles: Vec::new(),
        })
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        self.request("artists")?;
        Ok(artists())
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        self.request("artist")?;
        let artist = artists()
            .into_iter()
            .find(|a| a.id == id)
            .ok_or_else(|| not_found("artist"))?;
        Ok(ArtistDetail {
            artist,
            albums: Vec::new(),
        })
    }

    fn artist_info(&self, _id: &str) -> Result<Option<ArtistInfo>> {
        self.request("artist_info")?;
        Ok(None)
    }

    fn top_tracks(&self, _artist: &ArtistRef, _count: u32) -> Result<Tracks> {
        self.request("top_tracks")?;
        Ok(Vec::new())
    }

    fn similar_tracks(&self, _track_id: &str, _count: u32) -> Result<Tracks> {
        self.request("similar_tracks")?;
        Ok(Vec::new())
    }

    fn random_tracks(&self, _options: &RandomOptions) -> Result<Tracks> {
        self.request("random_tracks")?;
        Ok(every_track())
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        self.request("track")?;
        every_track()
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| not_found("track"))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        self.request("genres")?;
        Ok(Vec::new())
    }

    fn tracks_by_genre(&self, _genre: &str, _page: PageOptions) -> Result<Tracks> {
        self.request("tracks_by_genre")?;
        Ok(Vec::new())
    }

    fn search(&self, _query: &str, _limits: SearchLimits) -> Result<SearchResult> {
        self.request("search")?;
        Ok(SearchResult::default())
    }

    fn starred(&self) -> Result<Starred> {
        self.request("starred")?;
        let starred_at = self.state.lock().starred_at.clone();
        let tracks = every_track()
            .into_iter()
            .filter_map(|t| {
                let at = starred_at.get(&t.id).cloned();
                (t.starred || at.is_some()).then(|| {
                    Arc::new(Track {
                        starred: true,
                        starred_at: at,
                        ..(*t).clone()
                    })
                })
            })
            .collect();
        Ok(Starred {
            tracks,
            ..Starred::default()
        })
    }

    fn set_starred(&self, _kind: StarrableKind, _id: &str, _starred: bool) -> Result<()> {
        self.request("set_starred")
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        self.request("playlists")?;
        Ok(vec![self.state.lock().playlist.playlist.clone()])
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        self.request("playlist")?;
        let playlist = self.state.lock().playlist.clone();
        if playlist.playlist.id == id {
            Ok(playlist)
        } else {
            Err(not_found("playlist"))
        }
    }

    fn create_playlist(&self, name: &str, _track_ids: &[String]) -> Result<Playlist> {
        self.request("create_playlist")?;
        Ok(Playlist {
            id: "pl-new".into(),
            name: name.into(),
            ..Playlist::default()
        })
    }

    fn update_playlist(&self, _id: &str, _changes: &PlaylistChanges) -> Result<()> {
        self.request("update_playlist")
    }

    fn add_to_playlist(&self, _id: &str, _track_ids: &[String]) -> Result<()> {
        self.request("add_to_playlist")
    }

    fn remove_from_playlist(&self, _id: &str, _indices: &[usize]) -> Result<()> {
        self.request("remove_from_playlist")
    }

    fn reorder_playlist(&self, _id: &str, _tracks: &[Arc<Track>]) -> Result<()> {
        self.request("reorder_playlist")
    }

    fn delete_playlist(&self, _id: &str) -> Result<()> {
        self.request("delete_playlist")
    }

    fn lyrics(&self, _track: &Track) -> Result<Option<Lyrics>> {
        self.request("lyrics")?;
        Ok(self.state.lock().lyrics.clone().map(|text| Lyrics {
            lines: vec![LyricLine {
                text,
                ..LyricLine::default()
            }],
            ..Lyrics::default()
        }))
    }

    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.request("stream_source")?;
        Ok(self.source("stream", track, quality))
    }

    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.request("download_source")?;
        Ok(self.source("download", track, quality))
    }

    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        format!("http://test.local/cover/{cover}?size={}", size.unwrap_or(0))
    }

    fn report_playback(&self, _event: &PlaybackEvent) -> Result<()> {
        self.request("report_playback")
    }
}

// --- Downloads -----------------------------------------------------------------------------------

/// Paused downloads in a temporary folder, with a database that can be filled by hand.
pub struct Fixture {
    pub downloads: Downloads,
    pub provider: FakeProvider,
    _root: tempfile::TempDir,
}

impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open_in_memory().unwrap());
        let manager = Manager::new(db, root.path().join("downloads"), RetryPolicy::default());
        manager.set_paused(true);
        Self {
            downloads: Downloads::with_manager(manager),
            provider: FakeProvider::new(),
            _root: root,
        }
    }

    fn db(&self) -> &Arc<Db> {
        self.downloads.shared.manager.db()
    }

    /// The jobs the manager was handed and has not started.
    pub fn waiting(&self) -> Vec<EnqueueJob> {
        self.downloads.shared.manager.waiting_jobs()
    }

    pub fn sql(&self, statements: &str) {
        self.db().with(|c| c.execute_batch(statements)).unwrap();
    }

    fn seed(&self, n: u32, quality: &str, individual: bool) -> TrackKey {
        let track = track(n);
        let key = TrackKey::new("srv1", &track.id);
        let json = serde_json::to_string(&*track).unwrap();
        self.db()
            .with(|c| {
                store::upsert_queued(
                    c,
                    &QueuedTrack {
                        key: &key,
                        quality,
                        container: Some("flac"),
                        track_json: &json,
                        individual,
                    },
                )
            })
            .unwrap();
        key
    }

    pub fn seed_queued(&self, n: u32, individual: bool) {
        self.seed(n, "original", individual);
    }

    /// A finished download; its file is not actually there.
    pub fn seed_done(&self, n: u32, individual: bool) {
        let key = self.seed(n, "original", individual);
        let path = format!("Test Server/x/{}.flac", key.track_id);
        self.db()
            .with(|c| store::mark_done(c, &key, &path, 30_000_000, "flac"))
            .unwrap();
    }

    pub fn seed_failed(&self, n: u32, quality: &str, individual: bool) {
        let key = self.seed(n, quality, individual);
        self.db()
            .with(|c| store::set_state(c, &key, store::STATE_FAILED, Some("HTTP status 500")))
            .unwrap();
    }

    pub fn seed_collection(&self, kind: &str, item_id: &str, track_ids: &[&str]) {
        let (name, snapshot) = match kind {
            "album" => {
                let album = albums().into_iter().find(|a| a.id == item_id).unwrap();
                let name = album.name.clone();
                let album = AlbumSnapshot {
                    album,
                    ..AlbumSnapshot::default()
                };
                (name, CollectionSnapshot::Album { album })
            }
            "playlist" => {
                let playlist = playlist().playlist;
                (
                    playlist.name.clone(),
                    CollectionSnapshot::Playlist { playlist },
                )
            }
            _ => (
                "Favorites".into(),
                CollectionSnapshot::Favorites {
                    username: Some("tester".into()),
                },
            ),
        };
        let input = CollectionInput {
            server_id: "srv1".into(),
            kind: kind.into(),
            item_id: item_id.into(),
            name,
            json: serde_json::to_string(&snapshot).unwrap(),
            track_ids: track_ids.iter().map(|t| t.to_string()).collect(),
        };
        self.db()
            .with(|c| store::upsert_collection(c, &input))
            .unwrap();
    }
}
