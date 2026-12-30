//! The subset of Jellyfin's JSON (12.x schemas) that Musify reads. Names are the server's
//! PascalCase. Servers and plugins leave out null fields, so everything is optional, and a field of
//! an unexpected shape counts as missing instead of failing the whole answer.

use std::collections::HashMap;

use serde::Deserialize;
use serde::de::{DeserializeOwned, Deserializer};
use serde_json::Value;

/// Missing, null or of another shape all mean "not there".
fn lenient<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned + Default,
{
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).unwrap_or_default())
}

/// Like `lenient` for lists: an entry of the wrong shape is skipped, not the whole list.
fn entries<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let Value::Array(values) = Value::deserialize(deserializer)? else {
        return Ok(Vec::new());
    };
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireNameId {
    #[serde(deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireUserData {
    #[serde(deserialize_with = "lenient")]
    pub play_count: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub is_favorite: Option<bool>,
    /// ISO timestamp.
    #[serde(deserialize_with = "lenient")]
    pub last_played_date: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireMediaStream {
    #[serde(rename = "Type", deserialize_with = "lenient")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub codec: Option<String>,
    /// bit/s
    #[serde(deserialize_with = "lenient")]
    pub bit_rate: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub bit_depth: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub channels: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub sample_rate: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireMediaSource {
    #[serde(deserialize_with = "lenient")]
    pub container: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub size: Option<f64>,
    /// bit/s, whole file.
    #[serde(deserialize_with = "lenient")]
    pub bitrate: Option<f64>,
    #[serde(deserialize_with = "entries")]
    pub media_streams: Vec<WireMediaStream>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireExternalUrl {
    #[serde(deserialize_with = "lenient")]
    pub url: Option<String>,
}

/// `BaseItemDto`: songs, albums, artists, playlists and genres.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireItem {
    #[serde(deserialize_with = "lenient")]
    pub id: String,
    #[serde(deserialize_with = "lenient")]
    pub name: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub container: Option<String>,
    #[serde(deserialize_with = "entries")]
    pub media_sources: Vec<WireMediaSource>,
    #[serde(deserialize_with = "lenient")]
    pub run_time_ticks: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub production_year: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub index_number: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub parent_index_number: Option<f64>,
    #[serde(deserialize_with = "entries")]
    pub genres: Vec<String>,
    /// Display names of the performing artists (parallel to `artist_items`).
    #[serde(deserialize_with = "entries")]
    pub artists: Vec<String>,
    #[serde(deserialize_with = "entries")]
    pub artist_items: Vec<WireNameId>,
    #[serde(deserialize_with = "lenient")]
    pub album_artist: Option<String>,
    #[serde(deserialize_with = "entries")]
    pub album_artists: Vec<WireNameId>,
    #[serde(deserialize_with = "lenient")]
    pub album: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub album_id: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub album_primary_image_tag: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub image_tags: HashMap<String, String>,
    #[serde(deserialize_with = "lenient")]
    pub user_data: Option<WireUserData>,
    #[serde(deserialize_with = "lenient")]
    pub date_created: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub overview: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub child_count: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub song_count: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub album_count: Option<f64>,
    /// dB
    #[serde(deserialize_with = "lenient")]
    pub normalization_gain: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub album_normalization_gain: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub provider_ids: HashMap<String, String>,
    #[serde(deserialize_with = "entries")]
    pub external_urls: Vec<WireExternalUrl>,
    /// Only present on items inside a playlist.
    #[serde(deserialize_with = "lenient")]
    pub playlist_item_id: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub can_delete: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireQueryResult {
    #[serde(deserialize_with = "entries")]
    pub items: Vec<WireItem>,
    #[serde(deserialize_with = "lenient")]
    pub total_record_count: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireUser {
    #[serde(deserialize_with = "lenient")]
    pub id: Option<String>,
}

/// Holds the access token, so it cannot be printed.
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireAuthResult {
    #[serde(deserialize_with = "lenient")]
    pub access_token: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub user: Option<WireUser>,
}

/// The answer to creating a playlist.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireCreated {
    #[serde(deserialize_with = "lenient")]
    pub id: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireShare {
    #[serde(deserialize_with = "lenient")]
    pub user_id: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub can_edit: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WirePlaylistDto {
    #[serde(deserialize_with = "lenient")]
    pub open_access: Option<bool>,
    #[serde(deserialize_with = "entries")]
    pub shares: Vec<WireShare>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireLyricCue {
    /// Offsets into the line in UTF-16 units.
    #[serde(deserialize_with = "lenient")]
    pub position: Option<f64>,
    #[serde(deserialize_with = "lenient")]
    pub end_position: Option<f64>,
    /// ticks
    #[serde(deserialize_with = "lenient")]
    pub start: Option<f64>,
    /// ticks
    #[serde(deserialize_with = "lenient")]
    pub end: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireLyricLine {
    #[serde(deserialize_with = "lenient")]
    pub text: Option<String>,
    /// ticks; missing for unsynced lines.
    #[serde(deserialize_with = "lenient")]
    pub start: Option<f64>,
    #[serde(deserialize_with = "entries")]
    pub cues: Vec<WireLyricCue>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireLyricMetadata {
    /// ticks
    #[serde(deserialize_with = "lenient")]
    pub offset: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WireLyricDto {
    #[serde(deserialize_with = "lenient")]
    pub metadata: Option<WireLyricMetadata>,
    #[serde(deserialize_with = "entries")]
    pub lyrics: Vec<WireLyricLine>,
}
