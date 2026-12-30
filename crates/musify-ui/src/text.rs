//! Text sizes, weights and the one-line text that moves when it does not fit.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ElementId, FontFeatures, FontWeight, Hsla, Pixels, SharedString, TextRun,
    Window, canvas, div, font, linear_color_stop, linear_gradient, px, relative,
};

use crate::theme::{self, u, upx};

/// The type scale. Every size sets its line height too, except [`TypeExt::font_px`].
pub trait TypeExt: Styled + Sized {
    /// 12/16
    fn type_xs(self) -> Self {
        self.type_px(12., 16.)
    }
    /// 14/20
    fn type_sm(self) -> Self {
        self.type_px(14., 20.)
    }
    /// 16/24
    fn type_base(self) -> Self {
        self.type_px(16., 24.)
    }
    /// 18/28
    fn type_lg(self) -> Self {
        self.type_px(18., 28.)
    }
    /// 20/28
    fn type_xl(self) -> Self {
        self.type_px(20., 28.)
    }
    /// 24/32
    fn type_2xl(self) -> Self {
        self.type_px(24., 32.)
    }
    /// 30/36
    fn type_3xl(self) -> Self {
        self.type_px(30., 36.)
    }
    /// 36/40
    fn type_4xl(self) -> Self {
        self.type_px(36., 40.)
    }
    /// Size and line height in design pixels.
    fn type_px(self, size: f32, line: f32) -> Self {
        // Relative, so that a child with another size keeps the proportion, as in CSS.
        self.text_size(u(size)).line_height(relative(line / size))
    }
    /// Only the size (`text-[13px]`); the line height factor stays the inherited one (1.5).
    fn font_px(self, size: f32) -> Self {
        self.text_size(u(size))
    }
    /// Line height in design pixels (`leading-4`).
    fn leading(self, line: f32) -> Self {
        self.line_height(u(line))
    }
    fn medium(self) -> Self {
        self.font_weight(FontWeight::MEDIUM)
    }
    fn semibold(self) -> Self {
        self.font_weight(FontWeight::SEMIBOLD)
    }
    fn bold(self) -> Self {
        self.font_weight(FontWeight::BOLD)
    }
    fn extrabold(self) -> Self {
        self.font_weight(FontWeight::EXTRA_BOLD)
    }
    fn heavy(self) -> Self {
        self.font_weight(FontWeight::BLACK)
    }
    /// `tracking-tight` (headings); only bold, extrabold and black exist.
    fn tight(self) -> Self {
        self.font_family("Figtree Tight")
    }
    /// `tracking-wide`; only bold exists.
    fn wide(self) -> Self {
        self.font_family("Figtree Loose")
    }
    /// `tracking-wider`; only bold exists.
    fn wider(self) -> Self {
        self.font_family("Figtree Looser")
    }
    /// `tracking-[0.14em]`; only bold exists.
    fn widest(self) -> Self {
        self.font_family("Figtree Loosest")
    }
    /// `tabular-nums`: all digits equally wide.
    fn tabular(self) -> Self {
        static TABULAR: LazyLock<FontFeatures> =
            LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
        self.font_features(TABULAR.clone())
    }
    /// Centers children on both axes.
    fn center(self) -> Self {
        self.flex().items_center().justify_center()
    }
}

impl<T: Styled> TypeExt for T {}

