//! An artist: popular tracks, albums, similar artists and the biography.

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct ArtistPage {
    id: String,
    scroll: Scroll,
}

impl ArtistPage {
    pub fn new(id: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            id,
            scroll: Scroll::new(),
        }
    }
}

impl Render for ArtistPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
