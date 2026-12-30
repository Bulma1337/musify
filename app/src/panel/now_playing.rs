//! The now playing panel: cover, lyrics, artists and credits.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct NowPlayingPanel;

impl NowPlayingPanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for NowPlayingPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
