//! Transitions and entrance animations with the timings of the design. Everything is instant when
//! Windows asks for reduced motion.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    Animation, AnimationExt as _, App, Div, ElementId, Entity, FocusHandle, MouseButton, Stateful,
    Task, Window, div,
};

use crate::focus::{focus_marker, forget_focus};
use crate::theme::{ThemeExt as _, u};

/// Duration of hover and press transitions.
pub const QUICK: u64 = 150;

/// `cubic-bezier(x1, y1, x2, y2)` of CSS at the time `t` (0…1).
pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0. || t >= 1. {
        return t.clamp(0., 1.);
    }
    let axis = |a: f32, b: f32, s: f32| {
        let r = 1. - s;
        3. * r * r * s * a + 3. * r * s * s * b + s * s * s
    };
    // The curve's parameter for this time; x grows with it, so halving finds it.
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 {
        let middle = (low + high) / 2.;
        if axis(x1, x2, middle) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    axis(y1, y2, (low + high) / 2.)
}

/// Tailwind's default easing of transitions.
pub fn ease(t: f32) -> f32 {
    bezier(0.4, 0., 0.2, 1., t)
}

/// `ease-out` of CSS.
pub fn ease_out(t: f32) -> f32 {
    bezier(0., 0., 0.58, 1., t)
}

struct Moving {
    from: f32,
    to: f32,
    started: Option<Instant>,
}

/// A value that glides to `target` over `ms` whenever it changes. The first value is there at once.
pub fn transition_to(
    key: impl Into<ElementId>,
    target: f32,
    ms: u64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let state = window.use_keyed_state(key, cx, |_, _| Moving {
        from: target,
        to: target,
        started: None,
    });
    if cx.reduce_motion() || ms == 0 {
        return target;
    }
    let (value, moving) = state.update(cx, |state, _| {
        let now = Instant::now();
        let current = |state: &Moving| match state.started {
            Some(started) => {
                let t = (now - started).as_secs_f32() * 1000. / ms as f32;
                (
                    state.from + (state.to - state.from) * ease(t.min(1.)),
                    t < 1.,
                )
            }
            None => (state.to, false),
        };
        if state.to != target {
            state.from = current(state).0;
            state.to = target;
            state.started = Some(now);
        }
        let (value, moving) = current(state);
        if !moving {
            state.started = None;
        }
        (value, moving)
    });
    if moving {
        window.request_animation_frame();
    }
    value
}

/// 0 → 1 while `on`, and back.
pub fn transition(
    key: impl Into<ElementId>,
    on: bool,
    ms: u64,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    transition_to(key, if on { 1. } else { 0. }, ms, window, cx)
}

/// Draws the current view again after `pause`, for things that move slowly: far cheaper than a frame
/// of the screen each. Call it in every render while the movement goes on.
pub fn redraw_in(key: impl Into<ElementId>, pause: Duration, window: &mut Window, cx: &mut App) {
    let view = window.current_view();
    let waiting = window.use_keyed_state(key, cx, |_, _| None::<Task<()>>);
    if waiting.read(cx).is_some() {
        return;
    }
    let state = waiting.downgrade();
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(pause).await;
        cx.update(|cx| {
            let _ = state.update(cx, |state, _| state.take());
            cx.notify(view);
        });
    });
    waiting.update(cx, |waiting, _| *waiting = Some(task));
}

struct Pointer {
    hovered: bool,
    pressed: bool,
    focus: FocusHandle,
}

/// Hover, press and keyboard focus of one control, with the progress of their transitions.
///
/// ```ignore
/// let state = Interaction::new(id.clone(), window, cx);
/// state.track(div().id(id)).bg(mix(surface(), highlight(), state.hover)).children(state.ring(6.))
/// ```
pub struct Interaction {
    state: Entity<Pointer>,
    /// 0…1
    pub hover: f32,
    /// 0…1
    pub press: f32,
    pub hovered: bool,
    pub focused: bool,
    /// Keyboard focus is here or on a control inside, which must not disappear then.
    pub focus_within: bool,
    focus: FocusHandle,
}

impl Interaction {
    pub fn new(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        Self::with_duration(id, QUICK, window, cx)
    }

