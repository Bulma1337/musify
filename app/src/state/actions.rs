//! What the user can do from several places. All of these return at once; results show up in the
//! state, and what went wrong as a message.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};

use gpui::{App, Global};
use musify_core::downloads::sort_favorites;
use musify_core::equalizer::actions::EqMemory;
use musify_core::i18n::{t, t_with};
use musify_core::io;
use musify_core::model::{Playlist, PlaylistDetail, StarrableKind, Track, Tracks};
use musify_core::player::{ContextKind, PlayContext, remote};
use musify_core::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};
use musify_core::reorder::move_items;
use musify_core::settings::Settings;
use musify_ui::{toast, toast_error};

use super::data::{self, error_text, playlist_name};
use super::{AppState as _, Route, background, forget_cover};

/// Asks the server for something and hands over the answer; failures become a message.
pub fn ask<T: Send + 'static>(
    cx: &mut App,
    request: impl FnOnce(&dyn MusicProvider) -> Result<T> + Send + 'static,
    done: impl FnOnce(T, &mut App) + 'static,
) {
    let Some(provider) = cx.provider() else {
        return;
    };
    background(
        cx,
        move || request(&*provider),
        move |result, cx| match result {
            Ok(value) => done(value, cx),
            Err(error) => toast_error(error_text(&error), cx),
        },
    );
}

// --- Playing -------------------------------------------------------------------------------------

/// A play button: starts the album, playlist …, or pauses and continues if it is what plays already.
/// `load` gets its tracks.
pub fn play_or_toggle(
    context: PlayContext,
    load: impl FnOnce(&dyn MusicProvider) -> Result<Tracks> + Send + 'static,
    cx: &mut App,
) {
    if let Some(ticket) = cx.update_player(|player| player.play_or_toggle(&context)) {
        ask(cx, load, move |tracks, cx| {
            cx.update_player(|player| player.play_loaded(ticket, tracks, None, context));
        });
    }
}

/// Like `play_or_toggle` for tracks that are loaded already.
pub fn play_or_toggle_tracks(context: PlayContext, tracks: Tracks, cx: &mut App) {
    cx.update_player(|player| {
        if let Some(ticket) = player.play_or_toggle(&context) {
            player.play_loaded(ticket, tracks, None, context);
        }
    });
}

pub fn play_album(id: &str, name: &str, cx: &mut App) {
    let context = PlayContext::new(ContextKind::Album, Some(id), name);
    let id = id.to_owned();
    play_or_toggle(context, move |server| Ok(server.album(&id)?.tracks), cx);
}

pub fn play_playlist(id: &str, name: &str, cx: &mut App) {
    let context = PlayContext::new(ContextKind::Playlist, Some(id), name);
    let id = id.to_owned();
    play_or_toggle(context, move |server| Ok(server.playlist(&id)?.tracks), cx);
}

pub fn play_artist(id: &str, name: &str, cx: &mut App) {
    let context = PlayContext::new(ContextKind::Artist, Some(id), name);
    let (id, name) = (id.to_owned(), name.to_owned());
    play_or_toggle(
        context,
        move |server| remote::artist_tracks(server, &id, &name),
        cx,
    );
}

pub fn play_liked(cx: &mut App) {
    let context = PlayContext::new(ContextKind::Liked, None, &t("library.likedSongs"));
    // In the order the page shows them.
    play_or_toggle(
        context,
        |server| Ok(sort_favorites(server.starred()?.tracks)),
        cx,
    );
}

pub fn add_to_queue(tracks: Tracks, cx: &mut App) {
    cx.update_player(|player| player.add_to_queue(tracks));
    toast(t("menu.addedToQueue"), cx);
}

pub fn play_next(tracks: Tracks, cx: &mut App) {
    cx.update_player(|player| player.play_next(tracks));
    toast(t("menu.playingNext"), cx);
}

// --- Favorites -----------------------------------------------------------------------------------

/// Whether something is a favorite, including changes that the loaded data (`loaded`) does not show
/// yet.
pub fn is_starred(kind: StarrableKind, id: &str, loaded: bool, cx: &App) -> bool {
    let changes = &cx.services().starred;
    changes.resolve(cx.server_id(), kind, id, loaded)
}

/// Adds favorites or removes them. Shown everywhere at once, and undone if the server refuses.
pub fn set_starred(kind: StarrableKind, ids: Vec<String>, starred: bool, cx: &mut App) {
    let Some(provider) = cx.provider() else {
        return;
    };
    let server = provider.server().id.clone();
    let changes = cx.services().starred.clone();
    let before: Vec<Option<bool>> = ids
        .iter()
        .map(|id| changes.set(&server, kind, id, starred))
        .collect();
    cx.touch();
    background(
        cx,
        move || {
            let mut failed = None;
            for (id, before) in ids.iter().zip(before) {
                if let Err(error) = provider.set_starred(kind, id, starred) {
                    changes.restore(&server, kind, id, before);
                    failed = Some(error);
                }
            }
            failed
        },
        |failed, cx| {
            if let Some(error) = failed {
                toast_error(error_text(&error), cx);
            }
            cx.touch();
            cx.invalidate("");
        },
    );
}

