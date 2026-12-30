//! The queue and what was played before.
//!
//! The rows of the queue can be dragged to another place in their part, and tracks of other lists
//! can be dropped among the tracks queued by hand. Only visible rows exist, so long queues stay fast.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, DragMoveEvent, ElementId, Entity, MouseButton, MouseDownEvent,
    Pixels, Point, SharedString, Window, div, px,
};
use musify_core::i18n::format::format_duration;
use musify_core::i18n::{t, t_with};
use musify_core::player::QueueItem;
use musify_core::reorder::DraggedTracks;
use musify_ui::*;

use super::panel_header;
use crate::media::*;
use crate::state::{self, AppState as _};

const ROW: f32 = 64.;
/// "Now playing", the first heading.
const FIRST_HEADING: f32 = 33.;
/// The headings of the two lists.
const HEADING: f32 = 41.;
/// The hint of the empty manual queue, on two lines, until it has been measured.
const HINT: f32 = 66.;
/// A dragged row this close to the edge of the panel scrolls it.
const EDGE: f32 = 56.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Queue,
    History,
}

/// The two lists that can be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Manual,
    Upcoming,
}

impl Section {
    /// Where rows dragged out of the list come from.
    fn origin(self) -> &'static str {
        match self {
            Self::Manual => "queue:manual",
            Self::Upcoming => "queue:upcoming",
        }
    }

    /// Any tracks can be queued by hand; what follows from the context can only change its order.
    fn accepts(self, origin: &str) -> bool {
        self == Self::Manual || origin == self.origin()
    }
}

/// Where a row stands.
#[derive(Clone, Copy)]
enum Place {
    Current,
    History(usize),
    Listed(Section, usize),
}

/// Where dragged tracks would land: in front of the row at `index`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    section: Section,
    index: usize,
}

/// What the positions of a drag are measured against, as of the last frame.
#[derive(Clone)]
struct Places {
    /// Everything that scrolls.
    content: Probe,
    /// The hint, whose height depends on how its text wraps.
    hint: Probe,
}

pub struct QueuePanel {
    tab: Tab,
    scroll: Scroll,
    /// The pointer while tracks are dragged, and where they come from.
    over: Option<(Point<Pixels>, SharedString)>,
    /// Key of the dragged queue row. Its position may change while it is dragged (the next track
    /// starts), so it is looked up again when it is dropped.
    moving: Option<Arc<str>>,
}

impl QueuePanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            tab: Tab::Queue,
            scroll: Scroll::new(),
            over: None,
            moving: None,
        }
    }
}

impl Render for QueuePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = div()
            .absolute()
            .left(u(16.))
            .top(u(15.))
            .flex()
            .gap(u(16.))
            .child(self.tab_button(Tab::Queue, "queue-tab", "queue.title", window, cx))
            .child(self.tab_button(Tab::History, "history-tab", "queue.history", window, cx));
        let content = match self.tab {
            Tab::Queue => self.queue_view(window, cx),
            Tab::History => history_view(cx),
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(panel_header("", None))
                    .child(tabs),
            )
            .child(
                div().flex_1().min_h_0().child(
                    scroll_area("queue-scroll", &self.scroll)
                        .px(u(8.))
                        .pb(u(16.))
                        .child(content),
                ),
            )
    }
}

