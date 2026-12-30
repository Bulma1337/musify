//! The pages of the main view.

mod album;
mod connect;

use gpui::prelude::*;
use gpui::{AnyView, App, Context, Window, div};
use musify_ui::*;

use crate::state::Route;

use album::AlbumPage;
pub use connect::ConnectServer;

/// Makes the page of a route. It lives as long as it can be returned to.
pub fn open(route: &Route, _: &mut Window, cx: &mut App) -> AnyView {
    match route.clone() {
        Route::Album(id) => cx.new(|cx| AlbumPage::new(id, cx)).into(),
        other => {
            let name = format!("{other:?}");
            cx.new(|_| Unfinished { name }).into()
        }
    }
}

struct Unfinished {
    name: String,
}

impl Render for Unfinished {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .center()
            .type_xl()
            .child(self.name.clone())
    }
}
