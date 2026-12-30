//! A server that does whatever a test needs.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::Mutex;

use crate::model::*;
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

pub(crate) fn test_server(id: &str) -> ServerConfig {
    ServerConfig {
        id: id.into(),
        kind: ServerKind::Subsonic,
        name: "Test".into(),
        url: "http://test.local".into(),
        username: "tester".into(),
        user_id: None,
        server_type: None,
        server_version: None,
        allow_insecure_tls: None,
        auth_mode: None,
        added_at: "2026-01-01T00:00:00Z".into(),
    }
}

pub(crate) struct FakeProvider {
    server: ServerConfig,
    capabilities: Capabilities,
    offline: bool,
    ping_error: Mutex<Option<ProviderError>>,
    request_error: Mutex<Option<ProviderError>>,
    pings: AtomicUsize,
}

impl FakeProvider {
    fn build(server: ServerConfig, offline: bool) -> Arc<Self> {
        let error = || ProviderError::new(ErrorKind::Network, "offline");
        Arc::new(Self {
            server,
            capabilities: Capabilities::default(),
            offline,
            ping_error: Mutex::new(offline.then(error)),
            request_error: Mutex::new(offline.then(error)),
            pings: AtomicUsize::new(0),
        })
    }

    pub(crate) fn new(server: ServerConfig) -> Arc<Self> {
        Self::build(server, false)
    }

    pub(crate) fn offline(server: ServerConfig) -> Arc<Self> {
        Self::build(server, true)
    }

    /// Every request except `ping` fails with this from now on.
    pub(crate) fn fail_requests(&self, error: Option<ProviderError>) {
        *self.request_error.lock() = error;
    }

    pub(crate) fn fail_ping(&self, error: Option<ProviderError>) {
        *self.ping_error.lock() = error;
    }

    pub(crate) fn pings(&self) -> usize {
        self.pings.load(Ordering::SeqCst)
    }

    fn answer<T>(&self, value: T) -> Result<T> {
        match self.request_error.lock().clone() {
            Some(error) => Err(error),
            None => Ok(value),
        }
    }
}

impl MusicProvider for FakeProvider {
    fn server(&self) -> &ServerConfig {
        &self.server
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn is_offline(&self) -> bool {
        self.offline
    }

    fn ping(&self) -> Result<()> {
        self.pings.fetch_add(1, Ordering::SeqCst);
        self.ping_error.lock().clone().map_or(Ok(()), Err)
    }

    fn album_list(&self, _: AlbumListType, _: &AlbumListOptions) -> Result<Vec<Album>> {
        self.answer(Vec::new())
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        if id == "missing" {
            return Err(ProviderError::new(ErrorKind::NotFound, "no such album"));
        }
        self.answer(AlbumDetail::default())
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        self.answer(Vec::new())
    }

    fn artist(&self, _: &str) -> Result<ArtistDetail> {
        self.answer(ArtistDetail::default())
    }

    fn artist_info(&self, _: &str) -> Result<Option<ArtistInfo>> {
        self.answer(None)
    }

    fn top_tracks(&self, _: &ArtistRef, _: u32) -> Result<Tracks> {
        self.answer(Vec::new())
    }

    fn similar_tracks(&self, _: &str, _: u32) -> Result<Tracks> {
        self.answer(Vec::new())
    }

    fn random_tracks(&self, _: &RandomOptions) -> Result<Tracks> {
        self.answer(Vec::new())
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        self.answer(Arc::new(Track {
            id: id.into(),
            ..Track::default()
        }))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        self.answer(Vec::new())
    }

    fn tracks_by_genre(&self, _: &str, _: PageOptions) -> Result<Tracks> {
        self.answer(Vec::new())
    }

    fn search(&self, _: &str, _: SearchLimits) -> Result<SearchResult> {
        self.answer(SearchResult::default())
    }

    fn starred(&self) -> Result<Starred> {
        self.answer(Starred::default())
    }

    fn set_starred(&self, _: StarrableKind, _: &str, _: bool) -> Result<()> {
        self.answer(())
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        self.answer(Vec::new())
    }

    fn playlist(&self, _: &str) -> Result<PlaylistDetail> {
        self.answer(PlaylistDetail::default())
    }

    fn create_playlist(&self, _: &str, _: &[String]) -> Result<Playlist> {
        self.answer(Playlist::default())
    }

    fn update_playlist(&self, _: &str, _: &PlaylistChanges) -> Result<()> {
        self.answer(())
    }

    fn add_to_playlist(&self, _: &str, _: &[String]) -> Result<()> {
        self.answer(())
    }

    fn remove_from_playlist(&self, _: &str, _: &[usize]) -> Result<()> {
        self.answer(())
    }

    fn reorder_playlist(&self, _: &str, _: &[Arc<Track>]) -> Result<()> {
        self.answer(())
    }

    fn delete_playlist(&self, _: &str) -> Result<()> {
        self.answer(())
    }

    fn lyrics(&self, _: &Track) -> Result<Option<Lyrics>> {
        self.answer(None)
    }

    fn stream_source(&self, track: &Track, _: StreamQuality) -> Result<StreamSource> {
        self.answer(StreamSource {
            url: format!("http://test.local/stream/{}", track.id),
            headers: Vec::new(),
            cache_key: format!("{}:{}", self.server.id, track.id),
            transcoded: false,
            container: None,
            time_offset: None,
        })
    }

    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.stream_source(track, quality)
    }

    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        format!(
            "http://test.local/cover/{cover}?size={}",
            size.unwrap_or_default()
        )
    }

    fn report_playback(&self, _: &PlaybackEvent) -> Result<()> {
        self.answer(())
    }
}
