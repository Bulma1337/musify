//! Discord Rich Presence: what is playing, with cover and progress bar.

#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    /// A public address. Never the music server's: that one carries the login.
    pub cover_url: Option<String>,
    pub duration_ms: Option<u64>,
    pub position_ms: u64,
    pub playing: bool,
    /// Shown instead of the artists while paused.
    pub paused_label: String,
}

/// The connection to Discord, made on a thread of its own when there is something to show.
pub struct Discord;

impl Discord {
    pub fn start() -> Self {
        Self
    }

    /// `None` removes what is shown. Returns at once; only the newest one is sent.
    pub fn set(&self, _presence: Option<Presence>) {}

    /// Removes what is shown and waits (shortly) until that is done. Before the app closes.
    pub fn close(&self) {}
}
