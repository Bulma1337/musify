//! What the player bar, the full screen and the miniplayer share.

use gpui::prelude::*;
use gpui::{App, Div, ElementId, Role, Window, WindowControlArea, div, px};
use musify_core::i18n::t;
use musify_core::model::{StarrableKind, Track};
use musify_core::player::{RepeatMode, ShuffleMode};
use musify_ui::button::scaled_layer;
use musify_ui::*;

use crate::media::{FALLBACK_COLOR, HeartIcon};
use crate::state::actions::{is_starred, set_starred};
use crate::state::{AppState as _, CoverColor, track_color};

/// Share of the volume one notch of the wheel changes.
const WHEEL_STEP: f64 = 0.05;

/// The heart beside the title of the playing track. `size` is that of the icon in design pixels.
pub fn like_button(id: impl Into<ElementId>, track: &Track, size: f32, cx: &App) -> IconButton {
    let starred = is_starred(StarrableKind::Track, &track.id, track.starred, cx);
    let label = if starred {
        "menu.removeFromLiked"
    } else {
        "menu.addToLiked"
    };
    let heart = gpui::SharedString::from(format!("heart-{}", track.id));
    let track_id = track.id.clone();
    IconButton::new(id, Icon::Heart, t(label))
        .active(starred)
        .disabled(cx.is_offline())
        .content(move |scale| HeartIcon::new(heart, starred, size).scale(scale))
        .on_click(move |_, _, cx| {
            set_starred(StarrableKind::Track, vec![track_id.clone()], !starred, cx);
        })
}

/// The color behind the full screen and the miniplayer: that of the playing track's cover.
pub fn player_color(cx: &mut App) -> CoverColor {
    let track = cx.player().track().cloned();
    track
        .and_then(|track| track_color(&track, cx))
        .unwrap_or(FALLBACK_COLOR)
}

/// The layer behind a view that moves the window. What lies on it and reacts to the pointer must
/// `occlude` it.
pub fn drag_layer() -> Div {
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .window_control_area(WindowControlArea::Drag)
}

fn shuffle_label(mode: ShuffleMode) -> &'static str {
    // The label says what a click does.
    match mode {
        ShuffleMode::Off => "player.shuffleOn",
        ShuffleMode::Shuffle => "player.shuffleSmart",
        ShuffleMode::Smart => "player.shuffleOff",
    }
}

fn repeat_label(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "player.repeat.off",
        RepeatMode::All => "player.repeat.all",
        RepeatMode::One => "player.repeat.one",
    }
}

/// Shuffle, previous, play/pause, next and repeat. `size` is that of the icons; `compact` leaves only
/// the three in the middle.
pub fn transport(size: f32, compact: bool, window: &mut Window, cx: &mut App) -> Div {
    let player = cx.player();
    let disabled = player.current().is_none();
    let playing = player.is_playing();
    let shuffle = player.queue().shuffle();
    let repeat = player.queue().repeat();
    let accent = cx.accent();

    let previous = IconButton::new("previous", Icon::SkipBack, t("player.previous"))
        .icon(|icon| icon.size(size).filled(true))
        .disabled(disabled)
        .on_click(|_, _, cx| cx.update_player(|player| player.previous()));
    let next = IconButton::new("next", Icon::SkipForward, t("player.next"))
        .icon(|icon| icon.size(size).filled(true))
        .disabled(disabled)
        .on_click(|_, _, cx| cx.update_player(|player| player.next()));
    let play = play_button(size, playing, disabled, window, cx);

    let shuffle_button = (!compact).then(|| {
        let button = IconButton::new("shuffle", Icon::Shuffle, t(shuffle_label(shuffle)))
            .icon_size(size)
            .active(shuffle != ShuffleMode::Off)
            .disabled(disabled)
            .on_click(|_, _, cx| cx.update_player(|player| player.cycle_shuffle()));
        if shuffle == ShuffleMode::Smart {
            button.overlay(
                div()
                    .absolute()
                    .top(u(-2.))
                    .right(u(-4.))
                    .type_px(11., 11.)
                    .extrabold()
                    .text_color(accent.base)
                    .child("+"),
            )
        } else {
            button
        }
    });
    let repeat_button = (!compact).then(|| {
        let name = if repeat == RepeatMode::One {
            Icon::Repeat1
        } else {
            Icon::Repeat
        };
        IconButton::new("repeat", name, t(repeat_label(repeat)))
            .icon_size(size)
            .active(repeat != RepeatMode::Off)
            .disabled(disabled)
            .on_click(|_, _, cx| cx.update_player(|player| player.cycle_repeat()))
    });

    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(16.))
        .children(shuffle_button)
        .child(previous)
        .child(play)
        .child(next)
        .children(repeat_button)
}