impl QueuePanel {
    fn tab_button(
        &self,
        tab: Tab,
        id: &'static str,
        label: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let chosen = self.tab == tab;
        let line = if chosen {
            cx.accent().base
        } else {
            theme::white(0.)
        };
        let state = Interaction::new(id, window, cx);
        state
            .track(div().id(id))
            .relative()
            .pb(u(4.))
            .border_b_2()
            .border_color(line)
            .type_sm()
            .bold()
            .whitespace_nowrap()
            .text_color(if chosen {
                theme::text()
            } else {
                theme::subdued()
            })
            .hover(|style| style.text_color(theme::text()))
            .child(t(label))
            .children(state.ring(4., cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tab = tab;
                cx.notify();
            }))
    }

    /// Where something dragged from `origin` to `at` would land.
    fn target(
        &self,
        at: Point<Pixels>,
        origin: &str,
        places: &Places,
        window: &Window,
        cx: &App,
    ) -> Option<Target> {
        if !self.scroll.viewport().contains(&at) {
            return None;
        }
        let unit = upx(1., window);
        let y = (at.y - places.content.bounds().top()) / unit;
        let queue = cx.player().queue();
        let hint = hint_height(places, window);
        locate(y, queue.manual().len(), queue.upcoming_len(), hint)
            .filter(|target| target.section.accepts(origin))
    }

    fn dropped(
        &mut self,
        drag: &TrackDrag,
        places: &Places,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.over = None;
        cx.notify();
        let at = window.mouse_position();
        let Some(Target { section, index }) = self.target(at, &drag.origin, places, window, cx)
        else {
            return;
        };

        if drag.origin == section.origin() {
            let Some(key) = self.moving.take() else {
                return;
            };
            let queue = cx.player().queue();
            let from = match section {
                Section::Manual => queue.manual().iter().position(|item| item.key == key),
                Section::Upcoming => queue.upcoming_items().position(|item| item.key == key),
            };
            let Some(from) = from.filter(|&from| moves(from, index)) else {
                return;
            };
            cx.update_player(|player| match section {
                Section::Manual => player.move_manual(&[from], index),
                Section::Upcoming => player.move_upcoming(&[from], index),
            });
        } else if !drag.tracks.is_empty() {
            // Only the manual queue takes tracks from elsewhere: added at its end, then moved.
            let tracks = drag.tracks.clone();
            cx.update_player(|player| {
                let before = player.queue().manual().len();
                let added: Vec<usize> = (before..before + tracks.len()).collect();
                player.add_to_queue(tracks);
                player.move_manual(&added, index);
            });
        }
    }

    fn queue_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let queue = cx.player().queue();
        let Some(current) = queue.current().cloned() else {
            return note("queue.empty");
        };
        let (manual, upcoming) = (queue.manual().len(), queue.upcoming_len());
        let name = queue.context.as_ref().map(|context| context.name.clone());
        let places = Places {
            content: Probe::new("queue-content", window, cx),
            hint: Probe::new("queue-hint", window, cx),
        };

        // Worked out here and not while the pointer moves: the list also scrolls under a pointer
        // that rests.
        if !cx.has_active_drag() {
            self.over = None;
        }
        let target = self
            .over
            .as_ref()
            .and_then(|(at, origin)| self.target(*at, origin, &places, window, cx));
        let drag_at = self.over.as_ref().map(|(at, _)| *at);
        let view = self.scroll.viewport();
        let strength = drag_at.filter(|at| view.contains(at)).map_or(0., |at| {
            let unit = upx(1., window);
            pull(at.y / unit, view.top() / unit, view.bottom() / unit, EDGE)
        });
        if strength != 0. {
            let top = self.scroll.top() + strength * (upx(14., window) / px(1.));
            self.scroll.set_top(top.clamp(0., self.scroll.max()));
            redraw_in("queue-pull", Duration::from_millis(16), window, cx);
        }

        let panel = cx.entity();
        let clear = (manual > 0).then(|| clear_button(window, cx));
        let hint = (manual == 0).then(|| {
            let over = target.is_some_and(|target| target.section == Section::Manual);
            let border = if over {
                cx.accent().base
            } else {
                theme::divider()
            };
            div().relative().child(places.hint.element()).child(
                div()
                    .mx(u(8.))
                    .p(u(12.))
                    .rounded(u(6.))
                    .border_1()
                    .border_dashed()
                    .border_color(border)
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(t("queue.dropHint")),
            )
        });

        let next_from = t_with(
            "queue.nextFrom",
            &[("name", name.unwrap_or_default().into())],
        );
        let after = if upcoming > 0 { upcoming + 1 } else { 0 };
        let mut heights = vec![ROW; manual + after];
        if upcoming > 0 {
            heights[manual] = HEADING;
        }
        let rows = {
            let panel = panel.clone();
            virtual_list("queue-rows", Rc::from(heights), move |row, _, _, cx| {
                if row == manual && upcoming > 0 {
                    return heading(next_from.clone(), None).into_any_element();
                }
                let (section, index) = if row < manual {
                    (Section::Manual, row)
                } else {
                    (Section::Upcoming, row - manual - 1)
                };
                let queue = cx.player().queue();
                let item = match section {
                    Section::Manual => queue.manual().get(index),
                    Section::Upcoming => queue.upcoming(index),
                };
                match item.cloned() {
                    Some(item) => queue_row(item, Place::Listed(section, index), &panel, cx),
                    None => div().into_any_element(),
                }
            })
        };

        let line = target
            .and_then(|target| line_top(target, manual, hint_height(&places, window)))
            .map(|top| {
                div()
                    .absolute()
                    .left(u(8.))
                    .right(u(8.))
                    .top(u(top))
                    .h(u(2.))
                    .rounded_full()
                    .bg(cx.accent().base)
            });

        let dropping = places.clone();
        div()
            .id("queue-list")
            .relative()
            .w_full()
            .child(places.content.element())
            .child(
                div()
                    .flex()
                    .items_end()
                    .h(u(FIRST_HEADING))
                    .px(u(8.))
                    .pb(u(4.))
                    .type_px(14., 21.)
                    .bold()
                    .child(div().min_w_0().truncate().child(t("queue.nowPlaying"))),
            )
            .child(
                div()
                    .h(u(ROW))
                    .child(queue_row(current, Place::Current, &panel, cx)),
            )
            .child(heading(t("queue.nextInQueue"), clear))
            .children(hint)
            .child(rows)
            .children(line)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<TrackDrag>, _, cx| {
                    let origin = SharedString::from(event.drag(cx).origin.clone());
                    let over = Some((event.event.position, origin));
                    if this.over != over {
                        this.over = over;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(move |this, drag: &TrackDrag, window, cx| {
                this.dropped(drag, &dropping, window, cx);
            }))
            .into_any_element()
    }
}

