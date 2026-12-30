//! The miniplayer: the window shrunk to a small player. Square or tall: the whole cover with title
//! and controls below; wide: cover and lyrics; very low: one row. Empty areas move the window.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, Context, Div, Entity, Window, div, linear_color_stop, linear_gradient,
};
use musify_core::color::darken;
use musify_core::i18n::t;
use musify_core::model::Track;
use musify_ui::*;

use super::controls::{drag_layer, like_button, player_color, transport};
use super::seek::SeekBar;
use crate::media::{Cover, Fallback};
use crate::state::window::{back_to_shell, set_mini_on_top};
use crate::state::{self, AppState as _, CoverColor};

/// At least this wide (and wider than tall) the lyrics are shown beside the cover.
const LYRICS_MIN_WIDTH: f32 = 520.;
const LYRICS_RATIO: f32 = 1.3;
/// Lower than this it becomes a single row.
const BAR_MAX_HEIGHT: f32 = 170.;
/// Narrower rows have no room for the cover, and still narrower ones none for "minimize": the button
/// back to the app must not be cut off.
const BAR_COVER_MIN_WIDTH: f32 = 400.;
const BAR_TIGHT_WIDTH: f32 = 300.;
/// The strip with the window buttons above the cover.
const HEADER: f32 = 40.;
const TITLE_LINE: f32 = 41.;
/// Padding, title line, progress and controls below the cover.
const FOOTER: f32 = 12. + TITLE_LINE + 6. + 16. + 6. + 32. + 12.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Bar,
    Wide,
    Tall,
}

/// The layout for a window of this size. The row comes first: a wide but low window is one.
fn shape(width: f32, height: f32, has_track: bool) -> Shape {
    if height > 0. && height <= BAR_MAX_HEIGHT {
        Shape::Bar
    } else if has_track && width >= LYRICS_MIN_WIDTH && width > height * LYRICS_RATIO {
        Shape::Wide
    } else {
        Shape::Tall
    }
}

/// Edge of the cover between the window buttons and the controls.
fn tall_cover(width: f32, height: f32, has_track: bool) -> f32 {
    let footer = if has_track { FOOTER } else { 0. };
    (width - 32.).min(height - HEADER - footer).max(0.)
}

/// Edge of the cover in the left column of the wide layout, which is as wide as the window is high:
/// padding 12, three gaps of 8, title line, progress and controls around it.
fn wide_cover(height: f32) -> f32 {
    (height - 24. - 24. - TITLE_LINE - 16. - 32.).max(0.)
}

pub struct MiniPlayer {
    seek: Entity<SeekBar>,
    /// Made when the lyrics are first shown.
    lyrics_view: Option<AnyView>,
}

impl MiniPlayer {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            seek: cx.new(|cx| SeekBar::new(false, theme::subdued(), cx)),
            lyrics_view: None,
        }
    }
}

