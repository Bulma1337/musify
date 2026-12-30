//! The clock of the story: entrance animations, count-ups and the change between two slides.
//!
//! Everything is a function of the seconds since a slide appeared, so a slide can be drawn at any
//! moment (and at its end at once when Windows asks for reduced motion).

use gpui::Div;
use gpui::prelude::*;
use musify_ui::*;

/// Fade and slide of the old and the new slide, each.
pub(super) const SWITCH: f32 = 0.25;
/// After this long nothing inside a slide moves any more.
pub(super) const ANIMATED: f32 = 2.6;
/// A time at which every animation is over.
pub(super) const SETTLED: f32 = 1000.;

/// The easing of every entrance.
pub(super) fn ease(t: f32) -> f32 {
    motion::bezier(0.22, 1., 0.36, 1., t)
}

/// How far (eased, 0…1) an animation is that starts after `delay` and takes `duration` seconds.
pub(super) fn eased(t: f32, delay: f32, duration: f32) -> f32 {
    ease(((t - delay) / duration).clamp(0., 1.))
}

/// When the `index`th child of a staggered list starts, counted from the start of the list.
pub(super) fn stagger(index: usize) -> f32 {
    0.12 + 0.09 * index as f32
}

/// Fades an element in from 18 px below.
pub(super) fn rise(t: f32, delay: f32, element: Div) -> Div {
    let p = eased(t, delay, 0.55);
    element.relative().top(u(18. * (1. - p))).opacity(p)
}

/// Hands out the start times of the children of a slide, top to bottom.
pub(super) struct Steps {
    pub t: f32,
    next: usize,
}

impl Steps {
    pub fn new(t: f32) -> Self {
        Self { t, next: 0 }
    }

    /// The delay of the next child.
    pub fn delay(&mut self) -> f32 {
        let delay = stagger(self.next);
        self.next += 1;
        delay
    }

    /// The next child, animated.
    pub fn rise(&mut self, element: Div) -> Div {
        let delay = self.delay();
        rise(self.t, delay, element)
    }
}

/// The number shown `t` seconds into counting up to `target`.
pub(super) fn count_up(target: u64, t: f32, duration: f32) -> u64 {
    if t >= duration {
        return target;
    }
    (target as f64 * f64::from(eased(t, 0., duration))).round() as u64
}

/// The spring of the peak marker (stiffness 300, damping 18, mass 1), from 0 to 1.
pub(super) fn spring(t: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    let half_damping = 9.0_f32;
    let speed = (300.0_f32 - half_damping * half_damping).sqrt();
    let wave = (speed * t).cos() + half_damping / speed * (speed * t).sin();
    1. - (-half_damping * t).exp() * wave
}

/// What the stage draws `elapsed` seconds after the slide was changed.
#[derive(Debug, PartialEq)]
pub(super) struct Frame {
    /// Still the slide that leaves.
    pub leaving: bool,
    /// Seconds since the drawn slide appeared.
    pub t: f32,
    pub opacity: f32,
    /// Sideways offset in pixels.
    pub x: f32,
}

/// The old slide leaves to the left first, then the new one comes from the right. `from_old` is
/// false for the very first slide, which has nothing to wait for.
pub(super) fn frame(elapsed: f32, from_old: bool) -> Frame {
    let in_out = |p: f32| motion::bezier(0.42, 0., 0.58, 1., p.clamp(0., 1.));
    if from_old && elapsed < SWITCH {
        let p = in_out(elapsed / SWITCH);
        return Frame {
            leaving: true,
            t: SETTLED,
            opacity: 1. - p,
            x: -24. * p,
        };
    }
    let t = elapsed - if from_old { SWITCH } else { 0. };
    let p = in_out(t / SWITCH);
    Frame {
        leaving: false,
        t,
        opacity: p,
        x: 24. * (1. - p),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counting_ends_at_the_target() {
        assert_eq!(count_up(1234, 0., 1.6), 0);
        assert_eq!(count_up(1234, 1.6, 1.6), 1234);
        assert_eq!(count_up(1234, SETTLED, 1.2), 1234);
        assert!(count_up(1234, 0.4, 1.6) > 600);
    }

    #[test]
    fn the_spring_overshoots_and_settles() {
        assert_eq!(spring(0.), 0.);
        assert!(spring(0.2) > 1.);
        assert!((spring(2.) - 1.).abs() < 0.001);
    }

    #[test]
    fn the_new_slide_waits_for_the_old_one() {
        assert!(frame(0.1, true).leaving);
        let entering = frame(SWITCH, true);
        assert!(!entering.leaving);
        assert_eq!((entering.opacity, entering.x), (0., 24.));
        assert!(!frame(0., false).leaving);
        let done = frame(1., true);
        assert_eq!((done.opacity, done.x), (1., 0.));
    }
}
