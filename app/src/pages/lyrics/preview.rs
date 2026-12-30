//! The current lines of the lyrics in the side panel.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, Div, Hsla, Role, SharedString, Window, div, linear_color_stop,
    linear_gradient, px,
};
use musify_core::color::{darken, mix_hex};
use musify_core::i18n::t;
use musify_core::lyrics::Resolved;
use musify_core::lyrics::clock::{
    PREVIEW_INTERVAL_MS, active_line_index, lyric_time_ms, preview_lines, preview_shift,
};
use musify_core::lyrics::timing::lyrics_offset;
use musify_core::model::LyricLine;
use musify_ui::motion::ease_out;
use musify_ui::*;

use super::line::{Measured, Tween, measure};
use crate::state::lyrics::{LyricsClock, is_running, lyrics};
use crate::state::{self, AppState as _, Route, track_color};

/// Height of the window over the lines; the card never grows or shrinks.
const VIEWPORT: f32 = 144.;
/// Where that window starts inside the card: padding, heading and gap.
const VIEWPORT_TOP: f32 = 16. + 21. + 12.;
const CARD_HEIGHT: f32 = VIEWPORT_TOP + VIEWPORT + 16.;
/// The lower part of the window in which the lines fade out.
const FADE: f32 = VIEWPORT * 0.28;
/// Parts of the fade beside each other, because the background changes from left to right too.
const STRIPS: usize = 8;
const GLIDE_MS: f32 = 500.;

/// Where a point of the card lies on its 160° background gradient (0…1), as CSS draws it.
fn gradient_at(x: f32, y: f32, width: f32, height: f32) -> f32 {
    let (sin, cos) = 160_f32.to_radians().sin_cos();
    let length = (width * sin).abs() + (height * cos).abs();
    let along = (x - width / 2.) * sin - (y - height / 2.) * cos;
    (0.5 + along / length).clamp(0., 1.)
}

/// The fading lower edge: text cannot be masked, so the background is laid over it.
fn fade(color: Option<u32>, hovered: bool, width: f32) -> Div {
    let at = |x: f32, y: f32| -> Hsla {
        let lit = if hovered { 0.05 } else { 0. };
        match color {
            Some(color) => {
                let share = f64::from(gradient_at(x, y, width, CARD_HEIGHT));
                let under = mix_hex(color, darken(color, 0.6), share);
                theme::hex(mix_hex(under, 0xff_ff_ff, lit))
            }
            None => mix(theme::highlight(), theme::text(), lit as f32),
        }
    };
    let bottom = VIEWPORT_TOP + VIEWPORT;
    let strips = (0..STRIPS).map(|i| {
        let x = 16. + (i as f32 + 0.5) / STRIPS as f32 * (width - 32.);
        div().flex_1().h_full().bg(linear_gradient(
            180.,
            linear_color_stop(at(x, bottom - FADE).opacity(0.), 0.),
            linear_color_stop(at(x, bottom), 1.),
        ))
    });
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(u(FADE))
        .flex()
        .children(strips)
}

/// Nothing without lyrics.
pub struct LyricsPreview {
    clock: LyricsClock,
    /// The lines without spacers, and the lyrics they were taken from.
    lines: Option<(Arc<Resolved>, Arc<[LyricLine]>)>,
    measured: Measured,
    /// How far the lines are moved up, in design pixels.
    shift: Option<Tween>,
    /// Changes with the lyrics (for element ids).
    generation: usize,
}

