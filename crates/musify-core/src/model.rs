//! Server-independent music model.
//!
//! The adapters (Subsonic/OpenSubsonic, Jellyfin) map their wire formats onto these types, so the UI,
//! the player and the statistics never see server-specific shapes. All ids are opaque strings scoped
//! to one server. The serialized form (camelCase, missing instead of null) is what Musify 1.x saved.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Tracks are shared between lists, the queue and the pages showing them.
pub type Tracks = Vec<Arc<Track>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServerKind {
    Subsonic,
    Jellyfin,
}

/// How a Subsonic server is signed in to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthMode {
    /// md5 token and salt (default).
    Token,
    /// Legacy `p=enc:` for servers without token support.
    Password,
    /// OpenSubsonic `apiKeyAuthentication`.
    ApiKey,
}

/// A configured server connection. Secrets (password, token) are stored separately in the OS keyring.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub id: String,
    pub kind: ServerKind,
    /// User-facing label, e.g. "Navidrome Zuhause".
    pub name: String,
    /// Base URL without trailing slash, e.g. "https://music.example.com".
    pub url: String,
    #[serde(default)]
    pub username: String,
    /// Jellyfin user id (Subsonic has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Reported server software, e.g. "navidrome", "gonic", "jellyfin".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_version: Option<String>,
    /// Accept self-signed TLS certificates (home servers). Opt-in per server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_insecure_tls: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_mode: Option<AuthMode>,
    /// ISO timestamp when the server was added.
    #[serde(default)]
    pub added_at: String,
}

/// How playlist reordering is applied on a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaylistReorder {
    #[default]
    Replace,
    Move,
    RemoveAdd,
}

/// What a connected server supports. The UI hides features whose flag is false.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capabilities {
    pub lyrics: bool,
    /// Server lyrics can be time-synced.
    pub synced_lyrics: bool,
    /// Word-level (karaoke) timing is available.
    pub word_synced_lyrics: bool,
    /// Similar songs / instant mix for autoplay and "Shuffle+".
    pub similar_tracks: bool,
    /// Artist biography and images.
    pub artist_info: bool,
    pub top_tracks: bool,
    /// The play queue can be saved on the server and resumed on other devices.
    pub play_queue_sync: bool,
    /// Transcoded streams can start at an offset (needed to seek in non-seekable transcodes).
    pub transcode_offset: bool,
    pub playlist_reorder: PlaylistReorder,
    /// Playlists have a public/private flag.
    pub public_playlists: bool,
    /// 1–5 star ratings.
    pub ratings: bool,
    /// Server-side transcoding is available (otherwise only original files can be streamed).
    pub transcoding: bool,
}

/// Opaque reference to an image (album cover, artist picture, playlist mosaic). Resolved by
/// `MusicProvider::cover_url`; a `data:` URL is a cover the user picked.
pub type CoverRef = String;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ArtistRef {
    /// Missing when the server only knows the name (e.g. a "feat." credit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AlbumRef {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayGain {
    /// dB
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_gain: Option<f64>,
    /// dB
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_gain: Option<f64>,
    /// Linear peak (1.0 = 0 dBFS).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_peak: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_peak: Option<f64>,
}

/// Technical properties of the original file, used for the quality badge and engine hints.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFormat {
    /// File suffix/container, e.g. "flac", "mp3", "m4a", "opus".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// Codec name if known, e.g. "flac", "alac", "aac", "opus".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// kbit/s
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_rate: Option<f64>,
    /// Hz
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Track {
    pub id: String,
    pub server_id: String,
    pub title: String,
    /// Performing artists in display order.
    pub artists: Vec<ArtistRef>,
    /// Display string as the server provides it ("A feat. B"), falls back to joined artist names.
    pub artist_line: String,
    pub album_artists: Vec<ArtistRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<AlbumRef>,
    #[serde(deserialize_with = "whole_ms")]
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    pub format: AudioFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_gain: Option<ReplayGain>,
    /// None = unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
    pub starred: bool,
    /// ISO timestamp the track was favorited.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_count: Option<u64>,
    /// ISO timestamp of the last play known to the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played_at: Option<String>,
    /// 1–5, None = unrated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub music_brainz_id: Option<String>,
    /// Entry id inside a playlist (Jellyfin needs it to move/remove entries).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub playlist_entry_id: Option<String>,
}

