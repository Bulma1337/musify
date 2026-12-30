//! The Recap: a year of listening as a story.

mod background;
mod banner;
mod slides;

pub use banner::{recap_banner, recap_year_card};

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct RecapPage {
    year: i32,
    scroll: Scroll,
}

impl RecapPage {
    pub fn new(year: i32, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            year,
            scroll: Scroll::new(),
        }
    }
}

impl Render for RecapPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
