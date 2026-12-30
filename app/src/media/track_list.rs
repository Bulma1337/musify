//! The table of tracks on albums, playlists, favorites and in search results. Only visible rows
//! exist, so lists with thousands of tracks stay fast.
//!
//! Click selects, Ctrl adds or removes a row, Shift selects a range, double click plays. The rows can
//! be dragged to playlists and the queue, and inside the list where that is allowed.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, DragMoveEvent, ElementId, Entity, FocusHandle, KeyDownEvent,
    Modifiers, MouseButton, MouseDownEvent, Pixels, Point, SharedString, Window, div, px, relative,
};
use musify_core::i18n::format::format_duration;
use musify_core::i18n::{t, t_with};
use musify_core::model::{StarrableKind, Track};
use musify_core::reorder::DraggedTracks;
use musify_ui::motion::bezier;
use musify_ui::*;

use super::{Cover, Fallback, HeartIcon, download_mark, explicit_badge, track_artists, track_menu};
use crate::state::actions::{is_starred, set_starred};
use crate::state::{AppState as _, Route};

const ROW: f32 = 56.;
const DISC_ROW: f32 = 48.;
/// The bar at the top of the page (`PageHeader`), the column titles, and the space below them.
const TOP: f32 = 64.;
const HEAD: f32 = 36.;
const HEAD_GAP: f32 = 8.;
/// A dragged row this close to the edge of the page scrolls it.
const EDGE: f32 = 56.;

/// Tracks being dragged; what views that take them (`on_drop`) get.
pub type TrackDrag = Rc<DraggedTracks>;

/// Anything that holds a list of tracks, for example a loaded album.
type SharedTracks = Arc<dyn AsRef<[Arc<Track>]>>;
type AddedAt = Rc<dyn Fn(&Track, usize) -> String>;
type Extra = Rc<dyn Fn(Menu, &[usize]) -> Menu>;
type OnPlay = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnReorder = Rc<dyn Fn(&[usize], usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct TrackList {
    id: ElementId,
    tracks: SharedTracks,
    scroll: Scroll,
    width: f32,
    cover: bool,
    album: bool,
    added: Option<AddedAt>,
    discs: Option<Vec<(u32, String)>>,
    track_numbers: bool,
    extra: Option<Extra>,
    origin: SharedString,
    on_reorder: Option<OnReorder>,
    on_play: OnPlay,
}

impl TrackList {
    /// `scroll` is that of the page, `width` the list's own in design pixels. `on_play` gets the
    /// position of the track to start with.
    pub fn new<T: AsRef<[Arc<Track>]> + 'static>(
        id: impl Into<ElementId>,
        tracks: Arc<T>,
        scroll: &Scroll,
        width: f32,
        on_play: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            tracks,
            scroll: scroll.clone(),
            width,
            cover: true,
            album: true,
            added: None,
            discs: None,
            track_numbers: false,
            extra: None,
            origin: "list".into(),
            on_reorder: None,
            on_play: Rc::new(on_play),
        }
    }

    pub fn no_cover(mut self) -> Self {
        self.cover = false;
        self
    }

    pub fn no_album(mut self) -> Self {
        self.album = false;
        self
    }

    /// Adds the column "Added", which wide lists show.
    pub fn added_at(mut self, added: impl Fn(&Track, usize) -> String + 'static) -> Self {
        self.added = Some(Rc::new(added));
        self
    }

    /// Separates the discs of an album; with their titles, if they have any.
    pub fn discs(mut self, titles: Vec<(u32, String)>) -> Self {
        self.discs = Some(titles);
        self
    }

    /// Shows the numbers of the tracks instead of their positions.
    pub fn track_numbers(mut self) -> Self {
        self.track_numbers = true;
        self
    }

    /// Adds entries to the right-click menu; gets the positions of the selected tracks.
    pub fn menu_extra(mut self, extra: impl Fn(Menu, &[usize]) -> Menu + 'static) -> Self {
        self.extra = Some(Rc::new(extra));
        self
    }

    /// Where dragged rows come from ("playlist:<id>").
    pub fn origin(mut self, origin: impl Into<SharedString>) -> Self {
        self.origin = origin.into();
        self
    }

    /// Lets rows be dragged to another place in the list: the positions to move, and the position
    /// they are moved in front of.
    pub fn on_reorder(
        mut self,
        on_reorder: impl Fn(&[usize], usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_reorder = Some(Rc::new(on_reorder));
        self
    }
}

