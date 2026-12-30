//! The full-screen player: a big cover on its color, title and controls, optionally with the lyrics
//! beside it. The controls step back while music plays and the pointer rests; Escape leaves.

use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, ClickEvent, Context, DispatchPhase, Div, Entity, MouseDownEvent,
    MouseMoveEvent, Role, Subscription, Task, Window, canvas, div, linear_color_stop,
    linear_gradient,
};
use musify_core::color::darken;
use musify_core::i18n::{t, t_with};
use musify_core::layout::PlayerView;
use musify_core::model::Track;
use musify_ui::*;

use super::controls::{drag_layer, like_button, player_color, transport, volume_control};
use super::seek::SeekBar;
use crate::media::{Cover, Fallback};
use crate::state::window::back_to_shell;
use crate::state::{self, AppState as _, CoverColor};

/// Controls hide after this long without mouse movement while music plays.
const IDLE: Duration = Duration::from_secs(3);
const HEADER: f32 = 56.;
/// Progress 16, gap 12, transport 43 and 32 below.
const FOOTER: f32 = 103.;
/// Padding above and below the middle.
const MIDDLE_PADDING: f32 = 24.;
const GAP: f32 = 24.;
/// Title of one line (45), gap 4 and the artists (28).
const TITLE: f32 = 77.;
/// Progress and controls are no wider than this.
const CONTROLS_WIDTH: f32 = 896.;
const COVER_MIN: f32 = 120.;

pub struct FullscreenPlayer {
    seek: Entity<SeekBar>,
    lyrics: bool,
    /// Made when the lyrics are first shown.
    lyrics_view: Option<AnyView>,
    idle: bool,
    timer: Option<Task<()>>,
    _escape: Subscription,
}

impl FullscreenPlayer {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        // Wherever the focus is.
        let escape = cx.intercept_keystrokes(|event, window, cx| {
            if event.keystroke.key == "escape"
                && !overlay::is_open(cx)
                && cx.player_view() == PlayerView::Fullscreen
            {
                cx.stop_propagation();
                back_to_shell(window, cx);
            }
        });
        Self {
            seek: cx.new(|cx| SeekBar::new(true, theme::text().opacity(0.8), cx)),
            lyrics: false,
            lyrics_view: None,
            idle: false,
            timer: None,
            _escape: escape,
        }
    }

    /// The pointer moved or was pressed: show the controls, and count the rest from now.
    fn wake(&mut self, cx: &mut Context<Self>) {
        if self.idle {
            self.idle = false;
            cx.notify();
        }
        self.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(IDLE).await;
            let _ = this.update(cx, |this, cx| {
                this.idle = true;
                cx.notify();
            });
        }));
    }
}

