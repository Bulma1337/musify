//! The equalizer, the bass boost and the presets.

mod bands;
mod curve;
mod number_field;
mod presets;
mod sliders;

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct EqualizerPage {
    scroll: Scroll,
}

impl EqualizerPage {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
        }
    }
}

impl Render for EqualizerPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