/// The white disc in the middle of the transport.
fn play_button(
    size: f32,
    playing: bool,
    disabled: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let state = Interaction::new("play", window, cx);
    let diameter = (size * 1.8).round();
    let (name, label) = if playing {
        (Icon::Pause, "player.pause")
    } else {
        (Icon::Play, "player.play")
    };
    let base = div().id("play");
    let base = if disabled {
        base.opacity(0.5)
    } else {
        state
            .track(base)
            .cursor_pointer()
            .on_click(|_, _, cx| cx.update_player(|player| player.toggle_play()))
    };
    let scale = if disabled {
        1.
    } else {
        state.scale(1.05, 1.05)
    };
    base.role(Role::Button)
        .aria_label(t(label))
        .relative()
        .flex_none()
        .size(u(diameter))
        .center()
        .rounded_full()
        .text_color(theme::black(1.))
        .child(scaled_layer(scale).rounded_full().bg(theme::text()))
        .children(state.ring(999., cx))
        .child(
            div()
                .relative()
                // The triangle looks centered only a little to the right.
                .when(!playing, |this| this.ml(u(2.)))
                .child(
                    icon(name)
                        .size((size * 0.9).round())
                        .filled(true)
                        .stroke(0.),
                ),
        )
}

fn volume_icon(level: f32) -> Icon {
    if level <= 0. {
        Icon::VolumeX
    } else if level < 0.33 {
        Icon::Volume
    } else if level < 0.66 {
        Icon::Volume1
    } else {
        Icon::Volume2
    }
}

/// The volume after turning the wheel by `delta` (up is positive). A touchpad (`precise`) reports
/// pixels, a wheel whole notches.
fn wheel_volume(level: f64, delta: f32, precise: bool) -> f64 {
    let change = if precise {
        f64::from(delta) / 1000.
    } else if delta > 0. {
        WHEEL_STEP
    } else if delta < 0. {
        -WHEEL_STEP
    } else {
        0.
    };
    (level + change).clamp(0., 1.)
}

/// Mute button and volume slider; the wheel works over both.
pub fn volume_control(slider_width: f32, cx: &App) -> impl IntoElement + use<> {
    let volume = cx.player().volume();
    let level = if volume.muted {
        0.
    } else {
        volume.level as f32
    };
    let label = if volume.muted {
        "player.unmute"
    } else {
        "player.mute"
    };
    let set = |value: f32, _: &mut Window, cx: &mut App| {
        cx.update_player(|player| player.set_volume(f64::from(value)));
    };
    div()
        .id("volume")
        .flex()
        .flex_none()
        .items_center()
        .gap(u(4.))
        .on_scroll(|event, _, cx| {
            cx.stop_propagation();
            let delta = event.delta.pixel_delta(px(20.)).y / px(1.);
            if delta == 0. {
                return;
            }
            // Read now: several notches can arrive before the next drawing.
            let volume = cx.player().volume();
            let from = if volume.muted { 0. } else { volume.level };
            let level = wheel_volume(from, delta, event.delta.precise());
            cx.update_player(|player| player.set_volume(level));
        })
        .child(
            IconButton::new("mute", volume_icon(level), t(label))
                .on_click(|_, _, cx| cx.update_player(|player| player.toggle_mute())),
        )
        .child(
            Slider::new("volume-slider", t("player.volume"), level)
                .value_text(format!("{} %", (level * 100.).round()))
                .w(u(slider_width))
                .flex_none()
                .on_change(set)
                .on_commit(set),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_volume_icon_follows_the_level() {
        assert!(volume_icon(0.) == Icon::VolumeX);
        assert!(volume_icon(0.2) == Icon::Volume);
        assert!(volume_icon(0.5) == Icon::Volume1);
        assert!(volume_icon(0.8) == Icon::Volume2);
    }

    #[test]
    fn the_wheel_steps_and_stays_in_range() {
        assert!((wheel_volume(0.5, 60., false) - 0.55).abs() < 1e-9);
        assert!((wheel_volume(0.5, -60., false) - 0.45).abs() < 1e-9);
        assert_eq!(wheel_volume(0.99, 60., false), 1.);
        assert_eq!(wheel_volume(0.01, -60., false), 0.);
        assert!((wheel_volume(0.5, 10., true) - 0.51).abs() < 1e-9);
    }
}
