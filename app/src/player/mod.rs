//! What controls playback: the bar at the bottom, the full screen and the miniplayer.

mod bar;
mod controls;
mod fullscreen;
mod mini;

pub use bar::PlayerBar;
pub use controls::like_button;
pub use fullscreen::FullscreenPlayer;
pub use mini::MiniPlayer;
