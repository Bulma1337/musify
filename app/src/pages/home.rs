//! The home page: quick access and the shelves the user chose.

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct HomePage {
    scroll: Scroll,
}

impl HomePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
        }
    }
}

impl Render for HomePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
