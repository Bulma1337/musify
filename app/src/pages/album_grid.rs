//! All albums of a kind ("Show all" of a shelf).

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_core::model::AlbumListType;
use musify_ui::*;

use crate::media::*;
use crate::state;

pub struct AlbumGridPage {
    kind: AlbumListType,
    scroll: Scroll,
}

impl AlbumGridPage {
    pub fn new(kind: AlbumListType, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            kind,
            scroll: Scroll::new(),
        }
    }
}

impl Render for AlbumGridPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        scroll_area("page", &self.scroll).child(page_spinner())
    }
}
