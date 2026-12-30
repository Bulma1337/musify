//! Ways to the Recap: the banner of the home page and the tiles on the statistics page.

use gpui::prelude::*;
use gpui::{AnyElement, App, Role, SharedString, Window, div};
use musify_core::i18n::{t, t_with};
use musify_core::recap::availability::{RecapPhase, banner_year, recap_phase};
use musify_core::recap::palette::palette_for_year;
use musify_ui::*;

use super::background::rounded_pattern_background;
use crate::state::{AppState as _, Route, data};

/// Height of the banner while its texts fit on one line each; only its hover growth depends on it.
const BANNER_HEIGHT: f32 = 112.;

/// How far a box of `size` reaches beyond its place on each side when scaled by `scale`.
fn growth(size: f32, scale: f32) -> f32 {
    size * (scale - 1.) / 2.
}

fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

/// Points to this year's Recap in December. `width` in design pixels.
pub fn recap_banner(width: f32, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let banner = banner_year(now_ms())?;
    let years = data::history_years(cx);
    if !years.data.is_some_and(|years| years.contains(&banner.year)) {
        return None;
    }
    let year = banner.year;
    let palette = palette_for_year(year);
    let soft = theme::hex(palette.ink_soft);
    let (kicker, text) = if banner.phase == RecapPhase::Preview {
        ("recap.banner.previewKicker", "recap.banner.previewText")
    } else {
        ("recap.banner.finalKicker", "recap.banner.finalText")
    };
    let title = t_with("recap.banner.title", &[("year", year.into())]);

    let state = Interaction::new("recap-banner", window, cx);
    let scale = state.scale(1.005, 1.005);
    let background = rounded_pattern_background(
        year,
        12.,
        (growth(width, scale), growth(BANNER_HEIGHT, scale)),
        true,
        window,
        cx,
    );

    let banner = state
        .track(div().id("recap-banner"))
        .role(Role::Link)
        .aria_label(SharedString::from(title.clone()))
        .relative()
        .w(u(width))
        .cursor_pointer()
        .text_color(theme::hex(palette.ink))
        .child(background)
        .children(state.ring(12., cx))
        .child(
            div()
                .relative()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(u(16.))
                .px(u(24.))
                .py(u(20.))
                .child(
                    div()
                        .min_w_0()
                        .child(
                            div()
                                .type_xs()
                                .bold()
                                .widest()
                                .text_color(soft)
                                .child(t(kicker).to_uppercase()),
                        )
                        .child(div().type_2xl().extrabold().tight().child(title))
                        .child(div().type_sm().text_color(soft).child(t(text))),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(u(8.))
                        .h(u(40.))
                        .px(u(20.))
                        .rounded_full()
                        .bg(theme::hex(palette.ink))
                        .text_color(theme::hex(palette.bg_from))
                        .type_sm()
                        .bold()
                        .child(t("recap.banner.open"))
                        .child(icon(Icon::ArrowRight).size(16.)),
                ),
        )
        .on_click(move |_, _, cx| cx.navigate(Route::Recap(year)));
    Some(banner.into_any_element())
}

/// The tile of a year, `width` design pixels wide (4:3).
pub fn recap_year_card(year: i32, width: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let palette = palette_for_year(year);
    let phase = recap_phase(year, now_ms());
    let label = t(match phase {
        RecapPhase::Final => "recap.archive.final",
        RecapPhase::Preview => "recap.archive.preview",
        RecapPhase::Locked => "recap.archive.locked",
    });
    let title = t_with("recap.title", &[("year", year.into())]);
    let height = width * 3. / 4.;
    let id = SharedString::from(format!("recap-year-{year}"));

    let locked = phase == RecapPhase::Locked;
    let state = (!locked).then(|| Interaction::new(id.clone(), window, cx));
    let scale = state.as_ref().map_or(1., |state| state.scale(1.02, 1.02));
    let (grow_x, grow_y) = (growth(width, scale), growth(height, scale));
    let background = rounded_pattern_background(year, 8., (0., 0.), true, window, cx);

    // GPUI cannot scale, so the hovered tile is a slightly larger box around the same middle.
    let content = div()
        .absolute()
        .top(u(-grow_y))
        .bottom(u(-grow_y))
        .left(u(-grow_x))
        .right(u(-grow_x))
        .child(background)
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .flex_col()
                .justify_end()
                .p(u(16.))
                .child(
                    div()
                        .type_xs()
                        .bold()
                        .widest()
                        .text_color(theme::hex(palette.ink_soft))
                        .child(label.to_uppercase()),
                )
                .child(div().type_xl().extrabold().tight().child(title.clone())),
        );
    let size = div()
        .relative()
        .flex_none()
        .w(u(width))
        .h(u(height))
        .text_color(theme::hex(palette.ink));

    match state {
        None => size.opacity(0.7).child(content).into_any_element(),
        Some(state) => state
            .track(size.id(id))
            .role(Role::Link)
            .aria_label(SharedString::from(title))
            .cursor_pointer()
            .child(content)
            .children(state.ring(8., cx))
            .on_click(move |_, _, cx| cx.navigate(Route::Recap(year)))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_evenly_on_both_sides() {
        assert!((growth(200., 1.02) - 2.).abs() < 1e-4);
        assert_eq!(growth(200., 1.), 0.);
    }
}