/// The selected rows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Selection {
    rows: BTreeSet<usize>,
    /// Where a range (Shift) and the arrow keys begin.
    anchor: Option<usize>,
    /// Pressed without a key on a selected row: the others stay selected if a drag follows.
    pressed: Option<usize>,
}

impl Selection {
    fn only(&mut self, row: usize) {
        self.rows = BTreeSet::from([row]);
        self.anchor = Some(row);
    }

    fn press(&mut self, row: usize, modifiers: Modifiers) {
        self.pressed = None;
        match self.anchor {
            Some(anchor) if modifiers.shift => {
                self.rows = (anchor.min(row)..=anchor.max(row)).collect();
            }
            _ if modifiers.control => {
                if !self.rows.remove(&row) {
                    self.rows.insert(row);
                }
                self.anchor = Some(row);
            }
            _ if self.rows.contains(&row) => self.pressed = Some(row),
            _ => self.only(row),
        }
    }

    /// The button was released where it was pressed.
    fn release(&mut self, row: usize) {
        if self.pressed.take() == Some(row) {
            self.only(row);
        }
    }

    /// Menus and drags of a row that is not selected apply to it alone.
    fn include(&mut self, row: usize) -> Vec<usize> {
        if !self.rows.contains(&row) {
            self.only(row);
        }
        self.rows.iter().copied().collect()
    }

    /// The row the arrow keys go to.
    fn step(&mut self, step: isize, count: usize) -> usize {
        let from = self.anchor.map_or(-1, |anchor| anchor as isize);
        let to = (from + step).clamp(0, count as isize - 1) as usize;
        self.only(to);
        to
    }
}

struct ListState {
    tracks: Option<SharedTracks>,
    selection: Selection,
    /// Position in front of which dragged rows would land.
    drop_at: Option<usize>,
    /// How fast the page scrolls while dragging, -1…1.
    pull: f32,
    focus: FocusHandle,
}

impl ListState {
    /// Another list (or a changed one) starts without a selection.
    fn show(&mut self, tracks: &SharedTracks) {
        if let Some(shown) = &self.tracks {
            if Arc::ptr_eq(shown, tracks) {
                return;
            }
            let (old, new) = ((**shown).as_ref(), (**tracks).as_ref());
            let same = old.len() == new.len() && old.iter().zip(new).all(|(a, b)| a.id == b.id);
            if !same {
                self.selection = Selection::default();
            }
        }
        self.tracks = Some(tracks.clone());
    }
}

/// Whether moving the rows changes anything.
fn moves(rows: &[usize], to: usize) -> bool {
    match rows {
        [] => false,
        [row] => to != *row && to != row + 1,
        _ => true,
    }
}

/// The position in front of which something dropped at this height lands.
fn drop_position(y: f32, count: usize) -> usize {
    ((y / ROW).round().max(0.) as usize).min(count)
}

/// How strongly the page scrolls for a pointer at `y` of an area from `top` to `bottom`.
pub fn pull(y: f32, top: f32, bottom: f32, edge: f32) -> f32 {
    if y < top + edge {
        -((top + edge - y) / edge).min(1.)
    } else if y > bottom - edge {
        ((y - bottom + edge) / edge).min(1.)
    } else {
        0.
    }
}

/// What all rows of one frame share.
struct Rows {
    list: Entity<ListState>,
    tracks: SharedTracks,
    selection: BTreeSet<usize>,
    /// Drag of the selected rows.
    selected: Option<TrackDrag>,
    cover: bool,
    album: bool,
    added: Option<AddedAt>,
    track_numbers: bool,
    extra: Option<Extra>,
    origin: SharedString,
    on_play: OnPlay,
}

/// One row of the virtual list.
enum Row {
    Disc(String),
    Track(usize),
}

fn cell(grow: f32, min: f32) -> Div {
    div()
        .flex_basis(relative(0.))
        .flex_grow(grow)
        .min_w(u(min))
        .overflow_hidden()
}

