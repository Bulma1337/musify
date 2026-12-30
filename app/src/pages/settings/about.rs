//! Version, updates and licenses.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct AboutSettings;

impl AboutSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for AboutSettings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
