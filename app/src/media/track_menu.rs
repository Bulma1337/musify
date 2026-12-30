//! The right-click menu for one or more tracks.

use std::sync::Arc;

use gpui::App;
use musify_core::i18n::{t, t_with};
use musify_core::model::{StarrableKind, Track};
use musify_ui::*;

use super::downloads::{self, OfflineTip as _};
use crate::state::actions::{
    add_to_playlist, add_to_queue, is_starred, new_playlist_with, play_next, set_starred,
};
use crate::state::{AppState as _, Route, data};

/// `extra` adds entries of the page, for example "Remove from playlist".
pub fn track_menu(tracks: Vec<Arc<Track>>, extra: impl FnOnce(Menu) -> Menu, cx: &mut App) -> Menu {
    let offline = cx.is_offline();
    let ids: Vec<String> = tracks.iter().map(|track| track.id.clone()).collect();
    let all_starred = tracks
        .iter()
        .all(|track| is_starred(StarrableKind::Track, &track.id, track.starred, cx));
    let single = match &tracks[..] {
        [track] => Some(track.clone()),
        _ => None,
    };
    let artist = single
        .as_ref()
        .and_then(|track| track.artists.first()?.id.clone());
    let album = single.as_ref().and_then(|track| track.album.clone());
    let has_pages = artist.is_some() || album.is_some();
    let playlists = playlist_choices(&tracks, &ids, cx);
    let download = downloads::menu_item(&tracks, cx);
    let (queued, next) = (tracks.clone(), tracks);

    Menu::new()
        .item(
            MenuItem::new(t("menu.addToQueue"))
                .icon(icon(Icon::ListEnd))
                .on_select(move |_, cx| add_to_queue(queued.clone(), cx)),
        )
        .item(
            MenuItem::new(t("menu.playNext"))
                .icon(icon(Icon::ListStart))
                .on_select(move |_, cx| play_next(next.clone(), cx)),
        )
        .separator()
        .item(
            MenuItem::new(t("menu.addToPlaylist"))
                .icon(icon(Icon::ListPlus))
                .disabled(offline)
                .with_tip_if(offline)
                .submenu(playlists),
        )
        .item({
            let accent = cx.accent().base;
            let (label, message) = if all_starred {
                ("menu.removeFromLiked", "menu.removedFromLiked")
            } else {
                ("menu.addToLiked", "menu.addedToLiked")
            };
            let heart = icon(Icon::Heart).filled(all_starred);
            MenuItem::new(t(label))
                .icon(if all_starred {
                    heart.color(accent)
                } else {
                    heart
                })
                .disabled(offline)
                .with_tip_if(offline)
                .on_select(move |_, cx| {
                    set_starred(StarrableKind::Track, ids.clone(), !all_starred, cx);
                    toast(t(message), cx);
                })
        })
        .item(download)
        .with(extra)
        .with(|menu| if has_pages { menu.separator() } else { menu })
        .items(artist.map(|id| {
            MenuItem::new(t("menu.goToArtist"))
                .icon(icon(Icon::Mic2))
                .on_select(move |_, cx| cx.navigate(Route::Artist(id.clone())))
        }))
        .items(album.map(|album| {
            MenuItem::new(t("menu.goToAlbum"))
                .icon(icon(Icon::Disc3))
                .on_select(move |_, cx| cx.navigate(Route::Album(album.id.clone())))
        }))
}

/// "New playlist" and all playlists that can be changed.
fn playlist_choices(tracks: &[Arc<Track>], ids: &[String], cx: &mut App) -> Menu {
    let playlists = data::playlists(cx).data;
    let new = tracks.to_vec();
    let choices = playlists.iter().flat_map(|list| list.iter());
    let choices = choices.filter(|playlist| !playlist.read_only);
    Menu::new()
        .item(
            MenuItem::new(t("menu.newPlaylist"))
                .icon(icon(Icon::Plus))
                .on_select(move |_, cx| new_playlist_with(&new, cx)),
        )
        .separator()
        .items(choices.map(|playlist| {
            let (id, name, ids) = (playlist.id.clone(), playlist.name.clone(), ids.to_vec());
            MenuItem::new(name.clone()).on_select(move |_, cx| {
                let message = t_with("menu.addedToPlaylist", &[("name", name.clone().into())]);
                add_to_playlist(&id, ids.clone(), message, cx);
            })
        }))
}