/// The list of what was played in this session, newest first.
fn history_view(cx: &mut Context<QueuePanel>) -> AnyElement {
    let count = cx.player().queue().history().len();
    if count == 0 {
        return note("queue.historyEmpty");
    }
    let panel = cx.entity();
    virtual_rows(
        "history-rows",
        move |_, window| (count, upx(ROW, window)),
        move |index, _, _, cx| match cx.player().queue().history().get(index).cloned() {
            Some(item) => queue_row(item, Place::History(index), &panel, cx),
            None => div().into_any_element(),
        },
    )
    .into_any_element()
}

/// What an empty list says.
fn note(key: &str) -> AnyElement {
    div()
        .px(u(8.))
        .pt(u(8.))
        .type_sm()
        .text_color(theme::subdued())
        .child(t(key))
        .into_any_element()
}

/// The heading of a list, with a button at its end.
fn heading(title: String, action: Option<AnyElement>) -> Div {
    div()
        .flex()
        .items_end()
        .justify_between()
        .gap(u(8.))
        .h(u(HEADING))
        .px(u(8.))
        .pb(u(4.))
        .type_px(14., 21.)
        .child(div().min_w_0().truncate().bold().child(title))
        .children(action)
}

fn clear_button(window: &mut Window, cx: &mut App) -> AnyElement {
    let state = Interaction::new("queue-clear", window, cx);
    state
        .track(div().id("queue-clear"))
        .relative()
        .flex_none()
        .type_sm()
        .bold()
        .text_color(theme::subdued())
        .hover(|style| style.text_color(theme::text()))
        .child(t("queue.clear"))
        .children(state.ring(4., cx))
        .on_click(|_, _, cx| cx.update_player(|player| player.clear_manual_queue()))
        .into_any_element()
}

fn remove(key: &Arc<str>, cx: &mut App) {
    let key = key.clone();
    cx.update_player(|player| player.remove_from_queue(&[key]));
}

