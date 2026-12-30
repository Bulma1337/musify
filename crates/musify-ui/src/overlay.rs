//! What floats above the pages: menus, popovers, dialogs and short messages. The window's root view
//! draws [`layer`] as its last child.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Canvas, Context, ElementId, Entity, FocusHandle, Global, Pixels, Point, Size,
    Window, canvas, deferred, div, point, px,
};

use crate::dialog::OpenDialog;
use crate::menu::OpenMenu;
use crate::theme::upx;
use crate::toast::Toast;

/// Above everything a page defers (sticky headers), below the tooltips.
const PRIORITY: usize = 100;

pub(crate) struct Overlays {
    pub menu: Option<OpenMenu>,
    pub dialogs: Vec<OpenDialog>,
    pub toasts: Vec<Toast>,
    pub next_id: usize,
}

struct Current(Entity<Overlays>);

impl Global for Current {}

pub(crate) fn overlays(cx: &mut App) -> Entity<Overlays> {
    if !cx.has_global::<Current>() {
        let entity = cx.new(|_| Overlays {
            menu: None,
            dialogs: Vec::new(),
            toasts: Vec::new(),
            next_id: 0,
        });
        cx.set_global(Current(entity));
    }
    cx.global::<Current>().0.clone()
}

/// Whether a menu or dialog is open; the shortcuts of the window rest meanwhile.
pub fn is_open(cx: &App) -> bool {
    cx.try_global::<Current>().is_some_and(|current| {
        let overlays = current.0.read(cx);
        overlays.menu.is_some() || !overlays.dialogs.is_empty()
    })
}

/// The last child of the window's root view.
pub fn layer(cx: &mut App) -> impl IntoElement {
    deferred(overlays(cx)).with_priority(PRIORITY)
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dialogs: Vec<_> = self
            .dialogs
            .iter()
            .map(|dialog| dialog.render(window, cx))
            .collect();
        let menu = self.menu.as_ref().map(|menu| menu.render(window, cx));
        let toasts = crate::toast::render(&self.toasts, window, cx);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .children(dialogs)
            .children(menu)
            .child(toasts)
    }
}

/// Gives the focus back to what had it before, unless it has moved on by itself.
pub(crate) fn restore_focus(
    previous: Option<FocusHandle>,
    own: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    if own.contains_focused(window, cx) || window.focused(cx).is_none() {
        match previous {
            Some(previous) => previous.focus(window, cx),
            None => window.blur(cx),
        }
    }
}

/// Where a menu or popover opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// At the pointer (context menus).
    Point(Point<Pixels>),
    /// Below an element, at its left or right edge; above it when there is no room.
    Below {
        bounds: Bounds<Pixels>,
        end: bool,
        /// Distance in design pixels.
        gap: f32,
    },
    /// Above an element, centered; below it when there is no room.
    Above { bounds: Bounds<Pixels>, gap: f32 },
    /// Beside a menu entry (submenus).
    Beside { bounds: Bounds<Pixels> },
}

impl Anchor {
    pub fn below(bounds: Bounds<Pixels>) -> Self {
        Self::Below {
            bounds,
            end: false,
            gap: 6.,
        }
    }

    pub fn below_end(bounds: Bounds<Pixels>) -> Self {
        Self::Below {
            bounds,
            end: true,
            gap: 6.,
        }
    }

    /// Without the distance to the element below which it opens.
    pub fn touching(mut self) -> Self {
        if let Self::Below { gap, .. } = &mut self {
            *gap = 0.;
        }
        self
    }

    /// Upper left corner for something of this size, kept inside the window.
    pub(crate) fn place(self, size: Size<Pixels>, window: &Window) -> Point<Pixels> {
        let unit = |pixels: f32| upx(pixels, window);
        self.place_in(size, window.viewport_size(), &unit)
    }