impl Rows {
    fn track(&self, index: usize) -> &Arc<Track> {
        &(*self.tracks).as_ref()[index]
    }

    fn drag(&self, index: usize) -> TrackDrag {
        match &self.selected {
            Some(selected) if self.selection.contains(&index) => selected.clone(),
            _ => dragged(&self.origin, &self.tracks, &[index]),
        }
    }

    fn open_menu(&self, index: usize, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let rows = self.list.update(cx, |list, cx| {
            cx.notify();
            list.selection.include(index)
        });
        let all = (*self.tracks).as_ref();
        let tracks = rows.iter().filter_map(|&row| all.get(row).cloned());
        let menu = track_menu(
            tracks.collect(),
            |menu| match &self.extra {
                Some(extra) => extra(menu, &rows),
                None => menu,
            },
            cx,
        );
        open_menu(menu, Anchor::Point(at), window, cx);
    }

    fn row(self: &Rc<Self>, index: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let track = self.track(index).clone();
        let accent = cx.accent().base;
        let current = cx.player().is_current_track(&track.server_id, &track.id);
        let playing = current && cx.player().is_playing();
        let selected = self.selection.contains(&index);
        let group = SharedString::from(format!("row-{index}"));
        let number = match track.track_number {
            Some(number) if self.track_numbers => number as usize,
            _ => index + 1,
        };

        let play = self.on_play.clone();
        let mark = if playing {
            bars(window, cx).into_any_element()
        } else {
            div()
                .type_base()
                .when(current, |this| this.text_color(accent))
                .child(number.to_string())
                .into_any_element()
        };
        let number = div()
            .relative()
            .flex()
            .flex_none()
            .justify_end()
            .w(u(36.))
            .child(
                div()
                    .group_hover(group.clone(), |style| style.invisible())
                    .child(mark),
            )
            .child(
                div()
                    .id("play")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(theme::text())
                    .invisible()
                    .group_hover(group.clone(), |style| style.visible())
                    .child(icon(Icon::Play).size(14.).filled(true).stroke(0.))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        play(index, window, cx);
                    }),
            );

        let title = cell(4., 160.)
            .flex()
            .items_center()
            .gap(u(12.))
            .children(self.cover.then(|| {
                Cover::new(track.cover.as_deref(), 40.)
                    .fallback(Fallback::Track)
                    .flat()
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .id("title")
                            .truncate()
                            .type_base()
                            .text_color(if current { accent } else { theme::text() })
                            .tip(track.title.clone())
                            .child(track.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(6.))
                            .min_w_0()
                            .children((track.explicit == Some(true)).then(explicit_badge))
                            .child(
                                div()
                                    .truncate()
                                    .group_hover(group.clone(), |style| {
                                        style.text_color(theme::text())
                                    })
                                    .child(track_artists("artists", &track)),
                            ),
                    ),
            );

        let album = self.album.then(|| {
            let album = track.album.as_ref().map(|album| {
                let id = album.id.clone();
                Links::new("album").link(&album.name, move |_, cx| {
                    cx.navigate(Route::Album(id.clone()));
                })
            });
            cell(3., 120.).truncate().children(album)
        });
        let added = self
            .added
            .as_ref()
            .map(|added| cell(2., 120.).truncate().child(added(&track, index)));

        let starred = is_starred(StarrableKind::Track, &track.id, track.starred, cx);
        let heart_id = SharedString::from(format!("heart-{}", track.id));
        let id = track.id.clone();
        let heart = IconButton::new(
            "favorite",
            Icon::Heart,
            t(if starred {
                "menu.removeFromLiked"
            } else {
                "menu.addToLiked"
            }),
        )
        .size(16.)
        .active(starred)
        .disabled(cx.is_offline())
        .no_tooltip()
        .content(move |scale| HeartIcon::new(heart_id, starred, 16.).scale(scale))
        .on_click(move |_, _, cx| {
            set_starred(StarrableKind::Track, vec![id.clone()], !starred, cx);
        });
        let more = Probe::new(("more", index), window, cx);
        let (this, place) = (self.clone(), more.clone());
        let more = div().relative().child(more.element()).child(
            IconButton::new("menu", Icon::Ellipsis, t("menu.more"))
                .size(18.)
                .no_tooltip()
                .on_click(move |_, window, cx| {
                    this.open_menu(index, place.bounds().bottom_left(), window, cx);
                }),
        );
        let end = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(u(12.))
            .w(u(144.))
            .children(download_mark(&track.id, cx))
            .child(
                div()
                    .when(!starred, |this| {
                        this.invisible()
                            .group_hover(group.clone(), |style| style.visible())
                    })
                    .child(heart),
            )
            .child(
                div()
                    .w(u(40.))
                    .text_right()
                    .child(format_duration(track.duration_ms)),
            )
            .child(
                div()
                    .invisible()
                    .group_hover(group.clone(), |style| style.visible())
                    .child(more),
            );

        let (pressed, released) = (self.list.clone(), self.list.clone());
        let (this, play) = (self.clone(), self.on_play.clone());
        let hovered = if selected {
            theme::press()
        } else {
            theme::white(0.1)
        };
        div()
            .id(("row", index))
            .group(group)
            .flex()
            .items_center()
            .gap(u(16.))
            .size_full()
            .px(u(16.))
            .rounded(u(4.))
            .type_sm()
            .tabular()
            .text_color(theme::subdued())
            .when(selected, |this| this.bg(theme::press().opacity(0.8)))
            .hover(move |style| style.bg(hovered))
            .child(number)
            .child(title)
            .children(album)
            .children(added)
            .child(end)
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                pressed.update(cx, |list, cx| {
                    list.selection.press(index, event.modifiers);
                    cx.notify();
                });
            })
            .on_mouse_down(
                MouseButton::Right,
                move |event: &MouseDownEvent, window, cx| {
                    this.open_menu(index, event.position, window, cx);
                },
            )
            .on_click(move |event, window, cx| {
                released.update(cx, |list, cx| {
                    list.selection.release(index);
                    cx.notify();
                });
                if event.click_count() == 2 {
                    play(index, window, cx);
                }
            })
            .on_drag(self.drag(index), {
                let list = self.list.clone();
                move |drag, offset, _, cx| {
                    list.update(cx, |list, cx| {
                        list.selection.include(index);
                        list.selection.pressed = None;
                        cx.notify();
                    });
                    drag_label(drag, offset, cx)
                }
            })
            .into_any_element()
    }
}

