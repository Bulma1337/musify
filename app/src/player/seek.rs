//! Elapsed time, seek slider and total time. A view of its own, so that only this part follows the
//! playback position.

use gpui::prelude::*;
use gpui::{Context, Hsla, Window, div};
use musify_core::i18n::format::format_duration;
use musify_core::i18n::t;
use musify_ui::*;

use crate::state::{self, AppState as _};

pub struct SeekBar {
    /// Whether the two times are shown beside the slider.
    times: bool,
    color: Hsla,
}

impl SeekBar {
    pub fn new(times: bool, color: Hsla, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        state::follow_progress(cx);
        Self { times, color }
    }
}

/// The position a slider value (0…1) stands for.
fn seek_target(value: f32, duration_ms: u64) -> u64 {
    (f64::from(value.clamp(0., 1.)) * duration_ms as f64).round() as u64
}

impl Render for SeekBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let progress = cx.progress();
        let duration = progress.duration_ms;
        let elapsed = format_duration(progress.position_ms);
        let total = format_duration(duration);
        let slider = Slider::new("seek", t("player.progress"), progress.fraction())
            .flex_1()
            .value_text(format!("{elapsed} / {total}"))
            // Only at the end of a drag: seeking all the way there would stutter.
            .on_commit(move |value, _, cx| {
                cx.update_player(|player| player.seek(seek_target(value, duration)));
            });
        div()
            .flex()
            .w_full()
            .items_center()
            .gap(u(8.))
            .type_xs()
            .tabular()
            .text_color(self.color)
            .when(self.times, |row| {
                row.child(div().w(u(40.)).flex_none().text_right().child(elapsed))
            })
            .child(slider)
            .when(self.times, |row| {
                row.child(div().w(u(40.)).flex_none().child(total))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_value_becomes_a_position() {
        assert_eq!(seek_target(0.5, 10_000), 5_000);
        assert_eq!(seek_target(2., 10_000), 10_000);
        assert_eq!(seek_target(0.5, 0), 0);
    }
}
