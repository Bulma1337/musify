//! Scrolling like before: the wheel glides, and the 12-pixel scrollbar takes room beside the content
//! only while there is something to scroll.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ContentMask, DispatchPhase, Element, ElementId, GlobalElementId,
    HitboxBehavior, InspectorElementId, LayoutId, MouseMoveEvent, Pixels, Point, ScrollDelta,
    ScrollHandle, StyleRefinement, Window, canvas, div, fill, point, px, size,
};

use crate::drag::{DragArea, DragPhase};
use crate::focus;
use crate::theme::{self, u, upx};

/// Width of the scrollbar in design pixels.
pub const SCROLLBAR: f32 = 12.;
/// One notch of the wheel is three lines and moved the page by 100 pixels.
const LINE: f32 = 100. / 3.;
/// Time constant of the glide, in seconds.
const GLIDE: f32 = 0.045;
const MIN_THUMB: f32 = 24.;

#[derive(Default)]
struct Inner {
    handle: ScrollHandle,
    /// Where the glide is heading (distance from the top), and its last step.
    target: Cell<Option<(f32, Instant)>>,
    /// Whether the scrollbar takes room, as decided in the last frame.
    room: Cell<Room>,
    /// Distance between the pointer and the top of the thumb while it is dragged.
    grab: Cell<Option<f32>>,
    /// What had got the focus outside of the area, while its content is laid out.
    outside: Cell<Option<Bounds<Pixels>>>,
    thumb_hovered: Cell<bool>,
}

/// Whether the scrollbar takes room beside the content.
///
/// The room can decide about itself: pictures as wide as the area get lower beside the scrollbar, so
/// that everything fits, and higher again without it, so that it does not. Going by the height alone
/// would show and hide the scrollbar in turns, with every frame. So it only goes away when the
/// content fits without it, too.
#[derive(Clone, Copy, Debug, Default)]
struct Room {
    taken: bool,
    /// Height of the content without the scrollbar, until it is known beside it.
    wide: Option<f32>,
    /// Height of the content beside the scrollbar.
    height: f32,
    /// How much higher the content is without the scrollbar.
    extra: f32,
}

impl Room {
    /// Decides for the next frame from the height of the content in this one. `limit` is the height
    /// it has to fit in, `share` that of the scrollbar in the width of the content.
    fn next(mut self, content: f32, limit: f32, share: f32) -> Self {
        let fits = |height: f32| height - limit < 1.;
        if !self.taken {
            if !fits(content) {
                self.taken = true;
                self.wide = Some(content);
            }
            return self;
        }
        if let Some(wide) = self.wide.take() {
            self.extra = (wide - content).max(0.);
        } else if (content - self.height).abs() >= 1. {
            // Other content. It grows with its width at most, whatever was there before.
            self.extra = self.extra.min(content * share);
        }
        self.height = content;
        self.taken = !fits(content + self.extra);
        self
    }
}

/// Position of a scrollable area. Keep it in the page's state so that it survives going back.
#[derive(Clone, Default)]
pub struct Scroll(Rc<Inner>);

impl Scroll {
    pub fn new() -> Self {
        Self::default()
    }

    /// Distance scrolled from the top, in window pixels.
    pub fn top(&self) -> f32 {
        -(self.0.handle.offset().y / px(1.))
    }

    /// Whether the scrollbar takes [`SCROLLBAR`] of the width: when there is something to scroll, or
    /// would be without it.
    pub fn overflows(&self) -> bool {
        self.0.room.get().taken
    }

    /// Looks at the height of the content in this frame. True when the next one has to be drawn
    /// because the scrollbar comes or goes.
    fn make_room(&self, max_height: Option<Pixels>, bar: Pixels) -> bool {
        let area = self.viewport().size;
        let content = self.0.handle.bounds_for_item(0);
        let content = content.map_or(area.height + px(self.max()), |bounds| bounds.size.height);
        let limit = max_height.unwrap_or(area.height);
        let share = bar / area.width.max(px(1.));
        let before = self.0.room.get();
        let next = before.next(content / px(1.), limit / px(1.), share);
        self.0.room.set(next);
        next.taken != before.taken
    }