// --- Playlists -----------------------------------------------------------------------------------

fn playlists_changed(id: Option<&str>, cx: &mut App) {
    if let Some(id) = id {
        cx.invalidate(&playlist_name(id));
    }
    cx.invalidate("playlists");
}

fn ids_of(tracks: &[Arc<Track>]) -> Vec<String> {
    tracks.iter().map(|track| track.id.clone()).collect()
}

/// Adds tracks to the end of a playlist; `message` is shown when that worked.
pub fn add_to_playlist(id: &str, track_ids: Vec<String>, message: String, cx: &mut App) {
    let id = id.to_owned();
    let added = id.clone();
    ask(
        cx,
        move |server| server.add_to_playlist(&id, &track_ids),
        move |(), cx| {
            playlists_changed(Some(&added), cx);
            toast(message, cx);
        },
    );
}

/// The track menu's "new playlist": named after the only track, or generally.
pub fn new_playlist_with(tracks: &[Arc<Track>], cx: &mut App) {
    let name = match tracks {
        [track] => track.title.clone(),
        _ => t("menu.newPlaylistName"),
    };
    let ids = ids_of(tracks);
    let title = name.clone();
    ask(
        cx,
        move |server| server.create_playlist(&name, &ids),
        move |_, cx| {
            playlists_changed(None, cx);
            toast(
                t_with("menu.playlistCreated", &[("name", title.into())]),
                cx,
            );
        },
    );
}

/// The library's "new playlist": an empty one, opened at once.
pub fn new_empty_playlist(name: String, cx: &mut App) {
    ask(
        cx,
        move |server| server.create_playlist(&name, &[]),
        |playlist: Playlist, cx| {
            playlists_changed(None, cx);
            cx.navigate(Route::Playlist(playlist.id));
        },
    );
}

/// Name, description or visibility. `done` runs in any case, with whether it worked.
pub fn update_playlist(
    id: &str,
    changes: PlaylistChanges,
    message: String,
    cx: &mut App,
    done: impl FnOnce(bool, &mut App) + 'static,
) {
    let Some(provider) = cx.provider() else {
        return done(false, cx);
    };
    let id = id.to_owned();
    let changed = id.clone();
    background(
        cx,
        move || provider.update_playlist(&id, &changes),
        move |result, cx| {
            match &result {
                Ok(()) => {
                    playlists_changed(Some(&changed), cx);
                    toast(message, cx);
                }
                Err(error) => toast_error(error_text(error), cx),
            }
            done(result.is_ok(), cx);
        },
    );
}

pub fn delete_playlist(playlist: &Playlist, cx: &mut App) {
    let (id, name) = (playlist.id.clone(), playlist.name.clone());
    let deleted = id.clone();
    ask(
        cx,
        move |server| server.delete_playlist(&id),
        move |(), cx| {
            playlists_changed(None, cx);
            toast(t_with("playlist.deleted", &[("name", name.into())]), cx);
            if *cx.route() == Route::Playlist(deleted) {
                cx.navigate(Route::Home);
            }
        },
    );
}

/// Uses an image file as the picture of a playlist.
pub fn set_playlist_image(playlist: &Playlist, file: std::path::PathBuf, cx: &mut App) {
    let covers = cx.services().custom_covers.clone();
    let (server, id) = (playlist.server_id.clone(), playlist.id.clone());
    let changed = id.clone();
    background(
        cx,
        move || {
            let bytes = std::fs::read(file).ok()?;
            let image = musify_core::custom_covers::image_file_to_cover(&bytes).ok()?;
            covers.set(&server, &id, image);
            Some(())
        },
        move |done, cx| match done {
            Some(()) => {
                playlist_image_changed(&changed, cx);
                toast(t("playlist.imageChanged"), cx);
            }
            None => toast_error(t("playlist.imageFailed"), cx),
        },
    );
}

/// Shows the server's picture of a playlist again.
pub fn remove_playlist_image(playlist: &Playlist, cx: &mut App) {
    let covers = cx.services().custom_covers.clone();
    let (server, id) = (playlist.server_id.clone(), playlist.id.clone());
    let changed = id.clone();
    background(
        cx,
        move || covers.remove(&server, &id),
        move |(), cx| playlist_image_changed(&changed, cx),
    );
}

