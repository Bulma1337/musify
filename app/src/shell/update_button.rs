//! The notice in the title bar once an update is downloaded: restart to install.

use std::sync::OnceLock;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{App, Role, Window, div};
use musify_core::i18n::{t, t_with};
use musify_ui::*;

use crate::state::updates::{self, Status};

/// Nothing unless an update is ready or being installed.
pub fn update_button(window: &mut Window, cx: &mut App) -> Option<impl IntoElement + use<>> {
    let (version, installing) = match updates::status(cx) {
        Status::Ready { version, .. } => (version.clone(), false),
        Status::Installing { version } => (version.clone(), true),
        _ => return None,
    };
    let state = Interaction::new("update", window, cx);
    let accent = cx.accent();
    let sign = icon(Icon::RefreshCw).size(14.);
    let sign = if installing && !cx.reduce_motion() {
        static START: OnceLock<Instant> = OnceLock::new();
        window.request_animation_frame();
        let turns = START.get_or_init(Instant::now).elapsed().as_secs_f32();
        sign.turn(turns.fract())
    } else {
        sign
    };
    let base = div().id("update");
    let base = if installing {
        base.opacity(0.6)
    } else {
        state
            .track(base)
            .cursor_pointer()
            .on_click(|_, _, cx| updates::install(cx))
    };
    let label = t("updates.restart");
    let grow = if installing {
        1.
    } else {
        state.scale(1.05, 1.05)
    };
    Some(
        base.role(Role::Button)
            .aria_label(label.clone())
            .tip(t_with(
                "updates.restartHint",
                &[("version", version.into())],
            ))
            .occlude()
            .relative()
            .mx(u(4.))
            .flex()
            .flex_none()
            .self_center()
            .items_center()
            .gap(u(6.))
            .h(u(32.))
            .px(u(12.))
            .rounded_full()
            .font_px(13.)
            .bold()
            .text_color(accent.on)
            .child(
                button::scaled_layer(grow)
                    .rounded_full()
                    .child(accent.layer(1., 999.)),
            )
            .children(state.ring(999., cx))
            .child(div().relative().child(sign))
            .child(div().relative().child(label)),
    )
}
