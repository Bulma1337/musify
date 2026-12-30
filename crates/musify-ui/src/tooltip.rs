//! Tooltips: what the `title` attribute was.

use gpui::prelude::*;
use gpui::{AnyView, App, Context, Div, SharedString, Stateful, Window, div};

use crate::text::TypeExt as _;
use crate::theme::{self, shadow, u};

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