/// One track with its cover. Rows of the two lists can be removed and dragged.
fn queue_row(item: QueueItem, place: Place, panel: &Entity<QueuePanel>, cx: &App) -> AnyElement {
    let track = item.track.clone();
    let key = item.key.clone();
    let accent = cx.accent().base;
    let (id, group): (ElementId, SharedString) = match place {
        Place::Current => ("current".into(), "queue-current".into()),
        Place::History(index) => (("history", index).into(), format!("history-{index}").into()),
        Place::Listed(section, index) => {
            let name = section.origin();
            ((name, index).into(), format!("{name}-{index}").into())
        }
    };
    let current = matches!(place, Place::Current);
    let listed = match place {
        Place::Listed(section, index) => Some((section, index)),
        _ => None,
    };

    let recommended = item.recommended.then(|| {
        div()
            .id("recommended")
            .flex_none()
            .text_color(accent)
            .tip(t("player.recommended"))
            .child(icon(Icon::Sparkles).size(12.))
    });
    let text = div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .type_px(14., 21.)
                .text_color(if current { accent } else { theme::text() })
                .child(track.title.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .type_sm()
                .text_color(theme::subdued())
                .children(recommended)
                .child(div().min_w_0().truncate().child(track.artist_line.clone())),
        );
    let close = listed.map(|_| {
        let key = key.clone();
        div()
            .id("remove")
            .flex_none()
            .invisible()
            .group_hover(group.clone(), |style| style.visible())
            .text_color(theme::subdued())
            .hover(|style| style.text_color(theme::text()))
            .child(icon(Icon::X))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                remove(&key, cx);
            })
    });

    let (menu_track, menu_key) = (track.clone(), key.clone());
    let jump = key.clone();
    div()
        .id(id)
        .group(group)
        .flex()
        .items_center()
        .gap(u(12.))
        .size_full()
        .p(u(8.))
        .rounded(u(6.))
        .hover(|style| style.bg(theme::highlight()))
        .child(
            Cover::new(track.cover.as_deref(), 48.)
                .fallback(Fallback::Track)
                .flat(),
        )
        .child(text)
        .children(close)
        .child(
            div()
                .flex_none()
                .w(u(40.))
                .text_right()
                .type_sm()
                .tabular()
                .text_color(theme::subdued())
                .child(format_duration(track.duration_ms)),
        )
        .on_mouse_down(
            MouseButton::Right,
            move |event: &MouseDownEvent, window, cx| {
                let key = menu_key.clone();
                let menu = track_menu(
                    vec![menu_track.clone()],
                    |menu| {
                        if listed.is_none() {
                            return menu;
                        }
                        menu.separator().item(
                            MenuItem::new(t("queue.remove"))
                                .icon(icon(Icon::ListX))
                                .on_select(move |_, cx| remove(&key, cx)),
                        )
                    },
                    cx,
                );
                open_menu(menu, Anchor::Point(event.position), window, cx);
            },
        )
        .when(!current, |this| {
            this.on_click(move |event, _, cx| {
                if event.click_count() == 2 {
                    cx.update_player(|player| player.jump_to(&jump));
                }
            })
        })
        .when_some(listed, |this, (section, index)| {
            let drag: TrackDrag = Rc::new(DraggedTracks::new(
                section.origin(),
                vec![track.clone()],
                vec![index],
            ));
            let panel = panel.clone();
            this.on_drag(drag, move |drag, offset, _, cx| {
                panel.update(cx, |panel, _| panel.moving = Some(key.clone()));
                let title = drag.tracks.first().map(|track| track.title.clone());
                let title = title.unwrap_or_default();
                cx.new(|_| RowLabel { title, offset })
            })
        })
        .into_any_element()
}

/// What hangs on the pointer while a row is dragged: its title.
struct RowLabel {
    title: String,
    offset: Point<Pixels>,
}

impl Render for RowLabel {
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
                    .child(self.title.clone()),
            )
    }
}

fn hint_height(places: &Places, window: &Window) -> f32 {
    let height = places.hint.bounds().size.height / upx(1., window);
    if height > 0. { height } else { HINT }
}