    /// The furthest [`Scroll::top`] can get.
    pub fn max(&self) -> f32 {
        self.0.handle.max_offset().y / px(1.)
    }

    /// The visible area in window coordinates, as of the last frame.
    pub fn viewport(&self) -> Bounds<Pixels> {
        self.0.handle.bounds()
    }

    /// Jumps to a position.
    pub fn set_top(&self, top: f32) {
        self.0.target.set(None);
        self.jump(top);
    }

    fn jump(&self, top: f32) {
        let offset = self.0.handle.offset();
        self.0.handle.set_offset(point(offset.x, px(-top.max(0.))));
    }

    /// Glides to a position.
    pub fn glide_to(&self, top: f32, window: &mut Window) {
        let top = top.clamp(0., self.max());
        let started = self
            .0
            .target
            .get()
            .map_or_else(Instant::now, |(_, last)| last);
        self.0.target.set(Some((top, started)));
        window.refresh();
    }

    /// Scrolls just far enough to show the range `from..to` of the content.
    pub fn reveal(&self, from: f32, to: f32) {
        let height = self.viewport().size.height / px(1.);
        let top = self.top();
        if from < top {
            self.set_top(from);
        } else if to > top + height {
            self.set_top(to - height);
        }
    }

    /// Moves one step of the glide. True while it is still going.
    fn step(&self, reduce_motion: bool) -> bool {
        let Some((target, last)) = self.0.target.get() else {
            return false;
        };
        let now = Instant::now();
        // A first step as long as a frame, so the wheel answers at once.
        let passed = (now - last).as_secs_f32().clamp(1. / 240., 0.05);
        let top = self.top();
        let next = top + (target - top) * (1. - (-passed / GLIDE).exp());
        if reduce_motion || (target - next).abs() < 0.5 {
            self.0.target.set(None);
            self.jump(target);
            return false;
        }
        self.jump(next);
        self.0.target.set(Some((target, now)));
        true
    }

    fn wheel(&self, delta: ScrollDelta) -> bool {
        if self.max() < 1. {
            return false;
        }
        match delta {
            // Touchpads bring their own smoothness.
            ScrollDelta::Pixels(delta) => {
                self.set_top((self.top() - delta.y / px(1.)).min(self.max()));
            }
            ScrollDelta::Lines(delta) => {
                let from = self.0.target.get().map_or(self.top(), |(target, _)| target);
                let target = (from - delta.y * LINE).clamp(0., self.max());
                let started = self
                    .0
                    .target
                    .get()
                    .map_or_else(Instant::now, |(_, last)| last);
                self.0.target.set(Some((target, started)));
            }
        }
        true
    }

    /// Offset and length of the thumb on a bar of this length.
    fn thumb(&self, bar: f32, min: f32) -> Option<(f32, f32)> {
        let (height, max) = (self.viewport().size.height / px(1.), self.max());
        if max < 1. || height <= 0. {
            return None;
        }
        let length = (bar * height / (height + max)).max(min).min(bar);
        Some(((bar - length) * (self.top() / max).clamp(0., 1.), length))
    }
}

/// A vertically scrolling area that fills its parent. Style it like a `div`.
pub fn scroll_area(id: impl Into<ElementId>, scroll: &Scroll) -> ScrollArea {
    ScrollArea {
        id: id.into(),
        scroll: scroll.clone(),
        max_height: None,
        gutter: true,
        children: Vec::new(),
        style: StyleRefinement::default(),
    }
}

#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    scroll: Scroll,
    max_height: Option<Pixels>,
    gutter: bool,
    children: Vec<AnyElement>,
    style: StyleRefinement,
}

impl ScrollArea {
    /// As high as its content, up to this height (menus, dialogs), instead of filling the parent.
    pub fn fit(mut self, max_height: Pixels) -> Self {
        self.max_height = Some(max_height);
        self
    }

