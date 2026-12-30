//! What controls playback: the bar at the bottom, the full screen and the miniplayer.

mod bar;
mod controls;
mod fullscreen;
mod mini;
mod seek;

use gpui::{AnyView, App, AppContext as _};

pub use bar::PlayerBar;
pub use controls::like_button;
pub use fullscreen::FullscreenPlayer;
pub use mini::MiniPlayer;

/// The moving lyrics shown beside the cover in the full screen and the wide miniplayer.
fn lyrics_view(cx: &mut App) -> AnyView {
    cx.new(crate::pages::LyricsLines::new).into()
}
