//! The media buttons in the taskbar's preview of the window: favorite, previous, play/pause, next.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThumbButton {
    Like,
    Previous,
    Toggle,
    Next,
}

/// Tooltips in the language of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbLabels {
    pub like: String,
    pub unlike: String,
    pub play: String,
    pub pause: String,
    pub previous: String,
    pub next: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbState {
    pub playing: bool,
    pub liked: bool,
    /// All buttons work once a track is loaded, and none before.
    pub has_track: bool,
    pub labels: ThumbLabels,
}

/// The buttons of one window. Belongs to the window's thread.
pub struct ThumbBar;

impl ThumbBar {
    /// `window` is the raw window handle; `on_click` is called on the window's thread.
    pub fn new(_window: isize, _on_click: impl Fn(ThumbButton) + 'static) -> Self {
        Self
    }

    pub fn update(&mut self, _state: &ThumbState) {}

    /// Hides the buttons (signed out).
    pub fn clear(&mut self) {}
}
