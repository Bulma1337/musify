//! Tooltips: what the `title` attribute was.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AnyView, App, Context, Div, Empty, Global, SharedString, Stateful, Window, div};

use crate::text::TypeExt as _;
use crate::theme::{self, shadow, u};

/// After a click the pointer still rests on the element, but its tooltip is not wanted any more: it
/// would cover the menu that has just opened.
const AFTER_PRESS: Duration = Duration::from_secs(1);

struct LastPress(Instant);

impl Global for LastPress {}

/// The window's root view reports every mouse press.
pub fn pressed(cx: &mut App) {
    cx.set_global(LastPress(Instant::now()));
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(u(360.))
            .mt(u(4.))
            .px(u(8.))
            .py(u(4.))
            .rounded(u(4.))
            .border_1()
            .border_color(theme::press())
            .bg(theme::elevated())
            .shadow(vec![shadow(4., 12., 0.4)])
            .text_color(theme::text())
            .font_family(theme::FONT)
            .type_xs()
            .child(self.0.clone())
    }
}

pub fn tip_view(text: SharedString, cx: &mut App) -> AnyView {
    let press = cx.try_global::<LastPress>();
    if press.is_some_and(|press| press.0.elapsed() < AFTER_PRESS) {
        // Stays empty until the pointer leaves the element.
        return cx.new(|_| Empty).into();
    }
    cx.new(|_| Tip(text)).into()
}

pub trait TooltipExt: Sized {
    /// Shows `text` while the pointer rests on the element.
    fn tip(self, text: impl Into<SharedString>) -> Self;
}

impl TooltipExt for Stateful<Div> {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        if text.is_empty() {
            return self;
        }
        self.tooltip(move |_, cx| tip_view(text.clone(), cx))
    }
}
