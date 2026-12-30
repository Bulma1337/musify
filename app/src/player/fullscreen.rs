use gpui::prelude::*;
use gpui::{Context, Window, div};
use musify_ui::*;

use crate::state;

pub struct FullscreenPlayer;

impl FullscreenPlayer {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for FullscreenPlayer {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w_full().h(u(72.))
    }
}
