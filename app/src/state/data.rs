//! What pages load from the server. Every function returns what is known and starts loading the rest,
//! so they are simply called while drawing. The names are what `cx.invalidate` works with.

use std::time::Duration;

use gpui::App;
use musify_audio::api::DeviceInfo;
use musify_core::auto_playlists::{self, AutoPlaylist, AutoRef, auto_slug};
use musify_core::history::ranges::{StatsRange, range_bounds, range_key};
use musify_core::history::{HistoryError, Summary};
use musify_core::i18n::{t, t_with};
use musify_core::model::*;
use musify_core::provider::{ErrorKind, ProviderError};
use musify_core::session::error_text as text_of;

use super::{AppState as _, Query, queries};

/// Library data changes rarely.
pub const STALE: Duration = Duration::from_secs(5 * 60);
/// The history changes with everything played; then "history/" is loaded again anyway.
const HISTORY: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Albums of a shelf on the home page.
pub const SHELF_ALBUMS: u32 = 24;
const TOP_TRACKS: u32 = 10;

/// What to tell the user about a failed request.
pub fn error_text(error: &ProviderError) -> String {
    match text_of(error) {
        (key, None) => t(key),
        (key, Some(code)) => t_with(key, &[("code", code.into())]),
    }
}

/// Name of a playlist's data.
pub fn playlist_name(id: &str) -> String {
    format!("playlist/{id}")
}

pub fn album_list(kind: AlbumListType, size: u32, cx: &mut App) -> Query<Vec<Album>> {
    // "Random" is a new selection on every visit.
    let stale = match kind {
        AlbumListType::Random => Duration::ZERO,
        _ => STALE,
    };
    cx.query(format!("albums/{kind:?}/{size}"), stale, move |fetch| {
        let options = AlbumListOptions {
            size: Some(size),
            ..AlbumListOptions::default()
        };
        fetch.provider.album_list(kind, &options)
    })
}

pub fn genre_albums(genre: &str, size: u32, cx: &mut App) -> Query<Vec<Album>> {
    let genre = genre.to_owned();
    cx.query(
        format!("albums/genre/{genre}/{size}"),
        STALE,
        move |fetch| {
            let options = AlbumListOptions {
                size: Some(size),
                genre: Some(genre.clone()),
                ..AlbumListOptions::default()
            };
            fetch.provider.album_list(AlbumListType::ByGenre, &options)
        },
    )
}

pub fn album(id: &str, cx: &mut App) -> Query<AlbumDetail> {
    let id = id.to_owned();
    cx.query(format!("album/{id}"), STALE, move |fetch| {
        fetch.provider.album(&id)
    })
}

pub fn artist(id: &str, cx: &mut App) -> Query<ArtistDetail> {
    let id = id.to_owned();
    cx.query(format!("artist/{id}"), STALE, move |fetch| {
        fetch.provider.artist(&id)
    })
}

/// Biography, picture and similar artists. Nothing for servers that don't have them.
pub fn artist_info(id: &str, cx: &mut App) -> Query<Option<ArtistInfo>> {
    if !cx.provider().is_some_and(|p| p.capabilities().artist_info) {
        return Query::default();
    }
    let id = id.to_owned();
    cx.query(format!("artistInfo/{id}"), DAY, move |fetch| {
        fetch.provider.artist_info(&id)
    })
}

/// The most played tracks of an artist. Nothing for servers that don't have them.
pub fn top_tracks(artist: &ArtistRef, cx: &mut App) -> Query<Tracks> {
    if !cx.provider().is_some_and(|p| p.capabilities().top_tracks) {
        return Query::default();
    }
    let artist = artist.clone();
    let name = artist.id.as_ref().unwrap_or(&artist.name);
    cx.query(format!("topTracks/{name}"), STALE, move |fetch| {
        fetch.provider.top_tracks(&artist, TOP_TRACKS)
    })
}

pub fn playlists(cx: &mut App) -> Query<Vec<Playlist>> {
    cx.query("playlists", STALE, |fetch| {
        let covers = &fetch.services.custom_covers;
        let list = fetch.provider.playlists()?;
        Ok(list
            .into_iter()
            .map(|p| covers.with_custom_cover(p))
            .collect())
    })
}

