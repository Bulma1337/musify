//! The library on the left: playlists, saved albums and artists with filters, search, sorting, pins
//! and folders. Collapsed it is a rail of covers.

mod entries;
mod folder;
mod item;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Div, DragMoveEvent, Entity, KeyDownEvent, Pixels, Point, Role,
    SharedString, Stateful, Subscription, Window, div, px,
};
use musify_core::i18n::{self, t, t_with};
use musify_core::layout::{LIBRARY_COLLAPSED_WIDTH, Layout};
use musify_core::library::store::FOLDER_NAME_MAX;
use musify_core::library::{
    EntryDrag, LibraryEntry, LibraryPrefs, LibraryRow, RowMode, build_rows,
};
use musify_core::model::{Playlist, Starred};
use musify_ui::scroll::SCROLLBAR;
use musify_ui::*;

use crate::media::TrackDrag;
use crate::state::actions::new_empty_playlist;
use crate::state::{self, AppState as _, Route, data};
use entries::{Filter, Sort};

/// Narrower windows show the library as icons only, like in `shell`.
const NARROW: f32 = 1024.;
/// Heights of the rows, with and without their texts.
const ROW: f32 = 64.;
const RAIL_ROW: f32 = 56.;
/// Something dragged this close to the edge of the list scrolls it.
const PULL_EDGE: f32 = 56.;

/// The entries made of what was loaded, kept until something else is loaded.
struct Loaded {
    playlists: Option<Arc<Vec<Playlist>>>,
    starred: Option<Arc<Starred>>,
    language: &'static str,
    entries: Rc<[LibraryEntry]>,
}

/// The rows, kept until something they are made of changes: there can be thousands.
struct Shown {
    entries: Rc<[LibraryEntry]>,
    filter: Option<Filter>,
    query: String,
    sort: Sort,
    mode: RowMode,
    prefs: LibraryPrefs,
    rows: Rc<[LibraryRow]>,
}

/// The folder whose name is being typed.
struct Editing {
    folder: String,
    input: Entity<InputState>,
    _events: Subscription,
}

/// What the rows of one frame share.
struct List {
    sidebar: Entity<LibrarySidebar>,
    collapsed: bool,
    /// Width of a row in design pixels.
    row_width: f32,
}

pub struct LibrarySidebar {
    scroll: Scroll,
    search: Entity<InputState>,
    search_open: bool,
    query: String,
    filter: Option<Filter>,
    downloaded_only: bool,
    sort: Sort,
    editing: Option<Editing>,
    /// A folder to scroll to with the next drawing.
    reveal: Option<String>,
    /// How fast the list scrolls while something is dragged near its edge, -1…1.
    pull: f32,
    loaded: Option<Loaded>,
    shown: Option<Shown>,
    _search_events: Subscription,
}

fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// How strongly the list scrolls for a pointer at `y` of an area from `top` to `bottom`.
fn pull(y: f32, top: f32, bottom: f32, edge: f32) -> f32 {
    if y < top + edge {
        -((top + edge - y) / edge).min(1.)
    } else if y > bottom - edge {
        ((y - bottom + edge) / edge).min(1.)
    } else {
        0.
    }
}

/// One of the filter pills.
fn chip(
    id: &'static str,
    label: String,
    on: bool,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let state = Interaction::new(id, window, cx);
    let (background, color) = if on {
        (theme::text(), theme::black(1.))
    } else {
        let background = mix(theme::highlight(), theme::press(), state.hover);
        (background, theme::text())
    };
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(u(32.))
        .px(u(12.))
        .rounded_full()
        .type_sm()
        .cursor_pointer()
        .bg(background)
        .text_color(color)
        .children(state.ring(999., cx))
        .child(label)
}

