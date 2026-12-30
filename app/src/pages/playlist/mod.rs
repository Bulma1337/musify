//! A playlist: its tracks can be filtered, sorted and removed.

mod edit;

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct PlaylistPage {
    id: String,
    scroll: Scroll,
}

impl PlaylistPage {
    pub fn new(id: String, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            id,
            scroll: Scroll::new(),
        }
    }
}

impl Render for PlaylistPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
