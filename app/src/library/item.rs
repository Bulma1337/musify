//! One entry of the library: a playlist, an album, an artist or the favorites.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Role, SharedString, Stateful, Window, div, px,
};
use musify_core::downloads::{CollectionKind, FAVORITES_ID};
use musify_core::i18n::{t, t_with};
use musify_core::library::dnd::{accepts_tracks, entry_drag};
use musify_core::library::{EntryKind, LibraryEntry};
use musify_core::player::ContextKind;
use musify_ui::*;

use super::{LibrarySidebar, List};
use crate::media::{Cover, Fallback, TrackDrag, downloaded_glyph};
use crate::state::actions::{
    add_to_playlist, play_album, play_artist, play_liked, play_playlist, set_starred,
};
use crate::state::{AppState as _, Route};

/// Edge length of the cover.
const COVER: f32 = 48.;
/// The border that lights up while something is dragged over a row; part of the row's padding.
const EDGE: f32 = 2.;

fn route(entry: &LibraryEntry) -> Route {
    let id = entry.id.clone().unwrap_or_default();
    match entry.kind {
        EntryKind::Liked => Route::Liked,
        EntryKind::Playlist => Route::Playlist(id),
        EntryKind::Album => Route::Album(id),
        EntryKind::Artist => Route::Artist(id),
    }
}

fn context_kind(kind: EntryKind) -> ContextKind {
    match kind {
        EntryKind::Liked => ContextKind::Liked,
        EntryKind::Playlist => ContextKind::Playlist,
        EntryKind::Album => ContextKind::Album,
        EntryKind::Artist => ContextKind::Artist,
    }
}

/// Plays an entry, or pauses and continues it when it is the one already loaded.
fn play(entry: &LibraryEntry, cx: &mut App) {
    let id = entry.id.as_deref().unwrap_or("");
    match entry.kind {
        EntryKind::Liked => play_liked(cx),
        EntryKind::Playlist => play_playlist(id, &entry.title, cx),
        EntryKind::Album => play_album(id, &entry.title, cx),
        EntryKind::Artist => play_artist(id, &entry.title, cx),
    }
}

fn drop_tracks(entry: &LibraryEntry, drag: &TrackDrag, cx: &mut App) {
    let ids = drag.track_ids.clone();
    if ids.is_empty() {
        return;
    }
    let message = t_with(
        "libraryExtras.addedToPlaylist",
        &[
            ("count", ids.len().into()),
            ("name", entry.title.clone().into()),
        ],
    );
    match (entry.kind, &entry.id) {
        (EntryKind::Liked, _) => {
            if cx.provider().is_some() {
                set_starred(musify_core::model::StarrableKind::Track, ids, true, cx);
                toast(message, cx);
            }
        }
        (EntryKind::Playlist, Some(id)) => add_to_playlist(id, ids, message, cx),
        _ => {}
    }
}

/// Filled when everything is on this computer, grey while it loads. Artists can't be downloaded.
fn download_state(entry: &LibraryEntry, cx: &App) -> Option<Stateful<gpui::Div>> {
    let (kind, id) = match entry.kind {
        EntryKind::Liked => (CollectionKind::Favorites, FAVORITES_ID),
        EntryKind::Playlist => (CollectionKind::Playlist, entry.id.as_deref()?),
        EntryKind::Album => (CollectionKind::Album, entry.id.as_deref()?),
        EntryKind::Artist => return None,
    };
    let status = cx
        .services()
        .downloads
        .collection_status(cx.server_id(), kind, id);
    if !status.registered || status.total == 0 {
        return None;
    }
    let mark = div().id("download-state").flex_none();
    if status.done == status.total {
        Some(
            mark.tip(t("downloads.indicator.done"))
                .child(downloaded_glyph(14., 1., cx.accent())),
        )
    } else if status.active > 0 {
        Some(
            mark.tip(t("downloads.indicator.pending"))
                .child(icon(Icon::CircleArrowDown).size(14.).color(theme::muted())),
        )
    } else {
        None
    }
}