pub fn playlist(id: &str, cx: &mut App) -> Query<PlaylistDetail> {
    let name = playlist_name(id);
    let id = id.to_owned();
    cx.query(name, STALE, move |fetch| {
        let mut detail = fetch.provider.playlist(&id)?;
        let covers = &fetch.services.custom_covers;
        detail.playlist = covers.with_custom_cover(detail.playlist);
        Ok(detail)
    })
}

/// Shows a playlist like this until it is loaded again.
pub fn set_playlist(detail: PlaylistDetail, cx: &mut App) {
    let name = playlist_name(&detail.playlist.id);
    let server = detail.playlist.server_id.clone();
    queries::set(cx, &server, &name, detail);
}

pub fn starred(cx: &mut App) -> Query<Starred> {
    cx.query("starred", STALE, |fetch| fetch.provider.starred())
}

pub fn genres(cx: &mut App) -> Query<Vec<Genre>> {
    cx.query("genres", HOUR, |fetch| fetch.provider.genres())
}

/// Results for what is typed in the search field (not for an empty text).
pub fn search(text: &str, cx: &mut App) -> Query<SearchResult> {
    let text = text.trim().to_owned();
    cx.query(format!("search/{text}"), STALE, move |fetch| {
        let limits = SearchLimits {
            artists: Some(12),
            albums: Some(12),
            tracks: Some(25),
            offset: None,
        };
        fetch.provider.search(&text, limits)
    })
}

// --- From the listening history on this computer --------------------------------------------------

fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

fn history_error(error: HistoryError) -> ProviderError {
    ProviderError::new(ErrorKind::InvalidResponse, error.to_string())
}

/// Listening statistics of a range, with top lists of at most `top` entries.
pub fn stats(range: StatsRange, top: u32, cx: &mut App) -> Query<Summary> {
    let name = format!("history/stats/{}/{top}", range_key(range));
    cx.query(name, HISTORY, move |fetch| {
        let bounds = range_bounds(range, now_ms());
        let server = &fetch.provider.server().id;
        let history = &fetch.services.history;
        history
            .summary(server, bounds.from, bounds.to, top)
            .map_err(history_error)
    })
}

/// Calendar years with listening history, ascending.
pub fn history_years(cx: &mut App) -> Query<Vec<i32>> {
    cx.query("history/years", HISTORY, |fetch| {
        let server = &fetch.provider.server().id;
        fetch.services.history.years(server).map_err(history_error)
    })
}

/// Days since the first listening, counting both ends (0 without history).
pub fn history_days(cx: &mut App) -> Query<i64> {
    cx.query("history/days", HISTORY, |fetch| {
        let server = &fetch.provider.server().id;
        auto_playlists::history_days(&fetch.services.history, server, now_ms())
            .map_err(history_error)
    })
}

/// The tracks of an automatic playlist. The first load may take a while: the server is asked for
/// each track.
pub fn auto_playlist(auto: AutoRef, cx: &mut App) -> Query<AutoPlaylist> {
    let name = format!("history/auto/{}", auto_slug(auto));
    cx.query(name, HISTORY, move |fetch| {
        let (provider, history) = (&*fetch.provider, &fetch.services.history);
        auto_playlists::load_auto_playlist(provider, history, auto, now_ms()).map_err(history_error)
    })
}

/// The automatic playlists to show on the home page: switched on, and with enough history.
pub fn available_auto_playlists(cx: &mut App) -> Query<Vec<AutoRef>> {
    let prefs = cx.settings().auto_playlists;
    let most_played = album_list(AlbumListType::MostPlayed, SHELF_ALBUMS, cx);
    let server_has_plays = most_played.data.is_some_and(|albums| !albums.is_empty());
    let name = format!("history/available/{prefs:?}/{server_has_plays}");
    cx.query(name, HISTORY, move |fetch| {
        let server = &fetch.provider.server().id;
        let history = &fetch.services.history;
        auto_playlists::available_auto_playlists(
            history,
            server,
            &prefs,
            server_has_plays,
            now_ms(),
        )
        .map_err(history_error)
    })
}

// --- This computer --------------------------------------------------------------------------------

/// The output devices, the default one first, then by name. `cx.invalidate("devices")` looks again.
pub fn output_devices(cx: &mut App) -> Query<Vec<DeviceInfo>> {
    cx.query("devices", Duration::ZERO, |fetch| {
        let mut devices = fetch.services.engine.list_devices();
        devices.sort_by_key(|device| (!device.is_default, device.name.to_lowercase()));
        Ok(devices)
    })
}
