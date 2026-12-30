//! The icon in the corner of the taskbar and its menu.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Bring the window to the front (also a click on the icon).
    Open,
    TogglePlay,
    Next,
    Previous,
    Quit,
}

/// Texts in the language of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLabels {
    pub open: String,
    pub play: String,
    pub pause: String,
    pub next: String,
    pub previous: String,
    pub quit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub labels: TrayLabels,
    pub playing: bool,
    pub has_track: bool,
    pub tooltip: String,
}

/// The icon; it disappears with this. Belongs to the thread of the window (which runs its messages).
pub struct Tray;

impl Tray {
    /// `icon` is a PNG or ICO file. `on_action` is called on the same thread.
    pub fn new(
        _icon: &[u8],
        _state: &TrayState,
        _on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        Ok(Self)
    }

    /// Changes only what is different.
    pub fn update(&mut self, _state: &TrayState) {}
}