/// Wakes the controls on every movement and press in the window. A listener on an element would
/// miss the pointer while it is over something that occludes it, such as the controls themselves.
fn pointer_watch(cx: &Context<FullscreenPlayer>) -> impl IntoElement + use<> {
    let player = cx.weak_entity();
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let moved = player.clone();
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = moved.update(cx, |this, cx| this.wake(cx));
                }
            });
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = player.update(cx, |this, cx| this.wake(cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// Edge of the cover without lyrics: by the screen, but leaving room for the title below it.
fn centered_cover(width: f32, height: f32) -> f32 {
    let room = height - HEADER - FOOTER - 2. * MIDDLE_PADDING - GAP - TITLE;
    (height * 0.56).min(width * 0.46).min(room).max(COVER_MIN)
}

/// Widths of the cover's column and of the cover in it, with the lyrics beside them.
fn cover_column(width: f32, height: f32) -> (f32, f32) {
    let column = (width * 0.4).min(560.);
    let cover = column.min(width * 0.4).min(height * 0.56);
    (column, cover)
}

/// The colors from top to bottom: the cover's darkened, then black. GPUI's gradients have two
/// stops, so the black end is a second layer.
fn background(color: CoverColor) -> [Div; 2] {
    let layer = || div().absolute().top_0().left_0().size_full();
    let shade = |factor: f64| theme::hex(darken(color, factor));
    [
        layer().bg(linear_gradient(
            160.,
            linear_color_stop(shade(0.7), 0.),
            linear_color_stop(shade(0.25), 0.7),
        )),
        layer().bg(linear_gradient(
            160.,
            linear_color_stop(theme::black(0.), 0.7),
            linear_color_stop(theme::black(1.), 1.),
        )),
    ]
}

fn cover(track: &Track, side: f32) -> Cover {
    Cover::new(track.cover.as_deref(), side)
        .fallback(Fallback::Track)
        .shadow(vec![theme::shadow(24., 60., 0.5)])
}

/// Title, artists and the heart, this wide.
fn title_row(track: &Arc<Track>, width: f32, cx: &Context<FullscreenPlayer>) -> Div {
    div()
        .flex()
        .w(u(width))
        .items_end()
        .gap(u(16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .type_px(36., 45.)
                        .extrabold()
                        .tight()
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .mt(u(4.))
                        .type_lg()
                        .text_color(theme::text().opacity(0.75))
                        .child(track.artist_line.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .occlude()
                .child(like_button("full-like", track, 24., cx)),
        )
}

impl FullscreenPlayer {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let context = cx.player().queue().context.as_ref();
        let from = context
            .filter(|context| !context.name.is_empty())
            .map(|context| {
                t_with(
                    "player.playingFrom",
                    &[("name", context.name.clone().into())],
                )
            })
            .unwrap_or_default();
        let lyrics = IconButton::new("full-lyrics", Icon::MicVocal, t("player.lyrics"))
            .icon_size(20.)
            .active(self.lyrics)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.lyrics = !this.lyrics;
                cx.notify();
            }));
        let exit = IconButton::new("full-exit", Icon::Minimize2, t("player.fullscreenExit"))
            .icon_size(20.)
            .on_click(|_, window, cx| back_to_shell(window, cx));
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(12.))
            .px(u(32.))
            .pt(u(24.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .type_sm()
                    .bold()
                    .text_color(theme::text().opacity(0.8))
                    .child(from),
            )
            .child(div().flex().occlude().gap(u(12.)).child(lyrics).child(exit))
    }

    fn middle(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let base = div().relative().flex().flex_1().min_h_0();
        let Some(track) = cx.player().track().cloned() else {
            return base
                .items_center()
                .justify_center()
                .text_color(theme::text().opacity(0.7))
                .child(t("player.nothingPlaying"))
                .into_any_element();
        };
        let unit = upx(1., window);
        let size = window.viewport_size();
        let (width, height) = (size.width / unit, size.height / unit);
        let base = base.px(u(32.)).py(u(MIDDLE_PADDING)).gap(u(40.));

        if !self.lyrics {
            let side = centered_cover(width, height);
            return base
                .flex_col()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(u(GAP))
                        .child(cover(&track, side))
                        .child(title_row(&track, side, cx)),
                )
                .into_any_element();
        }

        let (column, side) = cover_column(width, height);
        let lyrics = self
            .lyrics_view
            .get_or_insert_with(|| super::lyrics_view(cx))
            .clone();
        base.child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(u(column))
                .justify_end()
                .gap(u(GAP))
                .child(cover(&track, side))
                .child(title_row(&track, column, cx)),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .rounded(u(8.))
                .bg(theme::black(0.15))
                .occlude()
                .child(lyrics),
        )
        .into_any_element()
    }

    fn footer(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let transport = transport(24., false, window, cx);
        let volume = volume_control(112., cx);
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap(u(12.))
            .px(u(32.))
            .pb(u(32.))
            .child(
                div()
                    .w_full()
                    .max_w(u(CONTROLS_WIDTH))
                    .occlude()
                    .child(self.seek.clone()),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .w_full()
                    .max_w(u(CONTROLS_WIDTH))
                    .items_center()
                    .justify_center()
                    .child(div().occlude().child(transport))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right_0()
                            .flex()
                            .items_center()
                            .child(div().occlude().child(volume)),
                    ),
            )
    }
}

impl Render for FullscreenPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hidden = self.idle && cx.player().is_playing();
        let shown = 1. - transition("full-idle", hidden, 500, window, cx);
        let color = player_color(cx);
        let header = self.header(cx).opacity(shown);
        let middle = self.middle(window, cx);
        let footer = self.footer(window, cx).opacity(shown);
        div()
            .id("fullscreen")
            .role(Role::Dialog)
            .aria_label(t("player.fullscreen"))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .text_color(theme::text())
            .child(pointer_watch(cx))
            .children(background(color))
            .child(drag_layer())
            .child(header)
            .child(middle)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_leaves_room_for_the_title() {
        assert!((centered_cover(1280., 800.) - 448.).abs() < 0.01);
        assert!((centered_cover(800., 900.) - 368.).abs() < 0.01);
        assert_eq!(centered_cover(1280., 600.), 292.);
        assert_eq!(centered_cover(1280., 200.), COVER_MIN);
    }

    #[test]
    fn the_cover_column_has_a_limit() {
        assert_eq!(cover_column(1000., 800.), (400., 400.));
        assert_eq!(cover_column(2000., 800.).0, 560.);
    }
}
