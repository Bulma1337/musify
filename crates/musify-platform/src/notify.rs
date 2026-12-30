//! Notifications of Windows.

/// To be called once at the start: Windows shows notifications only of apps it knows by name.
pub fn init(_identifier: &str, _name: &str) {}

/// Shows a notification; it replaces the last one. `on_click` runs on another thread.
pub fn show(_title: &str, _body: &str, _on_click: impl Fn() + Send + 'static) {}
