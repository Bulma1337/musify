//! The current lines of the lyrics in the side panel.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

/// Nothing without synced lyrics.
pub struct LyricsPreview;

impl LyricsPreview {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for LyricsPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