/// What lies `y` design pixels below the top of the queue. Headings and the hint stand for the end
/// of their list; "now playing" and the space below the lists take nothing.
fn locate(y: f32, manual: usize, upcoming: usize, hint: f32) -> Option<Target> {
    let start = FIRST_HEADING + ROW;
    let rows = start + HEADING;
    let end = rows
        + if manual == 0 {
            hint
        } else {
            manual as f32 * ROW
        };
    // The upper half of a row is in front of it, the lower half behind it.
    let among = |from: f32, count: usize| (((y - from) / ROW).round().max(0.) as usize).min(count);
    if y < start {
        return None;
    }
    if y < end {
        let index = if y < rows {
            manual
        } else {
            among(rows, manual)
        };
        return Some(Target {
            section: Section::Manual,
            index,
        });
    }
    let below = end + HEADING;
    if upcoming == 0 || y >= below + upcoming as f32 * ROW {
        return None;
    }
    let index = if y < below {
        upcoming
    } else {
        among(below, upcoming)
    };
    Some(Target {
        section: Section::Upcoming,
        index,
    })
}

/// Distance of the drop line from the top. The empty manual queue lights up its hint instead.
fn line_top(target: Target, manual: usize, hint: f32) -> Option<f32> {
    let rows = FIRST_HEADING + ROW + HEADING;
    let at = target.index as f32 * ROW - 1.;
    match target.section {
        Section::Manual => (manual > 0).then_some(rows + at),
        Section::Upcoming => {
            let above = if manual == 0 {
                hint
            } else {
                manual as f32 * ROW
            };
            Some(rows + above + HEADING + at)
        }
    }
}

/// Whether putting the row at `from` in front of the row at `to` changes anything.
fn moves(from: usize, to: usize) -> bool {
    to != from && to != from + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(section: Section, index: usize) -> Option<Target> {
        Some(Target { section, index })
    }

    #[test]
    fn where_tracks_land_in_the_queue() {
        use Section::{Manual, Upcoming};
        // Two queued by hand (138…266), three to come (307…499).
        let find = |y| locate(y, 2, 3, HINT);
        assert_eq!(find(50.), None);
        assert_eq!(find(100.), at(Manual, 2));
        assert_eq!(find(150.), at(Manual, 0));
        assert_eq!(find(180.), at(Manual, 1));
        assert_eq!(find(260.), at(Manual, 2));
        assert_eq!(find(280.), at(Upcoming, 3));
        assert_eq!(find(310.), at(Upcoming, 0));
        assert_eq!(find(490.), at(Upcoming, 3));
        assert_eq!(find(500.), None);
    }

    #[test]
    fn an_empty_manual_queue_takes_tracks_on_its_hint() {
        assert_eq!(locate(180., 0, 3, HINT), at(Section::Manual, 0));
        assert_eq!(locate(250., 0, 3, HINT), at(Section::Upcoming, 0));
        assert_eq!(locate(250., 0, 3, 126.), at(Section::Manual, 0));
        assert_eq!(locate(250., 0, 0, HINT), None);
    }

    #[test]
    fn the_drop_line_is_above_the_row() {
        let line = |section, index, manual| line_top(Target { section, index }, manual, HINT);
        assert_eq!(line(Section::Manual, 1, 2), Some(201.));
        assert_eq!(line(Section::Manual, 0, 0), None);
        assert_eq!(line(Section::Upcoming, 0, 2), Some(306.));
        assert_eq!(line(Section::Upcoming, 0, 0), Some(244.));
    }

    #[test]
    fn only_the_own_order_of_what_comes_next_can_change() {
        assert!(Section::Manual.accepts("album:1"));
        assert!(Section::Manual.accepts("queue:upcoming"));
        assert!(Section::Upcoming.accepts("queue:upcoming"));
        assert!(!Section::Upcoming.accepts("queue:manual"));
        assert!(!Section::Upcoming.accepts("album:1"));
        assert!(!moves(2, 2));
        assert!(!moves(2, 3));
        assert!(moves(2, 0));
        assert!(moves(2, 4));
    }

    #[test]
    fn dragging_to_the_edge_scrolls() {
        assert_eq!(pull(300., 100., 700., EDGE), 0.);
        assert_eq!(pull(50., 100., 700., EDGE), -1.);
        assert_eq!(pull(700., 100., 700., EDGE), 1.);
    }
}
