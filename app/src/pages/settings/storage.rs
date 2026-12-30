//! Downloads folder, storage space and the streaming cache.

use gpui::prelude::*;
use gpui::{Context, Window, div};

use crate::state;

/// The section "Storage" of the settings.
pub struct StorageSettings;

impl StorageSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for StorageSettings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