impl LibrarySidebar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let search = text_input("", "", window, cx);
        let events = cx.subscribe_in(&search, window, |this, search, event, _, cx| {
            match event {
                InputEvent::Change => this.query = search.read(cx).value().to_string(),
                // An empty field goes away when it is left.
                InputEvent::Blur if this.query.is_empty() => this.search_open = false,
                _ => return,
            }
            cx.notify();
        });
        Self {
            scroll: Scroll::new(),
            search,
            search_open: false,
            query: String::new(),
            filter: None,
            downloaded_only: false,
            sort: Sort::default(),
            editing: None,
            reveal: None,
            pull: 0.,
            loaded: None,
            shown: None,
            _search_events: events,
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.search_open = false;
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        cx.notify();
    }

    /// Creates a folder, files the playlist into it and starts typing its name.
    fn new_folder(&mut self, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let name = t("libraryExtras.newFolderName");
        let id = cx.update_library(|store, server| {
            let id = store.create_folder(server, &name);
            if let Some(key) = &key {
                store.move_to_folder(server, key, Some(&id));
            }
            id
        });
        // Filters, searches and the collapsed rail would hide the new folder.
        self.filter = None;
        self.downloaded_only = false;
        self.clear_search(window, cx);
        if cx.layout().library_collapsed {
            cx.update_layout(Layout::toggle_library);
        }
        // A narrow window stays a rail, which has no room for a name.
        if window.viewport_size().width / upx(1., window) >= NARROW {
            self.rename(&id, &name, window, cx);
        }
    }

    fn rename(&mut self, folder: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let name = name.to_owned();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .validate(|text, _| text.chars().count() <= FOLDER_NAME_MAX)
        });
        let events = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_rename(true, cx),
            _ => {}
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editing = Some(Editing {
            folder: folder.to_owned(),
            input,
            _events: events,
        });
        self.reveal = Some(folder.to_owned());
        cx.notify();
    }

    /// Runs once per renaming: what comes after it (the field losing focus) finds nothing to do.
    fn finish_rename(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        if save {
            let name = editing.input.read(cx).value().to_string();
            cx.update_library(|store, server| {
                store.rename_folder(server, &editing.folder, &name);
            });
        }
        cx.notify();
    }

    /// Everything the server has for the library.
    fn entries(&mut self, cx: &mut Context<Self>) -> Rc<[LibraryEntry]> {
        let playlists = data::playlists(cx).data;
        let starred = data::starred(cx).data;
        let language = i18n::language();
        if let Some(loaded) = &self.loaded
            && loaded.language == language
            && same(&loaded.playlists, &playlists)
            && same(&loaded.starred, &starred)
        {
            return loaded.entries.clone();
        }
        let list = playlists.as_deref().map_or(&[][..], Vec::as_slice);
        let entries: Rc<[LibraryEntry]> = entries::from_server(list, starred.as_deref()).into();
        self.loaded = Some(Loaded {
            playlists,
            starred,
            language,
            entries: entries.clone(),
        });
        entries
    }

    fn rows(
        &mut self,
        all: Rc<[LibraryEntry]>,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> Rc<[LibraryRow]> {
        let entries: Rc<[LibraryEntry]> = if self.downloaded_only {
            let entries = cx
                .services()
                .downloads
                .read_collections(cx.server_id(), |list| entries::downloaded(list, &all));
            match &self.shown {
                // The same as last time: nothing below has to be made again.
                Some(shown) if *shown.entries == *entries => shown.entries.clone(),
                _ => entries.into(),
            }
        } else {
            all
        };
        let flat = self.filter.is_some() || self.downloaded_only || !self.query.trim().is_empty();
        let mode = if flat {
            RowMode::Flat
        } else if collapsed {
            RowMode::Rail
        } else {
            RowMode::Tree
        };
        let prefs = cx.library();
        if let Some(shown) = &self.shown
            && Rc::ptr_eq(&shown.entries, &entries)
            && shown.filter == self.filter
            && shown.query == self.query
            && shown.sort == self.sort
            && shown.mode == mode
            && shown.prefs == *prefs
        {
            return shown.rows.clone();
        }
        let arranged = entries::arrange(&entries, self.filter, &self.query, self.sort);
        let rows: Rc<[LibraryRow]> = build_rows(&arranged, prefs, mode).into();
        self.shown = Some(Shown {
            entries,
            filter: self.filter,
            query: self.query.clone(),
            sort: self.sort,
            mode,
            prefs: prefs.clone(),
            rows: rows.clone(),
        });
        rows
    }

    /// The library button, statistics and "+". `total` numbers the next playlist.
    fn header(
        &self,
        collapsed: bool,
        total: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let toggle = Interaction::new("library-toggle", window, cx);
        let label = t(if collapsed {
            "library.expand"
        } else {
            "library.collapse"
        });
        let toggle = toggle
            .track(div().id("library-toggle"))
            .role(Role::Button)
            .aria_label(label.clone())
            .tip(label)
            .relative()
            .flex()
            .min_w_0()
            .items_center()
            .gap(u(12.))
            .cursor_pointer()
            .bold()
            .text_color(mix(theme::subdued(), theme::text(), toggle.hover))
            .children(toggle.ring(6., cx))
            .child(icon(Icon::Library).size(24.))
            .when(!collapsed, |this| {
                let title = div().min_w_0().truncate().text_color(theme::text());
                this.child(title.child(t("library.title")))
            })
            .on_click(|_, _, cx| cx.update_layout(Layout::toggle_library));

        let stats = IconButton::new("library-stats", Icon::ChartColumn, t("stats.title"))
            .on_click(|_, _, cx| cx.navigate(Route::Stats));
        let place = Probe::new("library-create", window, cx);
        let sidebar = cx.entity();
        let below = place.clone();
        let create = IconButton::new("library-create", Icon::Plus, t("libraryExtras.create"))
            .bg(theme::highlight())
            .on_click(move |_, window, cx| {
                let sidebar = sidebar.clone();
                let menu = Menu::new()
                    .item(
                        MenuItem::new(t("library.create"))
                            .icon(icon(Icon::ListMusic))
                            .on_select(move |_, cx| {
                                let name =
                                    t_with("library.newPlaylistName", &[("n", total.into())]);
                                new_empty_playlist(name, cx);
                            }),
                    )
                    .item(
                        MenuItem::new(t("libraryExtras.createFolder"))
                            .icon(icon(Icon::FolderPlus))
                            .on_select(move |window, cx| {
                                sidebar.update(cx, |this, cx| this.new_folder(None, window, cx));
                            }),
                    );
                open_menu(menu, Anchor::below(below.bounds()).touching(), window, cx);
            });

        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .pt(u(12.))
            .pb(u(8.))
            .map(|this| match collapsed {
                true => this.flex_col().px(u(8.)),
                false => this.px(u(16.)),
            })
            .child(toggle)
            .when(!collapsed, |this| this.child(div().flex_1()))
            .child(stats)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(place.element())
                    .child(create),
            )
    }

    fn chips(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let clear = (self.filter.is_some() || self.downloaded_only).then(|| {
            IconButton::new("library-clear", Icon::X, t("library.clearFilter"))
                .icon_size(16.)
                .bg(theme::highlight())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.filter = None;
                    this.downloaded_only = false;
                    cx.notify();
                }))
        });
        let kinds = [
            (Filter::Playlists, "library-playlists", "library.playlists"),
            (Filter::Albums, "library-albums", "library.albums"),
            (Filter::Artists, "library-artists", "library.artists"),
        ];
        let mut row = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .px(u(16.))
            .py(u(8.))
            .children(clear);
        for (value, id, key) in kinds {
            let on = self.filter == Some(value);
            let click = cx.listener(move |this, _, _, cx| {
                this.filter = (this.filter != Some(value)).then_some(value);
                cx.notify();
            });
            row = row.child(chip(id, t(key), on, window, cx).on_click(click));
        }
        let on = self.downloaded_only;
        let click = cx.listener(|this, _, _, cx| {
            this.downloaded_only = !this.downloaded_only;
            cx.notify();
        });
        let label = t("downloads.filterChip");
        row.child(chip("library-downloaded", label, on, window, cx).on_click(click))
    }

    /// The search field and the sort order.
    fn toolbar(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let search =
            if self.search_open {
                let field = self.search.clone();
                div()
                    .id("library-search")
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h(u(32.))
                    .items_center()
                    .gap(u(8.))
                    .rounded(u(6.))
                    .bg(theme::highlight())
                    .px(u(8.))
                    .cursor_text()
                    .on_click(move |_, window, cx| {
                        field.update(cx, |field, cx| field.focus(window, cx));
                    })
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            this.clear_search(window, cx);
                            window.blur(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(icon(Icon::Search).size(16.).color(theme::subdued()))
                    .child(
                        div().flex_1().min_w_0().type_sm().child(
                            TextInput::new(&self.search).hint(t("library.searchPlaceholder")),
                        ),
                    )
                    .into_any_element()
            } else {
                IconButton::new("library-find", Icon::Search, t("library.search"))
                    .icon_size(16.)
                    .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                    .into_any_element()
            };

        let state = Interaction::new("library-sort", window, cx);
        let place = Probe::new("library-sort", window, cx);
        let below = place.clone();
        let (sidebar, chosen) = (cx.entity(), self.sort);
        let sort = state
            .track(div().id("library-sort"))
            .role(Role::Button)
            .aria_label(SharedString::from(t("library.sortBy")))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .type_sm()
            .cursor_pointer()
            .text_color(mix(theme::subdued(), theme::text(), state.hover))
            .child(place.element())
            .children(state.ring(6., cx))
            .child(chosen.label())
            .child(icon(Icon::ArrowDownUp).size(16.))
            .on_click(move |_, window, cx| {
                let mut menu = Menu::new().custom(|_, _| {
                    div()
                        .px(u(12.))
                        .py(u(8.))
                        .type_xs()
                        .bold()
                        .text_color(theme::subdued())
                        .child(t("library.sortBy"))
                        .into_any_element()
                });
                for sort in Sort::ALL {
                    let sidebar = sidebar.clone();
                    let mut item = MenuItem::new(sort.label())
                        .checked(sort == chosen, cx)
                        .on_select(move |_, cx| {
                            sidebar.update(cx, |this, cx| {
                                this.sort = sort;
                                cx.notify();
                            });
                        });
                    if sort == chosen {
                        item = item.color(cx.accent().base);
                    }
                    menu = menu.item(item);
                }
                open_menu(
                    menu,
                    Anchor::below_end(below.bounds()).touching(),
                    window,
                    cx,
                );
            });

        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(u(8.))
            .px(u(16.))
            .pt(u(4.))
            .pb(u(8.))
            .child(search)
            .child(sort)
    }

    /// Scrolls while something is dragged close to the upper or lower edge of the list.
    fn drag_near(
        &mut self,
        at: Point<Pixels>,
        bounds: Bounds<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let y = |value: Pixels| value / upx(1., window);
        let strength = if bounds.contains(&at) {
            pull(y(at.y), y(bounds.top()), y(bounds.bottom()), PULL_EDGE)
        } else {
            0.
        };
        if self.pull != strength {
            self.pull = strength;
            cx.notify();
        }
    }

    fn list(
        &mut self,
        rows: Rc<[LibraryRow]>,
        collapsed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let height = if collapsed { RAIL_ROW } else { ROW };
        if let Some(folder) = self.reveal.take() {
            let found = rows.iter().position(
                |row| matches!(row, LibraryRow::Folder { folder: f, .. } if f.id == folder),
            );
            if let Some(index) = found {
                let row = upx(height, window) / px(1.);
                let from = index as f32 * row;
                self.scroll.reveal(from, from + row);
            }
        }
        if !cx.has_active_drag() {
            self.pull = 0.;
        }
        if self.pull != 0. {
            let top = self.scroll.top() + self.pull * (upx(14., window) / px(1.));
            self.scroll.set_top(top.clamp(0., self.scroll.max()));
            redraw_in("library-pull", Duration::from_millis(16), window, cx);
        }

        let width = if collapsed {
            LIBRARY_COLLAPSED_WIDTH as f32
        } else {
            cx.layout().library_width as f32
        };
        let bar = if self.scroll.overflows() {
            SCROLLBAR
        } else {
            0.
        };
        let list = List {
            sidebar: cx.entity(),
            collapsed,
            row_width: width - 16. - bar,
        };
        let editing = self
            .editing
            .as_ref()
            .map(|editing| (editing.folder.clone(), editing.input.clone()));
        let count = rows.len();
        let content = virtual_rows(
            "library-rows",
            move |_, window| (count, upx(height, window)),
            move |index, _, window, cx| match &rows[index] {
                LibraryRow::Entry {
                    entry,
                    depth,
                    pinned,
                    folder_id,
                } => {
                    let folder = folder_id.as_deref();
                    item::row(entry, *depth, *pinned, folder, &list, window, cx)
                }
                LibraryRow::Folder { folder, count } => {
                    let input = editing
                        .as_ref()
                        .filter(|(id, _)| *id == folder.id)
                        .map(|(_, input)| input);
                    folder::row(folder, *count, input, &list, window, cx)
                }
            },
        );

        div()
            .id("library-list")
            .flex_1()
            .min_h_0()
            .aria_label(SharedString::from(t("library.title")))
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<TrackDrag>, window, cx| {
                    this.drag_near(event.event.position, event.bounds, window, cx);
                }),
            )
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<EntryDrag>, window, cx| {
                    this.drag_near(event.event.position, event.bounds, window, cx);
                }),
            )
            .child(
                scroll_area("library-scroll", &self.scroll)
                    .px(u(8.))
                    .pb(u(8.))
                    .child(content),
            )
    }
}

impl Render for LibrarySidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let narrow = window.viewport_size().width / upx(1., window) < NARROW;
        let collapsed = cx.layout().library_collapsed || narrow;
        // The folder being renamed can go away with a change of the server.
        if let Some(editing) = &self.editing
            && !cx.library().folders.iter().any(|f| f.id == editing.folder)
        {
            self.editing = None;
        }
        let all = self.entries(cx);
        let total = all.len();
        let rows = self.rows(all, collapsed, cx);
        let header = self.header(collapsed, total, window, cx);
        let filters = (!collapsed).then(|| self.chips(window, cx));
        let toolbar = (!collapsed).then(|| self.toolbar(window, cx));
        let list = self.list(rows, collapsed, window, cx);

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_h_0()
            .rounded(u(8.))
            .bg(theme::surface())
            .child(header)
            .children(filters)
            .children(toolbar)
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_to_the_edge_scrolls() {
        assert_eq!(pull(300., 100., 700., 56.), 0.);
        assert!((pull(128., 100., 700., 56.) + 0.5).abs() < 0.001);
        assert_eq!(pull(50., 100., 700., 56.), -1.);
        assert_eq!(pull(700., 100., 700., 56.), 1.);
    }
}
