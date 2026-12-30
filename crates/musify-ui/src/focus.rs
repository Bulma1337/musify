//! Scrolls what gets the keyboard focus into view, as browsers do.
//!
//! The outline of the focused control reports its place while it is laid out; the scroll area around
//! it takes the report right after its content and moves. Each area looks only at reports from
//! inside, and passes them on to the one around it.

use std::cell::{Cell, RefCell};

use gpui::prelude::*;
use gpui::{Bounds, FocusHandle, Pixels, WeakFocusHandle, canvas, point, px};

thread_local! {
    /// Where the control is that has just got the focus, in window coordinates.
    static REPORT: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    /// The control last reported: once is enough, or nobody could scroll away from it.
    static LAST: RefCell<Option<WeakFocusHandle>> = const { RefCell::new(None) };
}

/// Fills the focused control (or its outline) and reports its place once.
pub(crate) fn focus_marker(focus: &FocusHandle) -> impl IntoElement + use<> {
    let focus = focus.downgrade();
    canvas(
        move |bounds, _, _| {
            LAST.with_borrow_mut(|last| {
                if last.as_ref() != Some(&focus) {
                    *last = Some(focus);
                    REPORT.set(Some(bounds));
                }
            });
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// The pointer took over: the same control may be reported again later.
pub(crate) fn forget_focus(focus: &FocusHandle) {
    LAST.with_borrow_mut(|last| {
        if last.as_ref() == Some(&focus.downgrade()) {
            *last = None;
        }
    });
}

/// Puts aside what was reported outside, before the content of a scroll area.
pub(crate) fn begin() -> Option<Bounds<Pixels>> {
    REPORT.take()
}

/// After the content: how far the area has to scroll down to show what was reported inside.
pub(crate) fn end(outside: Option<Bounds<Pixels>>, viewport: Bounds<Pixels>) -> Option<f32> {
    let Some(inside) = REPORT.take() else {
        REPORT.set(outside);
        return None;
    };
    let way = distance(
        (inside.top() - viewport.top()) / px(1.),
        (inside.bottom() - viewport.top()) / px(1.),
        viewport.size.height / px(1.),
    );
    REPORT.set(Some(inside - point(px(0.), px(way))));
    (way != 0.).then_some(way)
}

/// To the closer edge when a part shows, to the middle when nothing does.
fn distance(top: f32, bottom: f32, height: f32) -> f32 {
    let hidden = bottom <= 0. || top >= height;
    let fits = bottom - top <= height;
    if (top >= 0. && bottom <= height) || (!fits && !hidden) {
        0.
    } else if !fits {
        top
    } else if hidden {
        f32::midpoint(top, bottom) - height / 2.
    } else if top < 0. {
        top
    } else {
        bottom - height
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    #[test]
    fn stays_when_everything_shows() {
        close(distance(0., 40., 500.), 0.);
        close(distance(460., 500., 500.), 0.);
        // Higher than the area and filling it.
        close(distance(-20., 600., 500.), 0.);
    }

    #[test]
    fn goes_to_the_closer_edge_or_the_middle() {
        close(distance(-10., 30., 500.), -10.);
        close(distance(480., 520., 500.), 20.);
        // Below: its middle at 720 comes to 250.
        close(distance(700., 740., 500.), 470.);
        close(distance(-240., -200., 500.), -470.);
        close(distance(900., 1600., 500.), 900.);
    }

    #[test]
    fn an_area_only_answers_for_its_content() {
        let at = |y: f32| Bounds::new(point(px(0.), px(y)), gpui::size(px(10.), px(40.)));
        let view = Bounds::new(point(px(0.), px(100.)), gpui::size(px(10.), px(500.)));
        // Reported before the area: left for the one around it.
        REPORT.set(Some(at(2000.)));
        let outside = begin();
        assert_eq!(end(outside, view), None);
        assert_eq!(REPORT.take(), Some(at(2000.)));
        // Reported inside: handled, and passed on with the new place.
        let outside = begin();
        REPORT.set(Some(at(590.)));
        assert_eq!(end(outside, view), Some(30.));
        assert_eq!(REPORT.take(), Some(at(560.)));
    }
}
