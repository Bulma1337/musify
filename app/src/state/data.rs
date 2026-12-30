//! What pages load from the server. Every function returns what is known and starts loading the rest,
//! so they are simply called while drawing. The names are what `cx.invalidate` works with.

use std::time::Duration;

use gpui::App;
use musify_core::i18n::{t, t_with};
use musify_core::model::*;
use musify_core::provider::ProviderError;
use musify_core::session::error_text as text_of;

use super::{AppState as _, Query, queries};

/// Library data changes rarely.
pub const STALE: Duration = Duration::from_secs(5 * 60);
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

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
