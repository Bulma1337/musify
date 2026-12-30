//! What controls playback: the bar at the bottom, the full screen and the miniplayer.

mod bar;
mod fullscreen;
mod mini;

pub use bar::PlayerBar;
pub use fullscreen::FullscreenPlayer;
pub use mini::MiniPlayer;
