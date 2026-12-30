//! Media keys and the media overlay of Windows (SMTC).

use std::path::PathBuf;

pub use musify_core::player::MediaAction;

#[derive(Clone, Debug, PartialEq)]
pub struct MediaTrack {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    /// An image file on this computer.
    pub cover: Option<PathBuf>,
}

/// The connection to the overlay. All calls return at once; the work is done on a thread of its own.
pub struct MediaControls;

impl MediaControls {
    /// `window` is the raw window handle. `on_action` is called on another thread.
    pub fn new(_window: isize, _on_action: impl Fn(MediaAction) + Send + 'static) -> Self {
        Self
    }

    pub fn set_track(&self, _track: MediaTrack) {}

    pub fn set_playback(&self, _playing: bool, _position_ms: u64) {}

    /// Nothing is loaded any more.
    pub fn clear(&self) {}
}
