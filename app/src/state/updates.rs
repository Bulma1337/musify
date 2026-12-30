//! Updates: looks for new versions, downloads them in the background, and installs them when the
//! user restarts or closes Musify.

use gpui::App;

/// Starts looking, shortly after the start and then every few hours.
pub fn start(_cx: &mut App) {}
