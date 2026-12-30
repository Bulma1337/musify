//! The panel on the right: what is playing, the queue or the sound settings.

mod audio;
mod network;
mod now_playing;
mod queue;

use gpui::prelude::*;
use gpui::{AnyElement, AnyView, Context, Window, div};
use musify_core::i18n::t;
use musify_core::layout::RightPanel as Panel;
use musify_ui::*;

use crate::shell::rounded_corners;
use crate::state::{self, AppState as _};

use audio::AudioPanel;
use now_playing::NowPlayingPanel;
use queue::QueuePanel;

/// Shows one of the panels; each is made when it is opened.
pub struct RightPanel {
    shown: Option<(Panel, AnyView)>,
}

impl RightPanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self { shown: None }
    }
}

impl Render for RightPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = cx.layout().right_panel;
        if self.shown.as_ref().map(|(panel, _)| *panel) != open {
            self.shown = open.map(|panel| {
                let view = match panel {
                    Panel::NowPlaying => cx.new(|cx| NowPlayingPanel::new(window, cx)).into(),
                    Panel::Queue => cx.new(|cx| QueuePanel::new(window, cx)).into(),
                    Panel::Audio => cx.new(|cx| AudioPanel::new(window, cx)).into(),
                };
                (panel, view)
            });
        }
        div()
            .size_full()
            .rounded(u(8.))
            .bg(theme::surface())
            .children(self.shown.as_ref().map(|(panel, view)| {
                motion::panel_in(
                    ("panel", *panel as usize),
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .size_full()
                        .overflow_hidden()
                        .child(view.clone())
                        .child(rounded_corners(8.)),
                )
            }))
    }
}

/// The top of a panel: its title (a text or tabs), more buttons, and the one that closes it. Below
/// it comes a `scroll_area` in a `flex_1().min_h_0()` element.
fn panel_header(title: impl IntoElement, extra: Option<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(8.))
        .h(u(56.))
        .px(u(16.))
        .child(div().flex_1().min_w_0().truncate().bold().child(title))
        .children(extra)
        .child(
            IconButton::new("close", Icon::X, t("window.close"))
                .icon_size(18.)
                .on_click(|_, _, cx| cx.update_layout(|layout| layout.close_right_panel())),
        )
}
