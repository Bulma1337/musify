//! The player bar: what is playing, the transport with its progress, and the panels and volume.
//! Below it a strip while a network speaker plays.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Entity, Role, Window, div};
use musify_core::i18n::{t, t_with};
use musify_core::layout::RightPanel;
use musify_core::model::Track;
use musify_core::network::DeviceKind;
use musify_core::quality::{is_lossless, quality_label};
use musify_ui::*;

use super::controls::{like_button, transport, volume_control};
use super::seek::SeekBar;
use crate::media::{Cover, Fallback, page_link, track_artists};
use crate::state::{self, AppState as _, Route};

/// Space between the three parts, and beside the bar.
const GAP: f32 = 16.;
const PADDING: f32 = 8.;
/// The transport takes this share of the bar, up to a width.
const CENTER_SHARE: f32 = 0.4;
const CENTER_MAX: f32 = 722.;
/// Six buttons of 32, the volume (32 + 4 + 96) and six gaps of 4.
const TOOLS_WIDTH: f32 = 348.;
/// What is kept for the playing track and the transport in narrow windows.
const LEFT_MIN: f32 = 200.;
const CENTER_MIN: f32 = 224.;

pub struct PlayerBar {
    seek: Entity<SeekBar>,
}

impl PlayerBar {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            seek: cx.new(|cx| SeekBar::new(true, theme::subdued(), cx)),
        }
    }
}

/// Widths of the three parts for a bar with this much room inside. Both sides are equal while the
/// buttons fit; in narrower windows the transport gives way, so that they never lie over it.
fn widths(content: f32) -> (f32, f32, f32) {
    let center = (content * CENTER_SHARE).min(CENTER_MAX);
    let side = (content - center - 2. * GAP) / 2.;
    if side >= TOOLS_WIDTH {
        return (side, center, side);
    }
    let room = content - 2. * GAP - TOOLS_WIDTH;
    let center = center.min(room - LEFT_MIN).max(CENTER_MIN);
    ((room - center).max(0.), center, TOOLS_WIDTH)
}

fn open_album(track: &Track) -> Option<Route> {
    track
        .album
        .as_ref()
        .map(|album| Route::Album(album.id.clone()))
}

/// Cover, title, artists, format and the heart of the playing track.
fn now_playing(track: &Track, window: &mut Window, cx: &mut Context<PlayerBar>) -> Vec<AnyElement> {
    let route = open_album(track);
    let cover = div()
        .id("bar-cover")
        .flex_none()
        .child(
            Cover::new(track.cover.as_deref(), 56.)
                .fallback(Fallback::Track)
                .flat(),
        )
        .when_some(route.clone(), |this, route| {
            this.cursor_pointer()
                .on_click(move |_, _, cx| cx.navigate(route.clone()))
        });

    let title = match route {
        Some(route) => page_link("bar-title", track.title.clone(), route),
        None => div().id("bar-title").truncate().child(track.title.clone()),
    }
    .type_sm()
    .semibold()
    .tip(track.title.clone());

    let format = quality_label(&track.format).map(|quality| {
        let label = t_with(
            "player.formatAndSound",
            &[("format", quality.clone().into())],
        );
        let state = Interaction::new("bar-format", window, cx);
        let color = if is_lossless(&track.format) {
            cx.accent().base
        } else if state.hovered {
            theme::text()
        } else {
            theme::subdued()
        };
        // Only as wide as its text.
        div().flex().child(
            state
                .track(div().id("bar-format"))
                .role(Role::Button)
                .aria_label(label.clone())
                .tip(label)
                .relative()
                .cursor_pointer()
                .type_px(11., 16.5)
                .semibold()
                .text_color(color)
                .hover(|style| style.underline())
                .children(state.ring(4., cx))
                .child(quality)
                .on_click(|_, _, cx| {
                    cx.update_layout(|layout| layout.toggle_right_panel(RightPanel::Audio));
                }),
        )
    });

    let info = div()
        .min_w_0()
        .child(title)
        .child(
            div()
                .truncate()
                .type_xs()
                .text_color(theme::subdued())
                .child(track_artists("bar-artists", track)),
        )
        .children(format);

    vec![
        cover.into_any_element(),
        info.into_any_element(),
        div()
            .flex_none()
            .ml(u(4.))
            .child(like_button("bar-like", track, 16., cx))
            .into_any_element(),
    ]
}

