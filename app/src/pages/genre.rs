//! All albums of a genre.

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct GenrePage {
    name: String,
    scroll: Scroll,
}

impl GenrePage {
    pub fn new(name: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            name,
            scroll: Scroll::new(),
        }
    }
}

impl Render for GenrePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
