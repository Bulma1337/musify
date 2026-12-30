//! Small marks: audio quality, explicit content, downloaded.

use gpui::prelude::*;
use gpui::{App, Div, IntoElement, Stateful, div};
use musify_core::i18n::t;
use musify_ui::*;

/// "FLAC 24/96" and the like, readable on every header color. Lossless sources get an accent dot.
pub fn quality_badge(label: &str, lossless: bool, cx: &App) -> Div {
    let accent = cx.accent();
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .rounded(u(4.))
        .bg(theme::black(0.6))
        .px(u(6.))
        .py(u(1.))
        .type_px(11., 16.)
        .bold()
        .wide()
        .text_color(theme::white(1.))
        .child(
            // A line around it, outside of its box.
            div()
                .absolute()
                .top(u(-1.))
                .bottom(u(-1.))
                .left(u(-1.))
                .right(u(-1.))
                .rounded(u(5.))
                .border(u(1.))
                .border_color(theme::white(0.15)),
        )
        .children(lossless.then(|| div().size(u(6.)).rounded_full().bg(accent.fill())))
        .child(label.to_owned())
}

/// The "E" of tracks with explicit lyrics.
pub fn explicit_badge() -> Stateful<Div> {
    div()
        .id("explicit")
        .flex_none()
        .center()
        .h(u(16.))
        .min_w(u(16.))
        .px(u(4.))
        .rounded(u(2.))
        .bg(theme::subdued())
        .type_px(9., 13.5)
        .bold()
        .text_color(theme::black(1.))
        .tip(t("track.explicit"))
        .child("E")
}

/// A filled circle with an arrow: "everything is on this computer". As large as the outlined arrow it
/// replaces, so nothing shrinks when a download completes.
pub fn downloaded_glyph(size: f32, scale: f32, accent: Accent) -> Div {
    let circle = size * 22. / 24. * scale;
    let inset = (size - circle) / 2.;
    div()
        .relative()
        .flex_none()
        .size(u(size))
        .child(
            div()
                .absolute()
                .top(u(inset))
                .left(u(inset))
                .size(u(circle))
                .rounded_full()
                .bg(accent.fill()),
        )
        .child(
            div().absolute().top_0().left_0().child(
                icon(Icon::ArrowDownShort)
                    .size(size)
                    .scale(scale)
                    .color(accent.on),
            ),
        )
}