/// The buttons on the right.
fn tools(cx: &mut Context<PlayerBar>) -> Vec<AnyElement> {
    let panel = cx.layout().right_panel;
    let on_speaker = cx.player().speakers().active.is_some();
    let lyrics = matches!(cx.route(), Route::Lyrics);
    let toggle = |id: &'static str, name: Icon, label: &str, shown: RightPanel, active: bool| {
        IconButton::new(id, name, t(label))
            .active(active)
            .on_click(move |_, _, cx| {
                cx.update_layout(|layout| layout.toggle_right_panel(shown));
            })
            .into_any_element()
    };

    vec![
        toggle(
            "now-playing",
            Icon::PanelRight,
            "player.nowPlayingPanel",
            RightPanel::NowPlaying,
            panel == Some(RightPanel::NowPlaying),
        ),
        IconButton::new("lyrics", Icon::MicVocal, t("player.lyrics"))
            .active(lyrics)
            .on_click(move |_, _, cx| {
                if !lyrics {
                    cx.navigate(Route::Lyrics);
                } else if cx.router().can_go_back() {
                    cx.go_back();
                } else {
                    cx.navigate(Route::Home);
                }
            })
            .into_any_element(),
        toggle(
            "queue",
            Icon::ListMusic,
            "player.queue",
            RightPanel::Queue,
            panel == Some(RightPanel::Queue),
        ),
        toggle(
            "devices",
            Icon::MonitorSpeaker,
            "player.devices",
            RightPanel::Audio,
            panel == Some(RightPanel::Audio) || on_speaker,
        ),
        volume_control(96., cx).into_any_element(),
        IconButton::new("mini", Icon::PictureInPicture2, t("player.miniplayer"))
            .on_click(|_, window, cx| state::window::open_mini(window, cx))
            .into_any_element(),
        IconButton::new("fullscreen", Icon::Maximize2, t("player.fullscreen"))
            .on_click(|_, window, cx| state::window::open_fullscreen(window, cx))
            .into_any_element(),
    ]
}

/// Says which network speaker plays; a click opens the audio panel.
fn speaker_strip(
    window: &mut Window,
    cx: &mut Context<PlayerBar>,
) -> Option<impl IntoElement + use<>> {
    let device = &cx.player().speakers().active.as_ref()?.device;
    let name = if device.kind == DeviceKind::Tv {
        Icon::Tv
    } else {
        Icon::Speaker
    };
    let text = t_with(
        "output.network.playingOn",
        &[("name", device.name.clone().into())],
    );
    let accent = cx.accent();
    let state = Interaction::new("speaker-strip", window, cx);
    Some(
        state
            .track(div().id("speaker-strip"))
            .role(Role::Button)
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .h(u(24.))
            .items_center()
            .justify_end()
            .gap(u(6.))
            .px(u(16.))
            .bg(accent.fill_in(1280., 24.))
            .text_color(accent.on)
            .type_xs()
            .bold()
            .cursor_pointer()
            .children(state.ring(0., cx))
            .child(icon(name).size(14.))
            .child(text)
            .on_click(|_, _, cx| {
                cx.update_layout(|layout| layout.toggle_right_panel(RightPanel::Audio));
            }),
    )
}

impl Render for PlayerBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = window.viewport_size().width / upx(1., window);
        let (left, center, right) = widths(all - 2. * PADDING);
        let track = cx.player().track().cloned();
        let info = track
            .map(|track| now_playing(&track, window, cx))
            .unwrap_or_default();
        let transport = transport(18., false, window, cx);
        let tools = tools(cx);

        let footer = div()
            .flex()
            .flex_none()
            .w_full()
            .h(u(72.))
            .items_center()
            .gap(u(GAP))
            .px(u(PADDING))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(u(left))
                    .items_center()
                    .gap(u(12.))
                    .children(info),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(u(center))
                    .items_center()
                    .gap(u(4.))
                    .child(transport)
                    .child(div().w_full().child(self.seek.clone())),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w(u(right))
                    .items_center()
                    .justify_end()
                    .gap(u(4.))
                    .children(tools),
            );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .child(footer)
            .children(speaker_strip(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sides_are_equal_while_the_buttons_fit() {
        let (left, center, right) = widths(1264.);
        assert!((center - 505.6).abs() < 0.01);
        assert!((left - 363.2).abs() < 0.01);
        assert_eq!(left, right);
        assert_eq!(widths(2000.).1, CENTER_MAX);
    }

    #[test]
    fn narrow_bars_keep_the_buttons_clear_of_the_transport() {
        for content in [784., 804., 1008., 1180.] {
            let (left, center, right) = widths(content);
            assert_eq!(right, TOOLS_WIDTH);
            assert!(center >= CENTER_MIN);
            assert!(left + center + right + 2. * GAP <= content + 0.01);
        }
    }
}
