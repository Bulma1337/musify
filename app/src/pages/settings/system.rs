//! Start with Windows, tray, notifications and Discord.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

pub struct SystemSettings;

impl SystemSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for SystemSettings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