    /// Lays the scrollbar over the content instead of making room for it.
    pub fn overlay_bar(mut self) -> Self {
        self.gutter = false;
        self
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = self.scroll;
        if scroll.step(cx.reduce_motion()) {
            window.request_animation_frame();
        }
        let overflows = scroll.overflows();
        let drag = DragArea::new((self.id.clone(), "bar"), window, cx);
        let dragging = drag.dragging;

        let mut content = div().w_full().flex_none();
        content.style().refine(&self.style);
        let wheel = scroll.clone();
        let view = window.current_view();
        let viewport = div()
            .id(self.id)
            .w_full()
            .overflow_hidden()
            .track_scroll(&scroll.0.handle)
            .on_scroll(move |event, _, cx| {
                // An area that cannot scroll leaves the wheel to the one around it.
                if !event.modifiers.control && wheel.wheel(event.delta) {
                    cx.notify(view);
                    cx.stop_propagation();
                }
            })
            .child(content.children(self.children));

        // Placed after the content, so its size of this frame is known.
        let watch = scroll.clone();
        let max_height = self.max_height;
        let before = scroll.clone();
        let paint = scroll.clone();
        let bar = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(u(SCROLLBAR))
            .child(
                canvas(
                    move |bounds, window, _| {
                        if watch.make_room(max_height, bounds.size.width) {
                            window.request_animation_frame();
                        }
                        let outside = watch.0.outside.take();
                        if let Some(way) = focus::end(outside, watch.viewport()) {
                            watch.set_top((watch.top() + way).min(watch.max()));
                            window.request_animation_frame();
                        }
                        window.insert_hitbox(bounds, HitboxBehavior::Normal)
                    },
                    move |bounds, hitbox, window, _| {
                        let thumb = {
                            let paint = paint.clone();
                            move |window: &Window| {
                                let bar = bounds.size.height / px(1.);
                                let min = upx(MIN_THUMB, window) / px(1.);
                                paint.thumb(bar, min).map(|(top, length)| {
                                    let origin = point(bounds.left(), bounds.top() + px(top));
                                    Bounds::new(origin, size(bounds.size.width, px(length)))
                                })
                            }
                        };
                        let Some(shape) = thumb(window) else { return };
                        let hovered =
                            hitbox.is_hovered(window) && shape.contains(&window.mouse_position());
                        paint.0.thumb_hovered.set(hovered);
                        let color = theme::white(if hovered || dragging { 0.45 } else { 0.28 });
                        let inner = shape.inset(upx(3., window));
                        let radius = inner.size.width / 2.;
                        window.paint_quad(fill(inner, color).corner_radii(radius));
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Bubble {
                                return;
                            }
                            let hovered = hitbox.is_hovered(window)
                                && thumb(window)
                                    .is_some_and(|shape| shape.contains(&event.position));
                            if paint.0.thumb_hovered.replace(hovered) != hovered {
                                cx.notify(view);
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .when(overflows, |this| {
                let scroll = scroll.clone();
                this.child(drag.element(move |event, window, cx| {
                    let bar = event.bounds.size.height / px(1.);
                    let min = upx(MIN_THUMB, window) / px(1.);
                    let Some((top, length)) = scroll.thumb(bar, min) else {
                        return;
                    };
                    let y = (event.position.y - event.bounds.top()) / px(1.);
                    match event.phase {
                        DragPhase::Start if (top..top + length).contains(&y) => {
                            scroll.0.grab.set(Some(y - top));
                        }
                        // Beside the thumb: a page further.
                        DragPhase::Start => {
                            let page = scroll.viewport().size.height / px(1.) * 0.875;
                            let page = if y < top { -page } else { page };
                            scroll.glide_to(scroll.top() + page, window);
                        }
                        DragPhase::Move => {
                            let Some(grab) = scroll.0.grab.get() else {
                                return;
                            };
                            let way = (bar - length).max(1.);
                            let share = ((y - grab) / way).clamp(0., 1.);
                            scroll.set_top(share * scroll.max());
                            cx.notify(view);
                        }
                        DragPhase::End => scroll.0.grab.set(None),
                    }
                }))
            });

        let begin = canvas(
            move |_, _, _| before.0.outside.set(focus::begin()),
            |_, (), _, _| {},
        );
        let area = div().relative().child(begin.absolute().size_0());
        match self.max_height {
            Some(height) => area.w_full().child(viewport.max_h(height)),
            None => area.size_full().min_h_0().child(viewport.h_full()),
        }
        .when(overflows && self.gutter, |this| this.pr(u(SCROLLBAR)))
        .child(bar)
    }
}

/// Keeps its child in view while its parent scrolls past (`position: sticky`): it stays `top` design
/// pixels below the upper edge of the scrolling area, but never leaves the space it is given by
/// `within` (height of the content it belongs to, from its own top).
pub fn sticky(top: f32, within: Option<Pixels>, child: impl IntoElement) -> Sticky {
    Sticky {
        top,
        within,
        child: Some(child.into_any_element()),
    }
}

pub struct Sticky {
    top: f32,
    within: Option<Pixels>,
    child: Option<AnyElement>,
}

impl Element for Sticky {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("laid out once");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let Some(child) = self.child.take() else {
            return;
        };
        let mask = window.content_mask();
        let line = mask.bounds.top() + upx(self.top, window);
        let mut shift = (line - bounds.top()).max(px(0.));
        if let Some(within) = self.within {
            shift = shift.min((within - bounds.size.height).max(px(0.)));
        }
        let offset: Point<Pixels> = window.element_offset() + point(px(0.), shift);
        // Drawn after its siblings, which would cover it otherwise.
        let mask = ContentMask {
            bounds: mask.bounds,
        };
        window.defer_draw(child, offset, 0, Some(mask));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The panel's width and how high its content is in it: two pictures and lines of text.
    fn panel(width: f32) -> f32 {
        width + (width - 32.) * 0.75 + 400.
    }

    /// Draws frames like the app and counts how often the scrollbar comes or goes.
    fn draw(room: &mut Room, frames: usize, limit: f32, content: impl Fn(f32) -> f32) -> usize {
        let mut changes = 0;
        for _ in 0..frames {
            let width = if room.taken { 308. - SCROLLBAR } else { 308. };
            let next = room.next(content(width), limit, SCROLLBAR / width);
            changes += usize::from(next.taken != room.taken);
            *room = next;
        }
        changes
    }

    #[test]
    fn the_scrollbar_comes_to_rest_at_every_height() {
        for limit in 800..1000 {
            let limit = limit as f32;
            let mut room = Room::default();
            draw(&mut room, 3, limit, panel);
            assert_eq!(draw(&mut room, 50, limit, panel), 0, "height {limit}");
            // Never something out of reach, and no room without a reason.
            assert_eq!(room.taken, panel(308.) - limit >= 1., "height {limit}");
        }
    }

    #[test]
    fn resizing_the_window_shows_and_hides_the_scrollbar_once() {
        let mut room = Room::default();
        let mut changes = 0;
        for limit in (800..1000).rev().chain(800..1000) {
            changes += draw(&mut room, 1, limit as f32, panel);
        }
        assert_eq!(changes, 2);
        assert!(!room.taken);
    }

    #[test]
    fn other_content_gets_the_room_back() {
        let mut room = Room::default();
        draw(&mut room, 5, 910., panel);
        assert!(room.taken, "fits only beside the scrollbar");
        // The next track: less text.
        assert!(draw(&mut room, 5, 910., |width| panel(width) - 60.) <= 1);
        assert!(!room.taken);

        // The content came in shorter while the scrollbar appeared.
        let mut room = Room::default().next(5000., 910., 0.04);
        room = room.next(850., 910., 0.04);
        assert!(room.taken);
        draw(&mut room, 5, 910., |_| 840.);
        assert!(!room.taken);
    }
}
