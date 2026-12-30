mod folder;
mod item;

use gpui::prelude::*;
use gpui::{Context, Window, div};
use musify_ui::*;

use crate::state;

pub struct LibrarySidebar;

impl LibrarySidebar {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for LibrarySidebar {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().rounded(u(8.)).bg(theme::surface())
    }
}
