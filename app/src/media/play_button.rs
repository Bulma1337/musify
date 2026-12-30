//! The round accent play/pause button of headers and cards.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ElementId, Role, Window, div};
use musify_core::i18n::t;
use musify_ui::button::scaled_layer;
use musify_ui::theme::shadow;
use musify_ui::*;

use super::Act;

#[derive(IntoElement)]
pub struct PlayButton {
    id: ElementId,
    playing: bool,
    size: f32,
    on_click: Act,
}

impl PlayButton {
    pub fn new(
        id: impl Into<ElementId>,
        playing: bool,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            playing,
            size: 56.,
            on_click: Rc::new(on_click),
        }
    }

    /// Diameter in design pixels (default 56).
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for PlayButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let accent = cx.accent();
        let scale = state.scale(1.05, 0.95);
        let bright = 1. + 0.1 * state.hover - 0.15 * state.press;
        let icon_size = (self.size * 0.42).round();
        let sign = if self.playing {
            Icon::Pause
        } else {
            Icon::Play
        };
        let on_click = self.on_click;
        state
            .track(div().id(self.id))
            .role(Role::Button)
            .aria_label(t(if self.playing {
                "player.pause"
            } else {
                "player.play"
            }))
            .relative()
            .flex_none()
            .center()
            .size(u(self.size))
            .cursor_pointer()
            .text_color(accent.on)
            .child(
                scaled_layer(scale)
                    .rounded_full()
                    .bg(accent.fill_bright(1., 1., bright))
                    .shadow(vec![shadow(8., 8., 0.3)]),
            )
            .children(state.ring(999., cx))
            .child(
                div()
                    .relative()
                    // The triangle looks centered a little to the right.
                    .when(!self.playing, |this| this.left(u(icon_size * 0.06)))
                    .child(
                        icon(sign)
                            .size(icon_size)
                            .filled(true)
                            .stroke(0.)
                            .scale(scale),
                    ),
            )
            .on_click(move |_, window, cx| {
                // The card around it is not opened.
                cx.stop_propagation();
                on_click(window, cx);
            })
    }
}