    pub fn with_duration(
        id: impl Into<ElementId>,
        ms: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let id: ElementId = id.into();
        let state = window.use_keyed_state((id.clone(), "pointer"), cx, |_, cx| Pointer {
            hovered: false,
            pressed: false,
            // The element's own `tab_index` does not count for a handle from outside.
            focus: cx.focus_handle().tab_index(0).tab_stop(true),
        });
        let (hovered, pressed, focus) = {
            let state = state.read(cx);
            (state.hovered, state.pressed, state.focus.clone())
        };
        let keyboard = window.last_input_was_keyboard();
        let focused = keyboard && focus.is_focused(window);
        if !focused {
            forget_focus(&focus);
        }
        Self {
            hover: transition((id.clone(), "hover"), hovered, ms, window, cx),
            press: transition((id, "press"), pressed, ms, window, cx),
            hovered,
            focused,
            focus_within: keyboard && focus.contains_focused(window, cx),
            state,
            focus,
        }
    }

    /// Scale of a control that grows on hover and shrinks while pressed.
    pub fn scale(&self, hover: f32, press: f32) -> f32 {
        let hovered = 1. + (hover - 1.) * self.hover;
        hovered + (press - hovered) * self.press
    }

    /// Follows the pointer only (no keyboard focus).
    pub fn track_pointer(&self, element: Stateful<Div>) -> Stateful<Div> {
        let set = |change: fn(&mut Pointer, bool), value: bool| {
            let state = self.state.clone();
            move |cx: &mut App| {
                state.update(cx, |state, cx| {
                    change(state, value);
                    cx.notify();
                });
            }
        };
        let hover = self.state.clone();
        let down = set(|state, on| state.pressed = on, true);
        let up = set(|state, on| state.pressed = on, false);
        let up_out = set(|state, on| state.pressed = on, false);
        element
            .on_hover(move |&hovered, _, cx| {
                hover.update(cx, |state, cx| {
                    state.hovered = hovered;
                    cx.notify();
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| down(cx))
            .on_mouse_up(MouseButton::Left, move |_, _, cx| up(cx))
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| up_out(cx))
    }

    /// Follows the pointer and makes the element reachable with Tab.
    pub fn track(&self, element: Stateful<Div>) -> Stateful<Div> {
        self.track_pointer(element).track_focus(&self.focus)
    }

    /// The outline of keyboard focus around an element with this corner radius. The element must be
    /// `relative` and must not clip.
    pub fn ring(&self, radius: f32, cx: &App) -> Option<Div> {
        self.focused.then(|| {
            div()
                .absolute()
                .top(u(-4.))
                .bottom(u(-4.))
                .left(u(-4.))
                .right(u(-4.))
                .rounded(u(radius + 4.))
                .border_2()
                .border_color(cx.accent().base)
                .child(focus_marker(&self.focus))
        })
    }
}

/// `fade-in`: 180 ms from 6 px below. Restarts with a new key.
pub fn fade_in(key: impl Into<ElementId>, element: Div) -> impl IntoElement {
    element.relative().with_animation(
        key,
        Animation::new(Duration::from_millis(180)).with_easing(ease_out),
        |element, t| element.opacity(t).top(u(6. * (1. - t))),
    )
}

/// `panel-in`: 200 ms from 16 px to the right.
pub fn panel_in(key: impl Into<ElementId>, element: Div) -> impl IntoElement {
    element.relative().with_animation(
        key,
        Animation::new(Duration::from_millis(200)).with_easing(|t| bezier(0.2, 0.8, 0.2, 1., t)),
        |element, t| element.opacity(t).left(u(16. * (1. - t))),
    )
}

/// `pop-in`: 160 ms (menus, dialogs). GPUI cannot scale, so it only fades.
pub fn pop_in(key: impl Into<ElementId>, element: Div) -> impl IntoElement {
    element.with_animation(
        key,
        Animation::new(Duration::from_millis(160)).with_easing(ease_out),
        |element, t| element.opacity(t),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_like_css() {
        // Values of a browser's cubic-bezier.
        assert!((ease(0.5) - 0.7756).abs() < 0.001);
        assert!((ease_out(0.5) - 0.6846).abs() < 0.001);
        assert_eq!(ease(0.), 0.);
        assert_eq!(ease(1.), 1.);
        // Overshoots (heart-pop).
        assert!(bezier(0.3, 1.4, 0.5, 1., 0.5) > 1.);
    }
}