/// The drag of these rows.
fn dragged(origin: &SharedString, tracks: &SharedTracks, rows: &[usize]) -> TrackDrag {
    let all = (**tracks).as_ref();
    let tracks = rows.iter().filter_map(|&row| all.get(row).cloned());
    let drag = DraggedTracks::new(origin.to_string(), tracks.collect(), rows.to_vec());
    Rc::new(drag)
}

/// What hangs on the pointer while tracks are dragged: the title, or their number.
pub struct DragLabel {
    text: String,
    offset: Point<Pixels>,
}

/// Makes the label for `on_drag`.
pub fn drag_label(drag: &TrackDrag, offset: Point<Pixels>, cx: &mut App) -> Entity<DragLabel> {
    let text = match &drag.tracks[..] {
        [track] => track.title.clone(),
        tracks => t_with("track.dragCount", &[("count", tracks.len().into())]),
    };
    cx.new(|_| DragLabel { text, offset })
}

impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x - px(12.))
            .top(self.offset.y - px(12.))
            .child(
                div()
                    .px(u(12.))
                    .py(u(6.))
                    .rounded(u(6.))
                    .bg(theme::hex(0x2a_2a_2a))
                    .text_color(theme::white(1.))
                    .font_family(theme::FONT)
                    .type_px(13., 19.5)
                    .semibold()
                    .whitespace_nowrap()
                    .child(self.text.clone()),
            )
    }
}

/// Height of a dancing bar (0…1) at a time in seconds.
fn bar_height(time: f32) -> f32 {
    let t = (time / 0.9).fract();
    let half = if t < 0.5 { t * 2. } else { 2. - t * 2. };
    // Both halves ease in and out.
    0.3 + 0.7 * bezier(0.42, 0., 0.58, 1., half)
}

