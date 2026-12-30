//! The interface every server adapter implements.
//!
//! All calls block and run on the I/O threads (`crate::io`), never on the UI thread.

use std::sync::Arc;

use crate::model::*;

pub type Result<T, E = ProviderError> = std::result::Result<T, E>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Auth,
    Network,
    Timeout,
    NotFound,
    Unsupported,
    Server,
    InvalidResponse,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    pub kind: ErrorKind,
    /// For logs; never contains credentials. The UI shows a translated text for `kind`.
    pub message: String,
    /// HTTP status or server error code, if any.
    pub code: Option<i64>,
}

impl ProviderError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            code: None,
        }
    }

    pub fn with_code(kind: ErrorKind, message: impl Into<String>, code: i64) -> Self {
        Self {
            code: Some(code),
            ..Self::new(kind, message)
        }
    }

    pub fn unsupported(what: &str) -> Self {
        Self::new(ErrorKind::Unsupported, format!("{what} is not supported"))
    }

    /// Whether the server could not be reached, as opposed to it answering with an error. Some
    /// statuses mean "not right now": a proxy in front of a stopped server, a server still starting.
    pub fn is_unreachable(&self) -> bool {
        match self.kind {
            ErrorKind::Network | ErrorKind::Timeout => true,
            ErrorKind::Server => matches!(self.code, Some(408 | 429 | 502 | 503 | 504)),
            _ => false,
        }
    }
}

pub trait MusicProvider: Send + Sync {
    fn server(&self) -> &ServerConfig;
    fn capabilities(&self) -> &Capabilities;
    /// Serves downloads only, because the server cannot be reached.
    fn is_offline(&self) -> bool {
        false
    }

    /// Cheap authenticated request to check that the connection works.
    fn ping(&self) -> Result<()>;

    // --- Browsing --------------------------------------------------------------------------------
    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>>;
    fn album(&self, id: &str) -> Result<AlbumDetail>;
    fn artists(&self) -> Result<Vec<Artist>>;
    fn artist(&self, id: &str) -> Result<ArtistDetail>;
    fn artist_info(&self, id: &str) -> Result<Option<ArtistInfo>>;
    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks>;
    fn similar_tracks(&self, track_id: &str, count: u32) -> Result<Tracks>;
    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks>;
    fn track(&self, id: &str) -> Result<Arc<Track>>;
    fn genres(&self) -> Result<Vec<Genre>>;
    fn tracks_by_genre(&self, genre: &str, page: PageOptions) -> Result<Tracks>;
    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult>;

    // --- Favorites (favorite tracks, saved albums, favorite artists) ------------------------------
    fn starred(&self) -> Result<Starred>;
    fn set_starred(&self, kind: StarrableKind, id: &str, starred: bool) -> Result<()>;
    /// `None` removes the rating.
    fn set_rating(&self, _track_id: &str, _rating: Option<u8>) -> Result<()> {
        Err(ProviderError::unsupported("rating"))
    }

    // --- Playlists -------------------------------------------------------------------------------
    fn playlists(&self) -> Result<Vec<Playlist>>;
    fn playlist(&self, id: &str) -> Result<PlaylistDetail>;
    fn create_playlist(&self, name: &str, track_ids: &[String]) -> Result<Playlist>;
    fn update_playlist(&self, id: &str, changes: &PlaylistChanges) -> Result<()>;
    fn add_to_playlist(&self, id: &str, track_ids: &[String]) -> Result<()>;
    /// Removes entries by their current 0-based positions.
    fn remove_from_playlist(&self, id: &str, indices: &[usize]) -> Result<()>;
    /// Applies a new order. `tracks` is the complete playlist in the desired order, as returned by
    /// `playlist` (entry ids are needed by servers that move entries individually).
    fn reorder_playlist(&self, id: &str, tracks: &[Arc<Track>]) -> Result<()>;
    fn delete_playlist(&self, id: &str) -> Result<()>;

    // --- Lyrics ----------------------------------------------------------------------------------
    /// Lyrics provided by the server itself. Other sources are handled in `crate::lyrics`.
    fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>>;

    // --- Media (these only build addresses and never block) ----------------------------------------
    /// Fails in offline mode for tracks that are not downloaded.
    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource>;
    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource>;
    /// URL and headers for an image. `size` is the requested edge length in px (servers may round).
    /// The URL may carry credentials: never log it or use it as a cache key.
    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String;

    // --- Reporting -------------------------------------------------------------------------------
    fn report_playback(&self, event: &PlaybackEvent) -> Result<()>;

    // --- Cross-device play queue (only with `Capabilities::play_queue_sync`) -------------------------
    fn save_play_queue(&self, _queue: &SavedPlayQueue) -> Result<()> {
        Err(ProviderError::unsupported("play queue sync"))
    }
    fn play_queue(&self) -> Result<Option<SavedPlayQueue>> {
        Ok(None)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaylistChanges {
    pub name: Option<String>,
    pub comment: Option<String>,
    pub public: Option<bool>,
}

/// Result of probing an address before the login.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerProbe {
    pub kind: ServerKind,
    pub server_type: Option<String>,
    pub server_version: Option<String>,
    /// Normalized base URL that answered.
    pub url: String,
}

/// Credentials entered in the login dialog.
#[derive(Clone)]
pub struct LoginInput {
    pub url: String,
    pub username: String,
    /// Password, or an API key when `username` is empty.
    pub password: String,
    pub name: Option<String>,
}

pub struct LoginResult {
    pub server: ServerConfig,
    /// What goes into the keyring (password, API key or access token).
    pub secret: String,
}

/// One kind of server: finds out whether an address belongs to it, signs in and connects.
pub trait ProviderFactory: Send + Sync {
    /// `None`: something answered, but not this kind of server.
    fn probe(&self, url: &str) -> Result<Option<ServerProbe>>;
    fn login(&self, input: &LoginInput, probe: &ServerProbe) -> Result<LoginResult>;
    /// Creates a ready provider (capabilities discovered) from the stored config and secret.
    fn connect(&self, server: &ServerConfig, secret: &str) -> Result<Arc<dyn MusicProvider>>;
}