    fn place_in(
        self,
        size: Size<Pixels>,
        view: Size<Pixels>,
        unit: &dyn Fn(f32) -> Pixels,
    ) -> Point<Pixels> {
        // One of two places along an axis: the preferred one if it fits, else the roomier one.
        let flip = |first: Pixels, second: Pixels, length: Pixels, limit: Pixels| {
            if first >= px(0.) && first + length <= limit {
                return first;
            }
            if second >= px(0.) && second + length <= limit {
                return second;
            }
            first.min(limit - length).max(px(0.))
        };
        let shift = |at: Pixels, length: Pixels, limit: Pixels| at.min(limit - length).max(px(0.));
        match self {
            Self::Point(at) => point(
                flip(
                    at.x + unit(2.),
                    at.x - size.width - unit(2.),
                    size.width,
                    view.width,
                ),
                shift(at.y, size.height, view.height),
            ),
            Self::Below { bounds, end, gap } => {
                let x = if end {
                    bounds.right() - size.width
                } else {
                    bounds.left()
                };
                point(
                    shift(x, size.width, view.width),
                    flip(
                        bounds.bottom() + unit(gap),
                        bounds.top() - size.height - unit(gap),
                        size.height,
                        view.height,
                    ),
                )
            }
            Self::Above { bounds, gap } => point(
                shift(bounds.center().x - size.width / 2., size.width, view.width),
                flip(
                    bounds.top() - size.height - unit(gap),
                    bounds.bottom() + unit(gap),
                    size.height,
                    view.height,
                ),
            ),
            Self::Beside { bounds } => point(
                flip(
                    bounds.right(),
                    bounds.left() - size.width,
                    size.width,
                    view.width,
                ),
                // Its first entry stands beside the entry it belongs to.
                shift(bounds.top() - unit(4.), size.height, view.height),
            ),
        }
    }
}

/// Remembers where an element was drawn, for example to open a menu below it.
#[derive(Clone, Default)]
pub struct Probe(Rc<Cell<Bounds<Pixels>>>);

impl Probe {
    /// A probe that lasts as long as the element with this id is drawn.
    pub fn new(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        window
            .use_keyed_state((id.into(), "probe"), cx, |_, _| Self::default())
            .read(cx)
            .clone()
    }

    /// The bounds of the last frame, in window coordinates.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.0.get()
    }

    /// Put this into the element; the element must be `relative`.
    pub fn element(&self) -> Canvas<()> {
        let cell = self.0.clone();
        canvas(move |bounds, _, _| cell.set(bounds), |_, (), _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    /// Like [`Probe::element`], and draws another frame when the size changes.
    pub fn watch(&self) -> Canvas<()> {
        let cell = self.0.clone();
        canvas(
            move |bounds, window, _| {
                let before = cell.replace(bounds).size;
                let off = |a: Pixels, b: Pixels| (a - b).abs() > px(0.5);
                if off(before.width, bounds.size.width) || off(before.height, bounds.size.height) {
                    window.request_animation_frame();
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    #[test]
    fn menus_stay_inside_the_window() {
        let view = size(px(1000.), px(800.));
        let menu = size(px(220.), px(300.));
        let place = |anchor: Anchor| anchor.place_in(menu, view, &|pixels| px(pixels));
        assert_eq!(
            place(Anchor::Point(point(px(100.), px(100.)))),
            point(px(102.), px(100.))
        );
        // No room on the right: opens to the left; no room below: moves up.
        assert_eq!(
            place(Anchor::Point(point(px(900.), px(700.)))),
            point(px(678.), px(500.))
        );
        let button = Bounds::new(point(px(900.), px(10.)), size(px(32.), px(32.)));
        assert_eq!(place(Anchor::below_end(button)), point(px(712.), px(48.)));
        let low = Bounds::new(point(px(10.), px(700.)), size(px(32.), px(32.)));
        assert_eq!(place(Anchor::below(low)), point(px(10.), px(394.)));
        assert_eq!(
            place(Anchor::Beside { bounds: button }),
            point(px(680.), px(6.))
        );
    }
}
