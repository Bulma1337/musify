//! Short messages above the player bar.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{Animation, AnimationExt as _, App, Context, Role, SharedString, Window, div};

use crate::motion::ease_out;
use crate::overlay::{Overlays, overlays};
use crate::text::TypeExt as _;
use crate::theme::{self, ThemeExt as _, shadow_xl, u};

pub(crate) struct Toast {
    id: usize,
    message: SharedString,
    error: bool,
}

/// Most messages on screen at once.
const MAX: usize = 3;

fn show(message: SharedString, error: bool, cx: &mut App) {
    overlays(cx).update(cx, |overlays, cx| {
        // The same message again (an error that repeats) is already on screen.
        if overlays
            .toasts
            .iter()
            .any(|toast| toast.message == message && toast.error == error)
        {
            return;
        }
        overlays.next_id += 1;
        let id = overlays.next_id;
        if overlays.toasts.len() == MAX {
            overlays.toasts.remove(0);
        }
        overlays.toasts.push(Toast { id, message, error });
        cx.notify();
        let time = Duration::from_millis(if error { 6000 } else { 3000 });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            this.update(cx, |overlays, cx| {
                overlays.toasts.retain(|toast| toast.id != id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    });
}

/// Shows a short confirmation.
pub fn toast(message: impl Into<SharedString>, cx: &mut App) {
    show(message.into(), false, cx);
}

/// Shows an error.
pub fn toast_error(message: impl Into<SharedString>, cx: &mut App) {
    show(message.into(), true, cx);
}

pub(crate) fn render(
    toasts: &[Toast],
    _: &mut Window,
    cx: &mut Context<Overlays>,
) -> impl IntoElement + use<> {
    let accent = cx.accent();
    let toasts: Vec<_> = toasts
        .iter()
        .map(|toast| {
            div()
                .id(("toast", toast.id))
                .role(Role::Status)
                .relative()
                .rounded(u(8.))
                .px(u(16.))
                .py(u(10.))
                .type_sm()
                .semibold()
                .shadow(shadow_xl())
                .map(|this| {
                    if toast.error {
                        this.bg(theme::danger()).text_color(theme::black(1.))
                    } else {
                        this.child(accent.layer(1., 8.)).text_color(accent.on)
                    }
                })
                .child(toast.message.clone())
                .with_animation(
                    ("toast-in", toast.id),
                    Animation::new(Duration::from_millis(200)).with_easing(ease_out),
                    |this, t| this.opacity(t).top(u(8. * (1. - t))),
                )
        })
        .collect();
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(u(96.))
        .flex()
        .flex_col()
        .items_center()
        .gap(u(8.))
        .children(toasts)
}