/// Stay above other windows, minimize (if there is room) and back to the app.
fn window_buttons(minimize: bool, cx: &Context<MiniPlayer>) -> Div {
    let on_top = cx.layout().mini_on_top;
    let (pin, label) = if on_top {
        (Icon::Pin, "player.miniUnpin")
    } else {
        (Icon::PinOff, "player.miniPin")
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .occlude()
        .child(
            IconButton::new("mini-pin", pin, t(label))
                .icon_size(16.)
                .active(on_top)
                .on_click(move |_, window, cx| set_mini_on_top(!on_top, window, cx)),
        )
        .children(minimize.then(|| {
            IconButton::new("mini-minimize", Icon::Minus, t("player.miniMinimize"))
                .icon_size(16.)
                .on_click(|_, window, _| window.minimize_window())
        }))
        .child(
            IconButton::new("mini-back", Icon::Maximize2, t("player.miniBack"))
                .icon_size(16.)
                .on_click(|_, window, cx| back_to_shell(window, cx)),
        )
}

/// Title, artists and the heart of the playing track.
fn title_line(track: &Arc<Track>, cx: &Context<MiniPlayer>) -> Div {
    div()
        .flex()
        .flex_none()
        .min_w_0()
        .h(u(TITLE_LINE))
        .items_center()
        .gap(u(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().bold().child(track.title.clone()))
                .child(
                    div()
                        .truncate()
                        .type_sm()
                        .text_color(theme::text().opacity(0.75))
                        .child(track.artist_line.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .occlude()
                .child(like_button("mini-like", track, 16., cx)),
        )
}

/// A square cover with rounded corners.
fn rounded_cover(track: &Track, side: f32) -> Cover {
    Cover::new(track.cover.as_deref(), side)
        .fallback(Fallback::Track)
        .radius(6.)
}

/// The gradient behind everything.
fn frame(color: CoverColor) -> Div {
    let shade = |factor: f64| theme::hex(darken(color, factor));
    div()
        .relative()
        .flex()
        .size_full()
        .overflow_hidden()
        .text_color(theme::text())
        .bg(linear_gradient(
            160.,
            linear_color_stop(shade(0.6), 0.),
            linear_color_stop(shade(0.2), 1.),
        ))
        .child(drag_layer())
}

impl MiniPlayer {
    /// Title line's parts below the cover: progress and the three transport buttons.
    fn controls(&self, window: &mut Window, cx: &mut Context<Self>) -> [Div; 2] {
        [
            div().w_full().occlude().child(self.seek.clone()),
            div()
                .flex()
                .justify_center()
                .child(div().occlude().child(transport(18., true, window, cx))),
        ]
    }

    fn row(
        &self,
        color: CoverColor,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let track = cx.player().track().cloned();
        let tight = width < BAR_TIGHT_WIDTH;
        let space = if tight { 8. } else { 12. };
        let cover = track
            .as_ref()
            .filter(|_| width >= BAR_COVER_MIN_WIDTH)
            .map(|track| {
                Cover::new(track.cover.as_deref(), height * 0.7)
                    .fallback(Fallback::Track)
                    .flat()
            });
        let title = track
            .as_ref()
            .map_or_else(|| t("player.nothingPlaying"), |track| track.title.clone());
        let artists = track.as_ref().map(|track| track.artist_line.clone());
        let text = div()
            .flex_1()
            .min_w_0()
            .child(div().truncate().type_sm().bold().child(title))
            .children(artists.map(|artists| {
                div()
                    .truncate()
                    .type_xs()
                    .text_color(theme::text().opacity(0.7))
                    .child(artists)
            }))
            .child(div().mt(u(4.)).occlude().child(self.seek.clone()));
        let transport = transport(16., true, window, cx);
        frame(color)
            .items_center()
            .gap(u(space))
            .px(u(space))
            .children(cover)
            .child(text)
            .child(div().flex_none().occlude().child(transport))
            .child(window_buttons(!tight, cx))
    }

    fn wide(
        &mut self,
        color: CoverColor,
        track: &Arc<Track>,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let [seek, transport] = self.controls(window, cx);
        let lyrics = self
            .lyrics_view
            .get_or_insert_with(|| super::lyrics_view(cx))
            .clone();
        let left = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(u(height))
            .h_full()
            .gap(u(8.))
            .p(u(12.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .child(rounded_cover(track, wide_cover(height))),
            )
            .child(title_line(track, cx))
            .child(seek)
            .child(transport);
        let buttons = div()
            .absolute()
            .top(u(8.))
            .right(u(8.))
            .rounded_full()
            .bg(theme::black(0.55))
            .px(u(4.))
            .child(window_buttons(true, cx));
        frame(color)
            .child(left)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .occlude()
                    .child(lyrics),
            )
            .child(buttons)
    }

    fn tall(
        &self,
        color: CoverColor,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let track = cx.player().track().cloned();
        let side = tall_cover(width, height, track.is_some());
        let picture: Option<AnyElement> = match &track {
            Some(track) => (side > 0.).then(|| rounded_cover(track, side).into_any_element()),
            None => Some(
                div()
                    .type_sm()
                    .text_color(theme::text().opacity(0.7))
                    .child(t("player.nothingPlaying"))
                    .into_any_element(),
            ),
        };
        let footer = track.as_ref().map(|track| {
            let [seek, transport] = self.controls(window, cx);
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(u(6.))
                .px(u(16.))
                .py(u(12.))
                .child(title_line(track, cx))
                .child(seek)
                .child(transport)
        });
        let header = div()
            .flex()
            .flex_none()
            .h(u(HEADER))
            .items_center()
            .justify_end()
            .px(u(8.))
            .child(
                div()
                    .rounded_full()
                    .bg(theme::black(0.45))
                    .px(u(4.))
                    .child(window_buttons(true, cx)),
            );
        frame(color)
            .flex_col()
            .child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .px(u(16.))
                    .children(picture),
            )
            .children(footer)
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unit = upx(1., window);
        let size = window.viewport_size();
        let (width, height) = (size.width / unit, size.height / unit);
        let color = player_color(cx);
        let track = cx.player().track().cloned();
        match (shape(width, height, track.is_some()), track) {
            (Shape::Bar, _) => self.row(color, width, height, window, cx),
            (Shape::Wide, Some(track)) => self.wide(color, &track, height, window, cx),
            _ => self.tall(color, width, height, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_follows_the_size() {
        assert_eq!(shape(340., 400., true), Shape::Tall);
        assert_eq!(shape(800., 170., true), Shape::Bar);
        assert_eq!(shape(600., 400., true), Shape::Wide);
        assert_eq!(shape(600., 400., false), Shape::Tall);
        assert_eq!(shape(520., 400., true), Shape::Tall);
    }

    #[test]
    fn the_cover_takes_what_the_controls_leave() {
        assert_eq!(tall_cover(340., 400., true), 235.);
        assert_eq!(tall_cover(340., 400., false), 308.);
        assert_eq!(tall_cover(20., 400., true), 0.);
        assert_eq!(wide_cover(400.), 263.);
    }
}
