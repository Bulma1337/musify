//! The queue, and what was played before.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct QueuePanel;

impl QueuePanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for QueuePanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
