//! The favorite tracks.

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct LikedPage {
    scroll: Scroll,
}

impl LikedPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
        }
    }
}

impl Render for LikedPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