/// Musify 1.x kept all numbers as floating point, so saved durations can have a fraction.
fn whole_ms<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(f64::deserialize(d)?.max(0.0).round() as u64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReleaseType {
    Album,
    Single,
    Ep,
    Compilation,
    Live,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Album {
    pub id: String,
    pub server_id: String,
    pub name: String,
    pub artists: Vec<ArtistRef>,
    pub artist_line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
    pub genres: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    pub track_count: u32,
    #[serde(deserialize_with = "whole_ms")]
    pub duration_ms: u64,
    /// ISO timestamp the album was added to the server library.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_at: Option<String>,
    pub starred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_played_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_type: Option<ReleaseType>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlbumDetail {
    pub album: Album,
    pub tracks: Tracks,
    /// Disc subtitles by disc number, if the server provides them.
    pub disc_titles: Vec<(u32, String)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Artist {
    pub id: String,
    pub server_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_count: Option<u32>,
    pub starred: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starred_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistDetail {
    pub artist: Artist,
    /// Albums where this artist is the album artist, newest first.
    pub albums: Vec<Album>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistInfo {
    /// Plain text or simple HTML from the server (strip the tags before showing it).
    pub biography: Option<String>,
    /// Large external artist image, if any.
    pub image_url: Option<String>,
    pub similar_artists: Vec<Artist>,
    pub external_url: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Playlist {
    pub id: String,
    pub server_id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub public: bool,
    pub track_count: u32,
    #[serde(deserialize_with = "whole_ms")]
    pub duration_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<CoverRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed_at: Option<String>,
    /// True when the current user cannot edit it (smart playlist, owned by someone else).
    pub read_only: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistDetail {
    pub playlist: Playlist,
    pub tracks: Tracks,
}

/// Everything with a list of tracks can be shown as a table and played.
macro_rules! track_holders {
    ($($holder:ty),+) => {$(
        impl AsRef<[Arc<Track>]> for $holder {
            fn as_ref(&self) -> &[Arc<Track>] {
                &self.tracks
            }
        }
    )+};
}

track_holders!(AlbumDetail, PlaylistDetail, Starred, SearchResult);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Genre {
    pub name: String,
    pub track_count: Option<u32>,
    pub album_count: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResult {
    pub artists: Vec<Artist>,
    pub albums: Vec<Album>,
    pub tracks: Tracks,
}

/// Favorite tracks, saved albums and favorite artists.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Starred {
    pub tracks: Tracks,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricWord {
    pub start_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<i64>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    /// Missing for unsynced lyrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<i64>,
    pub text: String,
    /// Word timing for karaoke display, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<LyricWord>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LyricsSource {
    #[default]
    Server,
    Local,
    Lrclib,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    /// Applied on top of line times: displayed time = `start_ms + offset_ms`.
    #[serde(default)]
    pub offset_ms: i64,
    /// ISO 639 language code if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub source: LyricsSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlbumListType {
    RecentlyPlayed,
    RecentlyAdded,
    MostPlayed,
    Random,
    Starred,
    AlphabeticalByName,
    AlphabeticalByArtist,
    HighestRated,
    ByYear,
    ByGenre,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AlbumListOptions {
    pub size: Option<u32>,
    pub offset: Option<u32>,
    /// Required for `ByGenre`.
    pub genre: Option<String>,
    /// Required for `ByYear`.
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PageOptions {
    pub size: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct RandomOptions {
    pub size: Option<u32>,
    pub genre: Option<String>,
    pub from_year: Option<i32>,
    pub to_year: Option<i32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SearchLimits {
    pub artists: Option<u32>,
    pub albums: Option<u32>,
    pub tracks: Option<u32>,
    pub offset: Option<u32>,
}

/// Requested stream or download quality. No `max_bit_rate_kbps` = the original file, untouched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StreamQuality {
    pub max_bit_rate_kbps: Option<u32>,
    /// Target codec when transcoding, e.g. "opus", "mp3", "aac". Ignored for original quality.
    pub format: Option<&'static str>,
}

/// Everything the engine and the downloader need to fetch one track.
#[derive(Clone, PartialEq)]
pub struct StreamSource {
    /// May carry credentials: never log, cache or show it.
    pub url: String,
    /// Extra request headers (e.g. Jellyfin's Authorization).
    pub headers: Vec<(String, String)>,
    /// Stable cache key that never contains credentials: server id + track id + quality.
    pub cache_key: String,
    /// The server transcodes (byte ranges may not be seekable).
    pub transcoded: bool,
    /// Expected container if known, e.g. "flac", "mp3".
    pub container: Option<String>,
    /// How to restart a transcoded stream at an offset, if supported.
    pub time_offset: Option<musify_audio::api::TimeOffsetParam>,
}

impl std::fmt::Debug for StreamSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSource")
            .field("cache_key", &self.cache_key)
            .field("transcoded", &self.transcoded)
            .field("container", &self.container)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlaybackEvent {
    Start {
        track_id: String,
        position_ms: u64,
    },
    Progress {
        track_id: String,
        position_ms: u64,
        paused: bool,
    },
    Stop {
        track_id: String,
        position_ms: u64,
    },
    /// A completed listen that counts as a play. `played_at` is in ms since the epoch.
    Scrobble {
        track_id: String,
        played_at: i64,
    },
}

/// A play queue saved on the server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedPlayQueue {
    pub track_ids: Vec<String>,
    /// The queued tracks themselves (when loading; saving only needs the ids).
    pub tracks: Tracks,
    pub current_id: Option<String>,
    pub position_ms: u64,
    /// ISO timestamp.
    pub changed_at: Option<String>,
    pub changed_by: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StarrableKind {
    Track,
    Album,
    Artist,
}