/// Pin, and for playlists the folders.
fn menu(
    entry: &LibraryEntry,
    pinned: bool,
    folder_id: Option<&str>,
    sidebar: &Entity<LibrarySidebar>,
    cx: &App,
) -> Menu {
    let key = entry.key.clone();
    let (sign, label) = if pinned {
        (Icon::PinOff, "libraryExtras.unpin")
    } else {
        (Icon::Pin, "libraryExtras.pin")
    };
    let pin = MenuItem::new(t(label))
        .icon(icon(sign))
        .on_select(move |_, cx| {
            cx.update_library(|store, server| store.toggle_pin(server, &key));
        });
    let menu = Menu::new().item(pin);
    if entry.kind != EntryKind::Playlist {
        return menu;
    }

    let accent = cx.accent().base;
    let mut folders = Menu::new();
    for folder in &cx.library().folders {
        let current = folder_id == Some(folder.id.as_str());
        let (key, id) = (entry.key.clone(), folder.id.clone());
        let mut item = MenuItem::new(folder.name.clone())
            .disabled(current)
            .on_select(move |_, cx| {
                cx.update_library(|store, server| store.move_to_folder(server, &key, Some(&id)));
            });
        if current {
            item = item.color(accent);
        }
        folders = folders.item(item);
    }
    if !cx.library().folders.is_empty() {
        folders = folders.separator();
    }
    let (key, sidebar) = (entry.key.clone(), sidebar.clone());
    folders = folders.item(
        MenuItem::new(t("libraryExtras.newFolderEllipsis"))
            .icon(icon(Icon::FolderPlus))
            .on_select(move |window, cx| {
                sidebar.update(cx, |this, cx| {
                    this.new_folder(Some(key.clone()), window, cx);
                });
            }),
    );

    let mut menu = menu.separator().item(
        MenuItem::new(t("libraryExtras.moveToFolder"))
            .icon(icon(Icon::FolderInput))
            .arrow()
            .submenu(folders),
    );
    if folder_id.is_some() {
        let key = entry.key.clone();
        menu = menu.item(
            MenuItem::new(t("libraryExtras.removeFromFolder"))
                .icon(icon(Icon::FolderMinus))
                .on_select(move |_, cx| {
                    cx.update_library(|store, server| store.move_to_folder(server, &key, None));
                }),
        );
    }
    menu
}

/// What hangs on the pointer while a playlist is dragged to a folder.
struct EntryLabel {
    title: String,
    offset: Point<Pixels>,
}

impl Render for EntryLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x - px(12.))
            .top(self.offset.y - px(12.))
            .child(
                div()
                    .max_w(u(280.))
                    .px(u(12.))
                    .py(u(6.))
                    .rounded(u(6.))
                    .bg(theme::hex(0x2a_2a_2a))
                    .text_color(theme::white(1.))
                    .font_family(theme::FONT)
                    .type_px(13., 19.5)
                    .semibold()
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

/// The button over the cover: a click plays instead of opening the page.
fn play_overlay(
    entry: &LibraryEntry,
    playing: bool,
    hover: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<gpui::Div> {
    let id = SharedString::from(format!("library-play:{}", entry.key));
    let state = Interaction::new(id.clone(), window, cx);
    let round = entry.kind == EntryKind::Artist;
    let sign = if playing { Icon::Pause } else { Icon::Play };
    let label = t(if playing {
        "player.pause"
    } else {
        "player.play"
    });
    let entry = entry.clone();
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label)
        .absolute()
        // The row's border lies between.
        .left(u(8. - EDGE))
        .top(u(8. - EDGE))
        .size(u(COVER))
        .center()
        .map(|this| match round {
            true => this.rounded_full(),
            false => this.rounded(u(4.)),
        })
        .bg(theme::black(0.5))
        .text_color(theme::white(1.))
        .cursor_pointer()
        .opacity(if state.focused { 1. } else { hover })
        .children(state.ring(if round { 999. } else { 4. }, cx))
        .child(
            div()
                // The triangle looks centered a little to the right.
                .when(!playing, |this| this.relative().left(u(1.2)))
                .child(icon(sign).size(20.).filled(true).stroke(0.)),
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            play(&entry, cx);
        })
}

