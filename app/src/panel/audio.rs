//! The sound panel: output device, quality and quick sound settings.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct AudioPanel;

impl AudioPanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for AudioPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
