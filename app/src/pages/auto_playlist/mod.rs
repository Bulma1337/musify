//! An automatic playlist from the listening history, its cover, and the shelf of the home page.

mod cover;
mod shelf;

pub use cover::auto_cover;
pub use shelf::auto_shelf;

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct AutoPlaylistPage {
    slug: String,
    scroll: Scroll,
}

impl AutoPlaylistPage {
    pub fn new(slug: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            slug,
            scroll: Scroll::new(),
        }
    }
}

impl Render for AutoPlaylistPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
