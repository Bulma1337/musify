//! The automatic playlists on the home page.

use gpui::{AnyElement, App};

/// Nothing while there is not enough history. `width` is that of the shelf in design pixels.
pub fn auto_shelf(_width: f32, _cx: &mut App) -> Option<AnyElement> {
    None
}
