//! A small server in memory for tests: 2 artists, 3 albums, 9 tracks.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::model::*;
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

pub fn server() -> ServerConfig {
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

/// `t1` … `t9`: three tracks each of `al1` and `al2` (Aurora Lane) and `al3` (Kollektiv Nord).
pub fn tracks() -> Tracks {
    let track = |n: u32| {
        let album = (n - 1) / 3;
        let artist = ArtistRef {
            id: Some(if album < 2 { "ar1" } else { "ar2" }.into()),
            name: if album < 2 {
                "Aurora Lane"
            } else {
                "Kollektiv Nord"
            }
            .into(),
        };
        Arc::new(Track {
            id: format!("t{n}"),
            server_id: "srv1".into(),
            title: format!("Song {n}"),
            artist_line: artist.name.clone(),
            album_artists: vec![artist.clone()],
            artists: vec![artist],
            album: Some(AlbumRef {
                id: format!("al{}", album + 1),
                name: format!("Album {}", album + 1),
            }),
            duration_ms: 180_000 + u64::from(n) * 1000,
            track_number: Some((n - 1) % 3 + 1),
            disc_number: Some(1),
            year: Some(2024),
            genres: vec!["Electronic".into()],
            cover: Some(format!("al{}", album + 1)),
            format: AudioFormat {
                container: Some("flac".into()),
                bit_depth: Some(16),
                sample_rate: Some(44_100),
                bit_rate: Some(900.0),
                ..AudioFormat::default()
            },
            starred: n % 4 == 0,
            ..Track::default()
        })
    };
    (1..=9).map(track).collect()
}

/// Knows the tracks above; everything else is empty or not supported.
pub struct FakeProvider {
    pub server: ServerConfig,
    pub capabilities: Capabilities,
    /// No streams, as in offline mode.
    pub offline: bool,
    pub reports: Mutex<Vec<PlaybackEvent>>,
}

impl Default for FakeProvider {
    fn default() -> Self {
        Self {
            server: server(),
            capabilities: Capabilities {
                similar_tracks: true,
                top_tracks: true,
                play_queue_sync: true,
                transcoding: true,
                ..Capabilities::default()
            },
            offline: false,
            reports: Mutex::default(),
        }
    }
}

fn not_found<T>() -> Result<T> {
    Err(ProviderError::new(ErrorKind::NotFound, "not found"))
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
        Ok(())
    }
    fn album_list(&self, _: AlbumListType, _: &AlbumListOptions) -> Result<Vec<Album>> {
        Ok(Vec::new())
    }
    fn album(&self, id: &str) -> Result<AlbumDetail> {
        let mut tracks = tracks();
        tracks.retain(|t| t.album.as_ref().is_some_and(|a| a.id == id));
        if tracks.is_empty() {
            return not_found();
        }
        Ok(AlbumDetail {
            tracks,
            ..AlbumDetail::default()
        })
    }
    fn artists(&self) -> Result<Vec<Artist>> {
        Ok(Vec::new())
    }
    fn artist(&self, _: &str) -> Result<ArtistDetail> {
        not_found()
    }
    fn artist_info(&self, _: &str) -> Result<Option<ArtistInfo>> {
        Ok(None)
    }
    fn top_tracks(&self, _: &ArtistRef, _: u32) -> Result<Tracks> {
        Ok(Vec::new())
    }
    fn similar_tracks(&self, id: &str, count: u32) -> Result<Tracks> {
        let mut tracks = tracks();
        tracks.retain(|t| t.id != id);
        tracks.truncate(count as usize);
        Ok(tracks)
    }
    fn random_tracks(&self, _: &RandomOptions) -> Result<Tracks> {
        Ok(tracks())
    }
    fn track(&self, id: &str) -> Result<Arc<Track>> {
        let track = tracks().into_iter().find(|t| t.id == id);
        track.map_or_else(not_found, Ok)
    }
    fn genres(&self) -> Result<Vec<Genre>> {
        Ok(Vec::new())
    }
    fn tracks_by_genre(&self, _: &str, _: PageOptions) -> Result<Tracks> {
        Ok(tracks())
    }
    fn search(&self, _: &str, _: SearchLimits) -> Result<SearchResult> {
        Ok(SearchResult::default())
    }
    fn starred(&self) -> Result<Starred> {
        Ok(Starred::default())
    }
    fn set_starred(&self, _: StarrableKind, _: &str, _: bool) -> Result<()> {
        Ok(())
    }
    fn playlists(&self) -> Result<Vec<Playlist>> {
        Ok(Vec::new())
    }
    fn playlist(&self, _: &str) -> Result<PlaylistDetail> {
        not_found()
    }
    fn create_playlist(&self, _: &str, _: &[String]) -> Result<Playlist> {
        not_found()
    }
    fn update_playlist(&self, _: &str, _: &PlaylistChanges) -> Result<()> {
        Ok(())
    }
    fn add_to_playlist(&self, _: &str, _: &[String]) -> Result<()> {
        Ok(())
    }
    fn remove_from_playlist(&self, _: &str, _: &[usize]) -> Result<()> {
        Ok(())
    }
    fn reorder_playlist(&self, _: &str, _: &[Arc<Track>]) -> Result<()> {
        Ok(())
    }
    fn delete_playlist(&self, _: &str) -> Result<()> {
        Ok(())
    }
    fn lyrics(&self, _: &Track) -> Result<Option<Lyrics>> {
        Ok(None)
    }
    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        if self.offline {
            return Err(ProviderError::new(ErrorKind::Network, "offline"));
        }
        let (format, rate) = (quality.format, quality.max_bit_rate_kbps);
        Ok(StreamSource {
            url: format!("http://test.local/stream/{}", track.id),
            headers: Vec::new(),
            cache_key: format!(
                "srv1:{}:{}:{}",
                track.id,
                format.unwrap_or("raw"),
                rate.unwrap_or(0)
            ),
            transcoded: format.is_some() || rate.is_some(),
            container: Some("flac".into()),
            time_offset: None,
        })
    }
    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.stream_source(track, quality)
    }
    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        format!("http://test.local/cover/{cover}?size={}", size.unwrap_or(0))
    }
    fn report_playback(&self, event: &PlaybackEvent) -> Result<()> {
        self.reports.lock().push(event.clone());
        Ok(())
    }
}
