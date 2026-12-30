//! Which shelves the home page shows, and in which order.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct HomeSettings;

impl HomeSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for HomeSettings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
