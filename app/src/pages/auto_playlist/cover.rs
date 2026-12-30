//! The generated covers of automatic playlists.

use gpui::prelude::*;
use gpui::{App, Hsla, div, linear_color_stop, linear_gradient};
use musify_core::auto_playlists::AutoRef;
use musify_ui::*;

/// The year of a top list: 14 % of the cover's container in version 1, which came to 40 px for
/// cards and headers; smaller covers shrink it.
fn year_size(size: f32) -> f32 {
    (size * 0.32).clamp(14., 40.)
}

/// Fills the element around it, which is `size` design pixels wide.
pub fn auto_cover(auto: AutoRef, size: f32, cx: &App) -> impl IntoElement + use<> {
    let accent = cx.accent();
    // From the upper left to the lower right, and where the second color is reached.
    let (name, from, to, end, ink) = match auto {
        AutoRef::HeavyRotation => (
            Icon::Flame,
            theme::warning(),
            theme::danger(),
            1.,
            theme::black(0.75),
        ),
        AutoRef::Rediscovered => (Icon::History, accent.hover, accent.press, 1., theme::text()),
        AutoRef::AllTime => (
            Icon::Trophy,
            accent.base,
            theme::backdrop(),
            1.,
            theme::text(),
        ),
        AutoRef::TopYear(_) => (
            Icon::CalendarDays,
            accent.press,
            accent.base,
            0.5,
            theme::text(),
        ),
    };
    let layer = |from: Hsla, start: f32, to: Hsla, end: f32| {
        linear_gradient(
            135.,
            linear_color_stop(from, start),
            linear_color_stop(to, end),
        )
    };
    // GPUI's gradients have two stops. The third color of the year lists is a second layer that
    // fades in over the lower half, which gives exactly the same colors.
    let third = matches!(auto, AutoRef::TopYear(_)).then(|| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .rounded(u(4.))
            .bg(layer(accent.hover.opacity(0.), 0.5, accent.hover, 1.))
    });
    let year = match auto {
        AutoRef::TopYear(year) => Some(year),
        _ => None,
    };
    let text = year_size(size);

    div()
        .relative()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .rounded(u(4.))
        .bg(layer(from, 0., to, end))
        .text_color(ink)
        .children(third)
        .child(icon(name).size(size * 0.38).stroke(1.5))
        .children(year.map(|year| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(u(size * 0.1))
                .text_center()
                .type_px(text, text * 1.5)
                .extrabold()
                .tight()
                .child(year.to_string())
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_year_fits_the_cover() {
        assert_eq!(year_size(232.), 40.);
        assert_eq!(year_size(128.), 40.);
        assert_eq!(year_size(100.), 32.);
        assert_eq!(year_size(20.), 14.);
    }
}