/// Width of one line of this text in the regular weight, in design pixels.
pub fn text_px(text: &str, font_size: f32, window: &Window) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let line: SharedString = text.replace(['\n', '\r'], " ").into();
    let run = TextRun {
        len: line.len(),
        font: font(theme::FONT),
        color: theme::text(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let size = upx(font_size, window);
    let shaped = window.text_system().shape_line(line, size, &[run], None);
    shaped.width / upx(1., window)
}

/// Design pixels per second while the text moves.
const SPEED: f32 = 30.;
/// Width of the soft right edge, and the gap at the end so the last letter stops clear of it.
const END_GAP: f32 = 24.;
const LEFT_FADE: f32 = 20.;

/// One line of text that slowly moves to its end and back when it does not fit (no ellipsis).
/// Text that fits stays still. The text style comes from the element around it.
#[derive(IntoElement)]
pub struct Marquee {
    id: ElementId,
    child: AnyElement,
    background: Hsla,
}

impl Marquee {
    /// `background` is the color behind the text; the soft edges fade into it.
    pub fn new(id: impl Into<ElementId>, background: Hsla, child: impl IntoElement) -> Self {
        Self {
            id: id.into(),
            child: child.into_any_element(),
            background,
        }
    }
}

#[derive(Default)]
struct MarqueeState {
    outer: Rc<Cell<Pixels>>,
    inner: Rc<Cell<Pixels>>,
    /// Start of the cycle, and the overflow it was started for.
    started: Option<(Instant, f32)>,
}

/// Position (0…1 of the way) and left fade (0…1) at a point of the cycle (0…1).
fn marquee_at(t: f32) -> (f32, f32) {
    // ease-in-out between the keyframes at 17 %, 50 %, 67 % and 100 %.
    let ease = |t: f32| crate::motion::bezier(0.42, 0., 0.58, 1., t);
    let position = if t < 0.17 {
        0.
    } else if t < 0.5 {
        ease((t - 0.17) / 0.33)
    } else if t < 0.67 {
        1.
    } else {
        1. - ease((t - 0.67) / 0.33)
    };
    let fade = if t < 0.17 {
        0.
    } else if t < 0.23 {
        (t - 0.17) / 0.06
    } else if t < 0.94 {
        1.
    } else {
        1. - (t - 0.94) / 0.06
    };
    (position, fade)
}

impl RenderOnce for Marquee {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id, cx, |_, _| MarqueeState::default());
        let scale = upx(1., window) / px(1.);
        let reduce_motion = cx.reduce_motion();
        let (outer, inner, moving, position, fade, pause) = state.update(cx, |state, _| {
            let overflow = ((state.inner.get() - state.outer.get()) / px(1.) / scale).max(0.);
            let moving = overflow > 1.;
            let (mut position, mut fade, mut pause) = (0., 0., None);
            if moving && !reduce_motion {
                let distance = overflow + END_GAP;
                // Moving takes a third of the cycle each way; the rest are pauses at both ends.
                let cycle = (distance / SPEED * 3.).max(6.);
                let started = match state.started {
                    Some((started, for_overflow)) if (for_overflow - overflow).abs() < 1. => {
                        started
                    }
                    _ => {
                        let now = Instant::now();
                        state.started = Some((now, overflow));
                        now
                    }
                };
                let t = (started.elapsed().as_secs_f32() / cycle).fract();
                let (way, soft) = marquee_at(t);
                position = way * distance;
                fade = soft;
                // Nothing moves during the pauses: no frames then.
                pause = Some(if t < 0.17 {
                    Duration::from_secs_f32((0.17 - t) * cycle)
                } else if (0.5..0.67).contains(&t) {
                    Duration::from_secs_f32((0.67 - t) * cycle)
                } else {
                    Duration::ZERO
                });
            } else {
                state.started = None;
            }
            (
                state.outer.clone(),
                state.inner.clone(),
                moving,
                position,
                fade,
                pause,
            )
        });
        match pause {
            Some(Duration::ZERO) => window.request_animation_frame(),
            Some(pause) => {
                let state = state.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(pause).await;
                    state.update(cx, |_, cx| cx.notify()).ok();
                })
                .detach();
            }
            None => {}
        }

        let clear = self.background.opacity(0.);
        let edge = |angle: f32, strength: f32| {
            linear_gradient(
                angle,
                linear_color_stop(self.background.opacity(strength), 0.),
                linear_color_stop(clear, 1.),
            )
        };
        // Measures in prepaint; a changed width shows in the next frame.
        let measure = |cell: Rc<Cell<Pixels>>| {
            canvas(
                move |bounds, window, _| {
                    if (cell.replace(bounds.size.width) - bounds.size.width).abs() > px(0.5) {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full()
        };
        div()
            .relative()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .child(measure(outer))
            .child(
                div().flex().child(
                    div()
                        .relative()
                        .flex_none()
                        .left(u(-position))
                        .child(measure(inner))
                        .child(self.child),
                ),
            )
            .when(moving, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(u(END_GAP))
                        .bg(edge(270., 1.)),
                )
            })
            .when(moving && fade > 0., |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(u(LEFT_FADE))
                        .bg(edge(90., fade)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marquee_rests_at_both_ends() {
        assert_eq!(marquee_at(0.1), (0., 0.));
        assert_eq!(marquee_at(0.6).0, 1.);
        assert!((marquee_at(0.335).0 - 0.5).abs() < 0.01);
        assert!(marquee_at(0.999).0 < 0.01);
        assert_eq!(marquee_at(0.5).1, 1.);
    }
}
