//! The heart of the favorite buttons.

use std::time::Instant;

use gpui::prelude::*;
use gpui::{App, ElementId, Window, div};
use musify_ui::motion::{bezier, ease_out};
use musify_ui::*;

const POP_MS: f32 = 420.;
const RING_MS: f32 = 460.;

/// Filled when on, with a short pop and a ring when it turns on. In the color of the text around it.
#[derive(IntoElement)]
pub struct HeartIcon {
    id: ElementId,
    filled: bool,
    size: f32,
    scale: f32,
}

impl HeartIcon {
    /// `id` must differ for each thing that can be a favorite, or the heart pops when another one is
    /// shown.
    pub fn new(id: impl Into<ElementId>, filled: bool, size: f32) -> Self {
        Self {
            id: id.into(),
            filled,
            size,
            scale: 1.,
        }
    }

    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }
}

/// `heart-pop`: 1 → 0.7 → 1.25 → 1, with an overshooting curve on each part.
fn pop(t: f32) -> f32 {
    let part = |from: f32, to: f32, t: f32| from + (to - from) * bezier(0.3, 1.4, 0.5, 1., t);
    match t {
        t if t < 0.25 => part(1., 0.7, t / 0.25),
        t if t < 0.6 => part(0.7, 1.25, (t - 0.25) / 0.35),
        t if t < 1. => part(1.25, 1., (t - 0.6) / 0.4),
        _ => 1.,
    }
}

struct Beat {
    filled: bool,
    since: Option<Instant>,
}

impl RenderOnce for HeartIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let filled = self.filled;
        let beat = window.use_keyed_state((self.id, "beat"), cx, |_, _| Beat {
            filled,
            since: None,
        });
        let still = cx.reduce_motion();
        let elapsed = beat.update(cx, |beat, _| {
            if beat.filled != filled {
                beat.filled = filled;
                beat.since = (filled && !still).then(Instant::now);
            }
            let elapsed = beat
                .since
                .map(|since| since.elapsed().as_secs_f32() * 1000.);
            if elapsed.is_some_and(|ms| ms >= RING_MS) {
                beat.since = None;
                return None;
            }
            elapsed
        });
        if elapsed.is_some() {
            window.request_animation_frame();
        }
        let ring = elapsed.map(|ms| {
            let t = ease_out(ms / RING_MS);
            let size = self.size * 1.9 * (0.35 + 0.8 * t);
            div()
                .absolute()
                .top(u((self.size - size) / 2.))
                .left(u((self.size - size) / 2.))
                .size(u(size))
                .rounded_full()
                .border_2()
                .border_color(cx.accent().base.opacity(0.9 * (1. - t)))
        });
        let scale = self.scale * elapsed.map_or(1., |ms| pop(ms / POP_MS));
        div()
            .relative()
            .flex_none()
            .size(u(self.size))
            .child(
                icon(Icon::Heart)
                    .size(self.size)
                    .filled(filled)
                    .scale(scale),
            )
            .children(ring)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heart_shrinks_grows_and_settles() {
        assert_eq!(pop(0.), 1.);
        assert!((pop(0.25) - 0.7).abs() < 0.001);
        assert!((pop(0.6) - 1.25).abs() < 0.001);
        assert_eq!(pop(1.), 1.);
    }
}