impl LyricsPreview {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        state::follow_progress(cx);
        Self {
            clock: LyricsClock::default(),
            lines: None,
            measured: Measured::default(),
            shift: None,
            generation: 0,
        }
    }

    fn lines(&mut self, found: &Arc<Resolved>) -> Option<Arc<[LyricLine]>> {
        if let Some((from, lines)) = &self.lines
            && Arc::ptr_eq(from, found)
        {
            return Some(lines.clone());
        }
        let lyrics = found.lyrics.as_ref()?;
        let lines: Arc<[LyricLine]> = preview_lines(lyrics).into();
        self.lines = Some((found.clone(), lines.clone()));
        self.measured.borrow_mut().clear();
        self.shift = None;
        self.generation += 1;
        Some(lines)
    }

    /// Moves the active line to the top; returns how far the lines are up now.
    fn shift(&mut self, active: usize, count: usize, window: &mut Window, cx: &gpui::App) -> f32 {
        let zoom = upx(1., window) / px(1.);
        let target = {
            let measured = self.measured.borrow();
            let line = measured.get(active);
            match (measured.last(), line) {
                (Some(last), Some(line)) if measured.len() == count => {
                    let height = (last.0 + last.1) / zoom;
                    Some(preview_shift(line.0 / zoom, height, VIEWPORT))
                }
                _ => None,
            }
        };
        if let Some(target) = target {
            match self.shift {
                Some(glide) if (glide.target() - target).abs() <= 0.5 => {}
                Some(glide) if !cx.reduce_motion() => {
                    self.shift = Some(Tween::new(glide.now(ease_out).0, target, GLIDE_MS));
                }
                // The first place is there at once.
                _ => self.shift = Some(Tween::new(target, target, 1.)),
            }
        }
        let Some(glide) = self.shift else {
            return 0.;
        };
        let (value, moving) = glide.now(ease_out);
        if moving {
            window.request_animation_frame();
        }
        value
    }

    fn card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The full view shows the same text.
        if matches!(cx.route(), Route::Lyrics) {
            return None;
        }
        let track = cx.player().track().cloned()?;
        let found = lyrics(&track, cx).data?;
        let lines = self.lines(&found)?;
        let lyrics = found.lyrics.as_ref()?;

        let offset = lyrics_offset(&cx.services().persist, &track.id);
        let time = lyric_time_ms(self.clock.position_ms(cx), lyrics, offset);
        let synced = lyrics.synced;
        let active = active_line_index(&lines, time).filter(|_| synced);
        if synced && is_running(cx) {
            let pause = Duration::from_millis(PREVIEW_INTERVAL_MS);
            redraw_in("lyrics-preview-tick", pause, window, cx);
        }
        let shift = self.shift(active.unwrap_or(0), lines.len(), window, cx);

        let mut rows = Vec::with_capacity(lines.len());
        for (index, line) in lines.iter().enumerate() {
            let lit = active == Some(index) || !synced;
            let alpha = if lit { 1. } else { 0.55 };
            let key = self.generation * 10_000 + index;
            let alpha = transition_to(("preview-tone", key), alpha, 300, window, cx);
            rows.push(
                div()
                    .text_color(theme::white(alpha))
                    .child(line.text.clone()),
            );
        }
        let color = track_color(&track, cx);
        let state = Interaction::new("lyrics-preview", window, cx);
        let width = cx.layout().right_width as f32 - 32.;

        let viewport = div()
            .relative()
            .h(u(VIEWPORT))
            .overflow_hidden()
            .child(
                div()
                    .relative()
                    .top(u(-shift))
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .type_px(24., 33.)
                    .bold()
                    .on_children_prepainted(measure(&self.measured))
                    .children(rows),
            )
            .child(fade(color, state.hovered, width));
        let link = state
            .track(div().id("lyrics-preview"))
            .role(Role::Link)
            .aria_label(SharedString::from(t("lyrics.openFull")))
            .relative()
            .flex()
            .flex_col()
            .gap(u(12.))
            .p(u(16.))
            .rounded(u(8.))
            .cursor_pointer()
            .when(state.hovered, |this| this.bg(theme::white(0.05)))
            .on_click(|_, _, cx| cx.navigate(Route::Lyrics))
            .child(
                div()
                    .type_px(14., 21.)
                    .bold()
                    .child(t("lyrics.previewTitle")),
            )
            .child(viewport)
            .children(state.ring(8., cx));

        let card = div().relative().mb(u(16.)).rounded(u(8.));
        // The color of the header of an album page with this cover; neutral while it is unknown.
        let card = match color {
            Some(color) => card.child(theme::slanted_layer(
                160.,
                (theme::hex(color), 0.),
                (theme::hex(darken(color, 0.6)), 1.),
                8.,
            )),
            None => card.bg(theme::highlight()),
        };
        Some(card.child(link).into_any_element())
    }
}

impl Render for LyricsPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.card(window, cx)
            .unwrap_or_else(|| div().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gradient_runs_down_and_slightly_right() {
        assert!((gradient_at(50., 50., 100., 100.) - 0.5).abs() < 0.001);
        assert!(gradient_at(0., 0., 100., 100.) < 0.001);
        assert!(gradient_at(100., 100., 100., 100.) > 0.999);
        assert!(gradient_at(90., 50., 100., 100.) > gradient_at(10., 50., 100., 100.));
    }
}
