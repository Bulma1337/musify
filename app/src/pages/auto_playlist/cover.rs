//! The generated covers of automatic playlists.

use gpui::prelude::*;
use gpui::{App, div};
use musify_core::auto_playlists::AutoRef;

/// Fills the element around it, which is `size` design pixels wide.
pub fn auto_cover(_auto: AutoRef, _size: f32, _cx: &App) -> impl IntoElement + use<> {
    div()
}