fn playlist_image_changed(id: &str, cx: &mut App) {
    forget_cover(&format!("local:{}:{id}", cx.server_id()), cx);
    playlists_changed(Some(id), cx);
}

thread_local! {
    /// Number of the last edit of the rows of each playlist.
    static LAST_EDIT: RefCell<HashMap<String, u64>> = RefCell::default();
}

/// Edits of playlist rows, one after the other.
static EDITS: LazyLock<io::Ordered> = LazyLock::new(|| io::Ordered::new("playlist-edits"));

fn same_rows(a: &[Arc<Track>], b: &[Arc<Track>]) -> bool {
    let key = |track: &Arc<Track>| (track.id.clone(), track.playlist_entry_id.clone());
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| key(a) == key(b))
}

/// Changes the rows of a playlist: shown at once, written after the edits before it. Edits address
/// rows by position, so nothing is written unless the server still has exactly the rows `shown`.
fn edit_rows(
    shown: &PlaylistDetail,
    rows: Tracks,
    write: impl FnOnce(&dyn MusicProvider) -> Result<()> + Send + 'static,
    message: Option<String>,
    cx: &mut App,
) {
    let Some(provider) = cx.provider() else {
        return;
    };
    let id = shown.playlist.id.clone();
    let before = shown.clone();
    let mut changed = shown.clone();
    changed.playlist.track_count = rows.len() as u32;
    changed.tracks = rows;
    data::set_playlist(changed, cx);
    let edit = LAST_EDIT.with_borrow_mut(|edits| {
        let edit = edits.entry(id.clone()).or_default();
        *edit += 1;
        *edit
    });
    let (sender, result) = futures::channel::oneshot::channel();
    let (rows_before, playlist) = (before.tracks.clone(), id.clone());
    EDITS.run(move || {
        let written = provider.playlist(&playlist).and_then(|on_server| {
            if !same_rows(&on_server.tracks, &rows_before) {
                let text = "The playlist changed on the server";
                return Err(ProviderError::new(ErrorKind::InvalidResponse, text));
            }
            write(&*provider)
        });
        let _ = sender.send(written);
    });
    cx.spawn(async move |cx| {
        let Ok(result) = result.await else { return };
        cx.update(|cx| {
            let is_last = LAST_EDIT.with_borrow(|edits| edits.get(&id) == Some(&edit));
            match result {
                Ok(()) => {
                    if let Some(message) = message {
                        toast(message, cx);
                    }
                }
                Err(error) => {
                    // Not while a later edit waits: the list shows that one's rows.
                    if is_last {
                        data::set_playlist(before, cx);
                    }
                    toast_error(error_text(&error), cx);
                }
            }
            // Also after a failure, to show what the server has now. Loading while more edits wait
            // would show rows that are about to change again.
            if is_last {
                playlists_changed(Some(&id), cx);
            }
        });
    })
    .detach();
}

/// Moves the rows at `from` in front of the row at `to`.
pub fn reorder_playlist(shown: &PlaylistDetail, from: &[usize], to: usize, cx: &mut App) {
    let rows = move_items(&shown.tracks, from, to);
    let (id, order) = (shown.playlist.id.clone(), rows.clone());
    edit_rows(
        shown,
        rows,
        move |server| server.reorder_playlist(&id, &order),
        None,
        cx,
    );
}

/// Removes rows by their positions in the whole playlist.
pub fn remove_from_playlist(shown: &PlaylistDetail, positions: Vec<usize>, cx: &mut App) {
    let rows = shown
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| !positions.contains(i))
        .map(|(_, track)| track.clone())
        .collect();
    let message = t_with("playlist.removed", &[("count", positions.len().into())]);
    let id = shown.playlist.id.clone();
    edit_rows(
        shown,
        rows,
        move |server| server.remove_from_playlist(&id, &positions),
        Some(message),
        cx,
    );
}

// --- Servers -------------------------------------------------------------------------------------

/// Runs a (waiting) call of the session in the background.
pub fn with_session(cx: &App, call: impl FnOnce(&musify_core::session::Session) + Send + 'static) {
    let session = cx.services().session.clone();
    io::run(move || call(&session));
}

/// What the equalizer remembers while the app runs: the bands of the other modes.
#[derive(Default)]
struct EqualizerMemory(EqMemory);

impl Global for EqualizerMemory {}

/// Changes the equalizer with the functions of `musify_core::equalizer`: saved and heard at once.
pub fn change_equalizer<R>(
    cx: &mut App,
    change: impl FnOnce(&mut Settings, &mut EqMemory) -> R,
) -> R {
    let mut memory = std::mem::take(cx.default_global::<EqualizerMemory>());
    let result = cx.update_settings(|settings| change(settings, &mut memory.0));
    cx.set_global(memory);
    result
}