/// The dancing bars of the track that plays.
fn bars(window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    let time = START.elapsed().as_secs_f32();
    let still = cx.reduce_motion();
    if !still && window.is_window_active() {
        redraw_in("bars", Duration::from_millis(33), window, cx);
    }
    let color = cx.accent().base;
    div()
        .flex()
        .items_end()
        .gap(u(2.))
        .h(u(14.))
        .children((0..4).map(|i| {
            let height = if still {
                0.3 + 0.2 * i as f32
            } else {
                bar_height(time + 0.23 * i as f32)
            };
            div().w(u(3.)).h(u(14. * height)).rounded(u(1.)).bg(color)
        }))
}

/// The rows of the list, with the headings of the discs.
fn arrange(tracks: &[Arc<Track>], discs: Option<&[(u32, String)]>) -> Option<Vec<Row>> {
    let titles = discs?;
    let disc = |track: &Track| track.disc_number.unwrap_or(1);
    let first = disc(tracks.first()?);
    if tracks.iter().all(|track| disc(track) == first) {
        return None;
    }
    let mut rows = Vec::with_capacity(tracks.len() + 4);
    let mut last = None;
    for (index, track) in tracks.iter().enumerate() {
        let disc = disc(track);
        if last != Some(disc) {
            last = Some(disc);
            let name = t_with("track.disc", &[("n", disc.into())]);
            let title = titles.iter().find(|(number, _)| *number == disc);
            rows.push(Row::Disc(match title {
                Some((_, title)) if !title.is_empty() => format!("{name} – {title}"),
                _ => name,
            }));
        }
        rows.push(Row::Track(index));
    }
    Some(rows)
}

fn disc_row(name: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(u(16.))
        .size_full()
        .px(u(16.))
        .pt(u(12.))
        .bold()
        .text_color(theme::subdued())
        .child(icon(Icon::Disc3).size(18.))
        .child(name.to_owned())
        .into_any_element()
}