/// A row, or a tile of the collapsed sidebar: link, pin menu and drop target.
pub(super) fn row(
    entry: &LibraryEntry,
    depth: u8,
    pinned: bool,
    folder_id: Option<&str>,
    list: &List,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let collapsed = list.collapsed;
    let id = SharedString::from(format!("library:{}", entry.key));
    let state = Interaction::new(id.clone(), window, cx);
    let target = route(entry);
    let active = *cx.route() == target;
    let playing = cx
        .player()
        .is_context_playing(context_kind(entry.kind), entry.id.as_deref());
    let accent = cx.accent().base;
    let background = if active {
        mix(theme::highlight(), theme::press(), state.hover)
    } else {
        theme::highlight().opacity(state.hover)
    };
    let fallback = match entry.kind {
        EntryKind::Liked => Fallback::Liked,
        EntryKind::Playlist => Fallback::Playlist,
        EntryKind::Album => Fallback::Album,
        EntryKind::Artist => Fallback::Artist,
    };
    let cover = Cover::new(entry.cover.as_deref(), COVER)
        .fallback(fallback)
        .round(entry.kind == EntryKind::Artist)
        .flat();
    let has_menu = entry.kind != EntryKind::Liked;
    let probe = Probe::new(id.clone(), window, cx);

    let mut row = state
        .track(div().id(id))
        .role(Role::Link)
        .aria_label(entry.title.clone())
        .relative()
        .flex()
        .items_center()
        .size_full()
        .rounded(u(6.))
        .border(u(EDGE))
        .border_color(theme::black(0.))
        .bg(background)
        .cursor_pointer()
        .child(probe.element())
        .children(state.ring(6., cx));

    row = if collapsed {
        // Placed by hand: beside a scrollbar the cover is wider than the row and stays centered.
        row.tip(entry.title.clone()).child(
            div()
                .absolute()
                .left(u((list.row_width - COVER) / 2. - EDGE))
                .top(u(4. - EDGE))
                .child(cover),
        )
    } else {
        let subtitle = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(u(6.))
            .type_sm()
            .text_color(theme::subdued())
            .children(download_state(entry, cx))
            .child(div().min_w_0().truncate().child(entry.subtitle.clone()));
        row.gap(u(12.))
            .px(u(8. - EDGE))
            .child(cover)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .when(playing, |this| this.text_color(accent))
                            .child(entry.title.clone()),
                    )
                    .child(subtitle),
            )
            .children(pinned.then(|| {
                div().flex_none().child(
                    icon(Icon::Pin)
                        .size(14.)
                        .turn(0.125)
                        .filled(true)
                        .color(theme::subdued()),
                )
            }))
            .children(playing.then(|| {
                div()
                    .flex_none()
                    .child(icon(Icon::Volume2).size(16.).color(accent))
            }))
            .child(play_overlay(entry, playing, state.hover, window, cx))
    };

    let folder_id = folder_id.map(str::to_owned);
    if has_menu {
        let (of, folder, sidebar) = (entry.clone(), folder_id.clone(), list.sidebar.clone());
        row = row.on_mouse_down(
            MouseButton::Right,
            move |event: &MouseDownEvent, window, cx| {
                let menu = menu(&of, pinned, folder.as_deref(), &sidebar, cx);
                open_menu(menu, Anchor::Point(event.position), window, cx);
            },
        );
        let (of, folder, sidebar) = (entry.clone(), folder_id, list.sidebar.clone());
        row = row.on_key_down(move |event: &KeyDownEvent, window, cx| {
            let key = event.keystroke.key.as_str();
            if key == "menu" || (key == "f10" && event.keystroke.modifiers.shift) {
                let menu = menu(&of, pinned, folder.as_deref(), &sidebar, cx);
                open_menu(menu, Anchor::below(probe.bounds()), window, cx);
                cx.stop_propagation();
            }
        });
    }

    if matches!(entry.kind, EntryKind::Liked | EntryKind::Playlist) && !entry.read_only {
        let (accepting, taking) = (entry.clone(), entry.clone());
        row = row
            .can_drop(move |value, _, _| {
                value
                    .downcast_ref::<TrackDrag>()
                    .is_some_and(|drag| accepts_tracks(&accepting, drag))
            })
            .drag_over::<TrackDrag>(|style, _, _, cx| {
                style.bg(theme::highlight()).border_color(cx.accent().base)
            })
            .on_drop(move |drag: &TrackDrag, _, cx| drop_tracks(&taking, drag, cx));
    }

    let row = row
        .when_some(entry_drag(entry), |row, drag| {
            let title = entry.title.clone();
            row.on_drag(drag, move |_, offset, _, cx| {
                let title = title.clone();
                cx.new(|_| EntryLabel { title, offset })
            })
        })
        .on_click(move |_, _, cx| cx.navigate(target.clone()));

    div()
        .size_full()
        .when(depth == 1 && !collapsed, |this| this.pl(u(20.)))
        .child(row)
        .into_any_element()
}
