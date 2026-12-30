//! Shows the page of the current route and keeps the last visited ones, with their scroll position
//! and everything else, for the way back.

use gpui::prelude::*;
use gpui::{AnyView, Context, Window, div};
use musify_ui::*;

use crate::pages;
use crate::state::{self, AppState as _};

use super::rounded_corners;

/// How many pages are kept.
const KEPT: usize = 10;

pub struct MainView {
    /// Visited pages by their entry in the history, the last shown one at the end.
    pages: Vec<(u64, AnyView)>,
}

impl MainView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow_router(cx);
        Self { pages: Vec::new() }
    }

    fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyView {
        let router = cx.router().clone();
        self.pages.retain(|(id, _)| router.remembers(*id));
        let entry = router.entry();
        let known = self.pages.iter().position(|(id, _)| *id == entry);
        let page = match known {
            Some(index) => self.pages.remove(index).1,
            None => pages::open(router.route(), window, cx),
        };
        self.pages.push((entry, page.clone()));
        if self.pages.len() > KEPT {
            self.pages.remove(0);
        }
        page
    }
}

impl Render for MainView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page(window, cx);
        let visit = cx.router().visits();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(u(8.))
            .bg(theme::surface())
            .child(motion::fade_in(
                ("page", visit),
                div().size_full().child(page),
            ))
            .child(rounded_corners(8.))
    }
}