impl RenderOnce for TrackList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let list = window.use_keyed_state((self.id.clone(), "list"), cx, |_, cx| ListState {
            tracks: None,
            selection: Selection::default(),
            drop_at: None,
            pull: 0.,
            focus: cx.focus_handle(),
        });
        let dragging = cx.has_active_drag();
        let (selection, drop_at, pull_now, focus) = list.update(cx, |list, _| {
            list.show(&self.tracks);
            if !dragging {
                list.drop_at = None;
                list.pull = 0.;
            }
            let selection = list.selection.rows.clone();
            (selection, list.drop_at, list.pull, list.focus.clone())
        });
        if pull_now != 0. {
            let top = self.scroll.top() + pull_now * upx(14., window) / px(1.);
            self.scroll.set_top(top.clamp(0., self.scroll.max()));
            redraw_in("pull", Duration::from_millis(16), window, cx);
        }

        let count = (*self.tracks).as_ref().len();
        let album = self.album && self.width >= 640.;
        let added = self.added.filter(|_| self.width >= 900.);
        let arranged = arrange((*self.tracks).as_ref(), self.discs.as_deref());
        let heights: Option<Rc<[f32]>> = arranged.as_ref().map(|rows| {
            let height = |row: &Row| match row {
                Row::Disc(_) => DISC_ROW,
                Row::Track(_) => ROW,
            };
            rows.iter().map(height).collect()
        });
        let rows_height = match &heights {
            Some(heights) => heights.iter().sum(),
            None => ROW * count as f32,
        };

        let head = div()
            .flex()
            .items_center()
            .gap(u(16.))
            .w_full()
            .h(u(HEAD))
            .mb(u(HEAD_GAP))
            .px(u(16.))
            .border_b_1()
            .border_color(theme::divider())
            .bg(theme::surface())
            .type_sm()
            .text_color(theme::subdued())
            .child(div().flex_none().w(u(36.)).text_right().child("#"))
            .child(cell(4., 160.).child(t("track.title")))
            .children(album.then(|| cell(3., 120.).child(t("track.album"))))
            .children(
                added
                    .is_some()
                    .then(|| cell(2., 120.).child(t("track.added"))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .w(u(144.))
                    .pr(u(28.))
                    .child(icon(Icon::Clock3).size(16.)),
            );

        let selected = (!selection.is_empty()).then(|| {
            let rows: Vec<usize> = selection.iter().copied().collect();
            dragged(&self.origin, &self.tracks, &rows)
        });
        let rows = Rc::new(Rows {
            list: list.clone(),
            tracks: self.tracks,
            selection,
            selected,
            cover: self.cover,
            album,
            added,
            track_numbers: self.track_numbers,
            extra: self.extra,
            origin: self.origin.clone(),
            on_play: self.on_play.clone(),
        });
        let virtual_rows = match (arranged, heights) {
            (Some(arranged), Some(heights)) => {
                virtual_list("rows", heights, move |row, _, window, cx| {
                    match &arranged[row] {
                        Row::Disc(name) => disc_row(name),
                        Row::Track(index) => rows.row(*index, window, cx),
                    }
                })
            }
            _ => virtual_rows(
                "rows",
                move |_, window| (count, upx(ROW, window)),
                move |row, _, window, cx| rows.row(row, window, cx),
            ),
        };

        let place = Probe::new((self.id.clone(), "rows"), window, cx);
        let body = div()
            .id("body")
            .relative()
            .w_full()
            .child(place.element())
            .child(virtual_rows)
            .children(drop_at.map(|at| {
                div()
                    .absolute()
                    .left(u(8.))
                    .right(u(8.))
                    .top(u(at as f32 * ROW - 1.))
                    .h(u(2.))
                    .rounded_full()
                    .bg(cx.accent().base)
            }))
            .when_some(self.on_reorder, |this, on_reorder| {
                let (origin, own) = (self.origin.clone(), self.origin.clone());
                let (moving, scroll) = (list.clone(), self.scroll.clone());
                this.on_drag_move(move |event: &DragMoveEvent<TrackDrag>, window, cx| {
                    let ours = event.drag(cx).origin == *origin;
                    let at = event.event.position;
                    let view = scroll.viewport();
                    let inside = ours && view.contains(&at);
                    let height = (at.y - event.bounds.top()) / upx(1., window);
                    let y = |value: Pixels| value / upx(1., window);
                    let pull = pull(y(at.y), y(view.top()), y(view.bottom()), EDGE);
                    let drop_at = inside.then(|| drop_position(height, count));
                    moving.update(cx, |list, cx| {
                        let pull = if inside { pull } else { 0. };
                        if list.drop_at != drop_at || list.pull != pull {
                            list.drop_at = drop_at;
                            list.pull = pull;
                            cx.notify();
                        }
                    });
                })
                .can_drop(move |value, _, _| {
                    value
                        .downcast_ref::<TrackDrag>()
                        .is_some_and(|drag| drag.origin == *own)
                })
                .on_drop({
                    let list = list.clone();
                    move |drag: &TrackDrag, window, cx| {
                        let at = list.update(cx, |list, cx| {
                            cx.notify();
                            list.drop_at.take()
                        });
                        if let Some(at) = at.filter(|&at| moves(&drag.indices, at)) {
                            on_reorder(&drag.indices, at, window, cx);
                        }
                    }
                })
            });

        let (scroll, on_play) = (self.scroll, self.on_play);
        let within = upx(HEAD + HEAD_GAP + rows_height, window);
        div()
            .id(self.id)
            .track_focus(&focus)
            .flex()
            .flex_none()
            .flex_col()
            .w_full()
            .child(sticky(TOP, Some(within), head))
            .child(body)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                let anchor = list.read(cx).selection.anchor;
                match key {
                    _ if count == 0 => return,
                    "down" | "up" if !modifiers.modified() => {
                        let step = if key == "down" { 1 } else { -1 };
                        let row = list.update(cx, |list, cx| {
                            cx.notify();
                            list.selection.step(step, count)
                        });
                        // Below the bars that stay at the top. Discs only add a little.
                        let unit = upx(1., window) / px(1.);
                        let start = (place.bounds().top() - scroll.viewport().top()) / px(1.);
                        let from = start + scroll.top() + row as f32 * ROW * unit;
                        scroll.reveal(from - (TOP + HEAD) * unit, from + ROW * unit);
                    }
                    "enter" => match anchor {
                        Some(anchor) => on_play(anchor, window, cx),
                        None => return,
                    },
                    "a" if modifiers.control => list.update(cx, |list, cx| {
                        list.selection.rows = (0..count).collect();
                        cx.notify();
                    }),
                    "escape" if !list.read(cx).selection.rows.is_empty() => {
                        list.update(cx, |list, cx| {
                            list.selection.rows.clear();
                            cx.notify();
                        });
                    }
                    _ => return,
                }
                cx.stop_propagation();
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Modifiers = Modifiers {
        control: false,
        alt: false,
        shift: false,
        platform: false,
        function: false,
    };
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..NONE
    };

    fn rows(selection: &Selection) -> Vec<usize> {
        selection.rows.iter().copied().collect()
    }

    #[test]
    fn selecting_rows() {
        let ctrl = Modifiers::control();
        let mut selection = Selection::default();
        // Shift without a beginning is a plain click.
        selection.press(3, SHIFT);
        assert_eq!(rows(&selection), [3]);
        selection.press(6, SHIFT);
        assert_eq!(rows(&selection), [3, 4, 5, 6]);
        selection.press(1, SHIFT);
        assert_eq!(rows(&selection), [1, 2, 3]);
        selection.press(2, ctrl);
        selection.press(8, ctrl);
        assert_eq!(rows(&selection), [1, 3, 8]);
        selection.press(5, NONE);
        assert_eq!(rows(&selection), [5]);
    }

    #[test]
    fn several_rows_can_be_dragged() {
        let mut selection = Selection::default();
        selection.press(2, NONE);
        selection.press(4, SHIFT);
        // Pressing one of them keeps all for a drag …
        selection.press(3, NONE);
        assert_eq!(rows(&selection), [2, 3, 4]);
        assert_eq!(selection.include(3), [2, 3, 4]);
        // … and a click without one leaves only that row.
        selection.release(3);
        assert_eq!(rows(&selection), [3]);
        assert_eq!(selection.include(7), [7]);
    }

    #[test]
    fn arrow_keys_stay_in_the_list() {
        let mut selection = Selection::default();
        assert_eq!(selection.step(1, 3), 0);
        assert_eq!(selection.step(1, 3), 1);
        assert_eq!(selection.step(-1, 3), 0);
        assert_eq!(selection.step(-1, 3), 0);
        selection.only(2);
        assert_eq!(selection.step(1, 3), 2);
    }

    #[test]
    fn where_rows_are_dropped() {
        assert_eq!(drop_position(-20., 4), 0);
        assert_eq!(drop_position(27., 4), 0);
        assert_eq!(drop_position(29., 4), 1);
        assert_eq!(drop_position(9000., 4), 4);
        assert!(!moves(&[2], 2));
        assert!(!moves(&[2], 3));
        assert!(moves(&[2], 4));
        assert!(moves(&[2, 3], 3));
        assert!(!moves(&[], 3));
    }

    #[test]
    fn dragging_to_the_edge_scrolls() {
        assert_eq!(pull(300., 100., 700., 56.), 0.);
        assert!((pull(128., 100., 700., 56.) + 0.5).abs() < 0.001);
        assert_eq!(pull(50., 100., 700., 56.), -1.);
        assert_eq!(pull(700., 100., 700., 56.), 1.);
    }

    #[test]
    fn albums_with_several_discs() {
        let track = |disc: Option<u32>| {
            Arc::new(Track {
                disc_number: disc,
                ..Track::default()
            })
        };
        let one = [track(None), track(Some(1))];
        assert!(arrange(&one, Some(&[])).is_none());
        let two = [track(Some(1)), track(Some(2)), track(Some(2))];
        assert!(arrange(&two, None).is_none());
        let rows = arrange(&two, Some(&[(2, "Live".into())])).unwrap();
        let names: Vec<_> = rows
            .iter()
            .map(|row| match row {
                Row::Disc(name) => name.clone(),
                Row::Track(index) => index.to_string(),
            })
            .collect();
        assert_eq!(names.len(), 5);
        assert!(names[2].ends_with("2 – Live"), "{names:?}");
        assert_eq!([&names[1], &names[3], &names[4]], ["0", "1", "2"]);
    }

    #[test]
    fn bars_dance_between_their_heights() {
        assert!((bar_height(0.) - 0.3).abs() < 0.001);
        assert!((bar_height(0.45) - 1.).abs() < 0.001);
        assert!((bar_height(0.9) - 0.3).abs() < 0.001);
    }
}
