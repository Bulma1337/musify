//! A folder with playlists: opens and closes, can be renamed and deleted, and takes playlists.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Entity, KeyDownEvent, MouseButton, MouseDownEvent, Role, SharedString,
    Stateful, Window, div,
};
use musify_core::i18n::{t, t_with};
use musify_core::library::dnd::can_file;
use musify_core::library::{EntryDrag, LibraryFolder};
use musify_ui::*;

use super::{LibrarySidebar, List};
use crate::state::AppState as _;

/// The border that lights up while a playlist is dragged over the row; part of its padding.
const EDGE: f32 = 2.;

/// The square that stands where entries have their cover.
fn tile(collapsed: bool) -> gpui::Div {
    let sign = if collapsed {
        Icon::Folder
    } else {
        Icon::FolderOpen
    };
    div()
        .flex_none()
        .size(u(48.))
        .center()
        .rounded(u(4.))
        .bg(theme::highlight())
        .text_color(theme::subdued())
        .child(icon(sign).size(22.).stroke(1.5))
}

/// Playlists dropped on the row are filed into the folder.
fn takes_playlists(row: Stateful<gpui::Div>, folder_id: &str) -> Stateful<gpui::Div> {
    let folder_id = folder_id.to_owned();
    row.can_drop(|value, _, _| {
        value
            .downcast_ref::<EntryDrag>()
            .is_some_and(|drag| can_file(&drag.key))
    })
    .drag_over::<EntryDrag>(|style, _, _, cx| {
        style.bg(theme::highlight()).border_color(cx.accent().base)
    })
    .on_drop(move |drag: &EntryDrag, _, cx| {
        cx.update_library(|store, server| {
            store.move_to_folder(server, &drag.key, Some(&folder_id));
        });
    })
}

fn menu(folder: &LibraryFolder, sidebar: &Entity<LibrarySidebar>) -> Menu {
    let (id, name, sidebar) = (folder.id.clone(), folder.name.clone(), sidebar.clone());
    let deleted = folder.id.clone();
    Menu::new()
        .item(
            MenuItem::new(t("libraryExtras.renameFolder"))
                .icon(icon(Icon::Pencil))
                .on_select(move |window, cx| {
                    sidebar.update(cx, |this, cx| this.rename(&id, &name, window, cx));
                }),
        )
        .item(
            MenuItem::new(t("libraryExtras.deleteFolder"))
                .icon(icon(Icon::Trash2))
                .on_select(move |_, cx| {
                    cx.update_library(|store, server| store.delete_folder(server, &deleted));
                }),
        )
}

/// The row while its name is typed.
fn renaming(folder: &LibraryFolder, input: &Entity<InputState>, list: &List) -> AnyElement {
    let sidebar = list.sidebar.clone();
    let row = div()
        .id(SharedString::from(format!("library-rename:{}", folder.id)))
        .flex()
        .items_center()
        .size_full()
        .gap(u(12.))
        .px(u(8. - EDGE))
        .rounded(u(6.))
        .border(u(EDGE))
        .border_color(theme::black(0.))
        .child(tile(folder.collapsed))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h(u(32.))
                .items_center()
                .rounded(u(6.))
                .bg(theme::highlight())
                .px(u(8.))
                .child(TextInput::new(input)),
        )
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                sidebar.update(cx, |this, cx| this.finish_rename(false, cx));
                window.blur(cx);
                cx.stop_propagation();
            }
        });
    takes_playlists(row, &folder.id).into_any_element()
}

pub(super) fn row(
    folder: &LibraryFolder,
    count: usize,
    input: Option<&Entity<InputState>>,
    list: &List,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let collapsed = list.collapsed;
    if let Some(input) = input.filter(|_| !collapsed) {
        return renaming(folder, input, list);
    }
    let id = SharedString::from(format!("library-folder:{}", folder.id));
    let state = Interaction::new(id.clone(), window, cx);
    let probe = Probe::new(id.clone(), window, cx);
    let toggled = folder.id.clone();

    let mut row = state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(folder.name.clone())
        .relative()
        .flex()
        .items_center()
        .size_full()
        .rounded(u(6.))
        .border(u(EDGE))
        .border_color(theme::black(0.))
        .bg(theme::highlight().opacity(state.hover))
        .cursor_pointer()
        .child(probe.element())
        .children(state.ring(6., cx));

    row = if collapsed {
        row.tip(folder.name.clone()).child(
            div()
                .absolute()
                .left(u((list.row_width - 48.) / 2. - EDGE))
                .top(u(4. - EDGE))
                .child(tile(folder.collapsed)),
        )
    } else {
        let chevron = if folder.collapsed {
            Icon::ChevronRight
        } else {
            Icon::ChevronDown
        };
        row.gap(u(12.))
            .px(u(8. - EDGE))
            .child(tile(folder.collapsed))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(folder.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .type_sm()
                            .text_color(theme::subdued())
                            .child(t_with(
                                "libraryExtras.folderItems",
                                &[("count", count.into())],
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .child(icon(chevron).size(16.).color(theme::subdued())),
            )
    };

    let (of, sidebar) = (folder.clone(), list.sidebar.clone());
    row = row.on_mouse_down(
        MouseButton::Right,
        move |event: &MouseDownEvent, window, cx| {
            let menu = menu(&of, &sidebar);
            open_menu(menu, Anchor::Point(event.position), window, cx);
        },
    );
    let (of, sidebar) = (folder.clone(), list.sidebar.clone());
    let row = row
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let key = event.keystroke.key.as_str();
            if key == "menu" || (key == "f10" && event.keystroke.modifiers.shift) {
                let menu = menu(&of, &sidebar);
                open_menu(menu, Anchor::below(probe.bounds()), window, cx);
                cx.stop_propagation();
            }
        })
        .on_click(move |_, _, cx| {
            cx.update_library(|store, server| store.toggle_folder(server, &toggled));
        });
    takes_playlists(row, &folder.id).into_any_element()
}
