//! The window's layout: panel sizes, open panels and zoom, the player views (normal, full screen,
//! miniplayer) and the window geometry. Saved in `layout.json` (UI convenience only).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::persist::Persist;

const FILE: &str = "layout.json";
const KEY: &str = "musify.layout";
const VERSION: u32 = 1;

pub const LIBRARY_COLLAPSED_WIDTH: f64 = 72.0;
pub const LIBRARY_MIN_WIDTH: f64 = 280.0;
pub const LIBRARY_MAX_WIDTH: f64 = 520.0;
pub const RIGHT_MIN_WIDTH: f64 = 280.0;
pub const RIGHT_MAX_WIDTH: f64 = 420.0;
pub const ZOOM_LEVELS: [f64; 7] = [0.7, 0.8, 0.9, 1.0, 1.1, 1.2, 1.3];

/// Window sizes as (width, height) in logical pixels.
pub const MINI_SIZE: (f64, f64) = (340.0, 400.0);
pub const MINI_MIN_SIZE: (f64, f64) = (240.0, 96.0);
pub const SHELL_MIN_SIZE: (f64, f64) = (800.0, 600.0);
pub const SHELL_DEFAULT_SIZE: (f64, f64) = (1280.0, 800.0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RightPanel {
    NowPlaying,
    Queue,
    Audio,
}

/// Where the window is, in logical pixels. For a maximized window the rectangle is the one it
/// returns to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub maximized: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub library_width: f64,
    pub library_collapsed: bool,
    pub right_panel: Option<RightPanel>,
    /// The now-playing panel is wanted: it comes back when the queue or audio panel is closed.
    pub now_playing_open: bool,
    pub right_width: f64,
    pub zoom: f64,
    /// The miniplayer stays above other windows.
    pub mini_on_top: bool,
    /// The normal window; `None` until it was placed once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowGeometry>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            library_width: 340.0,
            library_collapsed: false,
            right_panel: Some(RightPanel::NowPlaying),
            now_playing_open: true,
            right_width: 340.0,
            zoom: 1.0,
            mini_on_top: true,
            window: None,
        }
    }
}

impl Layout {
    pub fn load(persist: &Persist) -> Self {
        if let Some((state, version)) = persist.read_state(FILE, KEY) {
            return Self::from_saved(&migrate(state, version));
        }
        Self::from_version_1(persist)
    }

    /// Version 1 kept this in its WebView, the miniplayer's switch apart from the rest.
    fn from_version_1(persist: &Persist) -> Self {
        let mut layout = persist
            .read_webview_state(KEY)
            .map(|(state, version)| Self::from_saved(&migrate(state, version)))
            .unwrap_or_default();
        if let Some((state, _)) = persist.read_webview_state("musify.player-view") {
            layout.mini_on_top = state["miniOnTop"].as_bool().unwrap_or(layout.mini_on_top);
        }
        layout
    }

    pub fn save(&self, persist: &Persist) {
        persist.write_state(FILE, KEY, self, VERSION);
    }

    /// Value by value: a missing or unreadable one keeps its default.
    fn from_saved(state: &Value) -> Self {
        let mut layout = Self::default();
        let number = |key: &str| state.get(key).and_then(Value::as_f64);
        let flag = |key: &str| state.get(key).and_then(Value::as_bool);
        if let Some(width) = number("libraryWidth") {
            layout.library_width = width.clamp(LIBRARY_MIN_WIDTH, LIBRARY_MAX_WIDTH);
        }
        if let Some(collapsed) = flag("libraryCollapsed") {
            layout.library_collapsed = collapsed;
        }
        // A saved `null` means closed, which is not the same as nothing saved.
        if let Some(saved) = state.get("rightPanel")
            && let Ok(panel) = Option::<RightPanel>::deserialize(saved)
        {
            layout.right_panel = panel;
        }
        if let Some(open) = flag("nowPlayingOpen") {
            layout.now_playing_open = open;
        }
        if let Some(width) = number("rightWidth") {
            layout.set_right_width(width);
        }
        if let Some(zoom) = number("zoom") {
            layout.set_zoom(zoom);
        }
        if let Some(on_top) = flag("miniOnTop") {
            layout.mini_on_top = on_top;
        }
        layout.window = state
            .get("window")
            .and_then(|saved| WindowGeometry::deserialize(saved).ok())
            .filter(|w| w.width > 0.0 && w.height > 0.0);
        layout
    }

    /// Dragging well below the minimum collapses the library to its icon rail.
    pub fn set_library_width(&mut self, width: f64) {
        if width < LIBRARY_MIN_WIDTH - 80.0 {
            self.library_collapsed = true;
        } else {
            self.library_collapsed = false;
            self.library_width = width.clamp(LIBRARY_MIN_WIDTH, LIBRARY_MAX_WIDTH);
        }
    }

    pub fn toggle_library(&mut self) {
        self.library_collapsed = !self.library_collapsed;
    }

    /// Opens the panel, or closes it when it is already open.
    pub fn toggle_right_panel(&mut self, panel: RightPanel) {
        if panel == RightPanel::NowPlaying {
            let open = self.right_panel != Some(RightPanel::NowPlaying);
            self.now_playing_open = open;
            self.right_panel = open.then_some(RightPanel::NowPlaying);
        } else if self.right_panel == Some(panel) {
            self.right_panel = self.now_playing_open.then_some(RightPanel::NowPlaying);
        } else {
            self.right_panel = Some(panel);
        }
    }

    /// Closes the open panel (the close button): back to now playing, unless that one is closed.
    pub fn close_right_panel(&mut self) {
        if let Some(panel) = self.right_panel {
            self.toggle_right_panel(panel);
        }
    }

    pub fn set_right_panel(&mut self, panel: Option<RightPanel>) {
        self.right_panel = panel;
    }

    pub fn set_right_width(&mut self, width: f64) {
        self.right_width = width.clamp(RIGHT_MIN_WIDTH, RIGHT_MAX_WIDTH);
    }

    pub fn set_zoom(&mut self, zoom: f64) {
        self.zoom = zoom.clamp(ZOOM_LEVELS[0], ZOOM_LEVELS[ZOOM_LEVELS.len() - 1]);
    }

    pub fn zoom_in(&mut self) {
        let next = (zoom_index(self.zoom) + 1).min(ZOOM_LEVELS.len() - 1);
        self.zoom = ZOOM_LEVELS[next];
    }

    pub fn zoom_out(&mut self) {
        self.zoom = ZOOM_LEVELS[zoom_index(self.zoom).saturating_sub(1)];
    }

    /// Keeps the geometry of the normal window. The full screen and the miniplayer are not saved,
    /// so the app never starts small or pinned on top.
    pub fn remember_window(&mut self, view: PlayerView, window: WindowGeometry) {
        if view == PlayerView::Shell && window.width > 0.0 && window.height > 0.0 {
            self.window = Some(window);
        }
    }

    /// The window to open at startup; one that is too small gets the default size again.
    pub fn startup_window(&self) -> Option<WindowGeometry> {
        let mut window = self.window?;
        if window.width < SHELL_MIN_SIZE.0 || window.height < SHELL_MIN_SIZE.1 {
            (window.width, window.height) = SHELL_DEFAULT_SIZE;
        }
        Some(window)
    }
}

/// The position of a zoom in `ZOOM_LEVELS`; an unknown one counts as 100 %.
fn zoom_index(zoom: f64) -> usize {
    ZOOM_LEVELS
        .iter()
        .position(|z| (z - zoom).abs() < 0.001)
        .unwrap_or(3)
}

/// v1: the output panel became the audio panel, and the now-playing panel got its own button. A
/// panel closed before could not be reopened, so it is shown again.
fn migrate(mut state: Value, version: u32) -> Value {
    if version < 1
        && let Some(saved) = state.as_object_mut()
    {
        let panel = saved.get("rightPanel").and_then(Value::as_str);
        let renamed = match panel {
            Some("devices") => Some("audio"),
            None | Some("") => Some("nowPlaying"),
            Some(_) => None,
        };
        if let Some(panel) = renamed {
            saved.insert("rightPanel".to_owned(), panel.into());
        }
        saved.insert("nowPlayingOpen".to_owned(), true.into());
    }
    state
}

/// What the window shows: the normal app, the full-screen player or the miniplayer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerView {
    #[default]
    Shell,
    Fullscreen,
    Mini,
}

/// What the window has to do for a change of view, in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowCommand {
    Fullscreen(bool),
    Maximize,
    Unmaximize,
    /// Width and height.
    MinSize(f64, f64),
    /// Width and height.
    Size(f64, f64),
    Position(f64, f64),
    AlwaysOnTop(bool),
}

/// The current view. Not saved: the app always starts in the normal window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerViewState {
    view: PlayerView,
    /// The window before the miniplayer shrank it.
    before_mini: Option<WindowGeometry>,
}

impl PlayerViewState {
    pub fn view(&self) -> PlayerView {
        self.view
    }

    pub fn open_fullscreen(&mut self) -> Vec<WindowCommand> {
        let mut commands = Vec::new();
        if self.view == PlayerView::Mini {
            self.restore_from_mini(&mut commands);
        }
        self.view = PlayerView::Fullscreen;
        commands.push(WindowCommand::Fullscreen(true));
        commands
    }

    /// `current` is the normal window, which `back_to_shell` restores; `on_top` is
    /// `Layout::mini_on_top`.
    pub fn open_mini(&mut self, current: WindowGeometry, on_top: bool) -> Vec<WindowCommand> {
        let mut commands = Vec::new();
        match self.view {
            // Opening it again would remember the small window as the normal one.
            PlayerView::Mini => return commands,
            PlayerView::Fullscreen => commands.push(WindowCommand::Fullscreen(false)),
            PlayerView::Shell => {}
        }
        self.view = PlayerView::Mini;
        self.before_mini = Some(current);
        if current.maximized {
            commands.push(WindowCommand::Unmaximize);
        }
        commands.extend([
            WindowCommand::MinSize(MINI_MIN_SIZE.0, MINI_MIN_SIZE.1),
            WindowCommand::Size(MINI_SIZE.0, MINI_SIZE.1),
            WindowCommand::AlwaysOnTop(on_top),
        ]);
        commands
    }

    /// Back to the normal app from full screen or the miniplayer.
    pub fn back_to_shell(&mut self) -> Vec<WindowCommand> {
        let mut commands = Vec::new();
        match self.view {
            PlayerView::Fullscreen => commands.push(WindowCommand::Fullscreen(false)),
            PlayerView::Mini => self.restore_from_mini(&mut commands),
            PlayerView::Shell => {}
        }
        self.view = PlayerView::Shell;
        commands
    }

    /// The command for a changed `Layout::mini_on_top`, if the miniplayer is open.
    pub fn on_top_changed(&self, on_top: bool) -> Option<WindowCommand> {
        (self.view == PlayerView::Mini).then_some(WindowCommand::AlwaysOnTop(on_top))
    }

    fn restore_from_mini(&mut self, commands: &mut Vec<WindowCommand>) {
        commands.extend([
            WindowCommand::AlwaysOnTop(false),
            WindowCommand::MinSize(SHELL_MIN_SIZE.0, SHELL_MIN_SIZE.1),
        ]);
        let Some(saved) = self.before_mini.take() else {
            commands.push(WindowCommand::Size(
                SHELL_DEFAULT_SIZE.0,
                SHELL_DEFAULT_SIZE.1,
            ));
            return;
        };
        commands.extend([
            WindowCommand::Size(saved.width, saved.height),
            WindowCommand::Position(saved.x, saved.y),
        ]);
        if saved.maximized {
            commands.push(WindowCommand::Maximize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(width: f64, height: f64, maximized: bool) -> WindowGeometry {
        WindowGeometry {
            x: 10.0,
            y: 20.0,
            width,
            height,
            maximized,
        }
    }

    #[test]
    fn closing_a_panel_goes_back_to_now_playing_unless_that_is_closed() {
        let mut layout = Layout::default();
        layout.toggle_right_panel(RightPanel::Queue);
        assert_eq!(layout.right_panel, Some(RightPanel::Queue));
        layout.close_right_panel();
        assert_eq!(layout.right_panel, Some(RightPanel::NowPlaying));

        layout.close_right_panel();
        assert_eq!(layout.right_panel, None);
        assert!(!layout.now_playing_open);
        layout.toggle_right_panel(RightPanel::Audio);
        layout.close_right_panel();
        assert_eq!(layout.right_panel, None);
        layout.close_right_panel();
        assert_eq!(layout.right_panel, None);

        layout.toggle_right_panel(RightPanel::NowPlaying);
        assert_eq!(layout.right_panel, Some(RightPanel::NowPlaying));
        assert!(layout.now_playing_open);
    }

    #[test]
    fn dragging_far_below_the_minimum_collapses_the_library() {
        let mut layout = Layout::default();
        layout.set_library_width(250.0);
        assert!(!layout.library_collapsed);
        assert_eq!(layout.library_width, LIBRARY_MIN_WIDTH);
        layout.set_library_width(199.0);
        assert!(layout.library_collapsed);
        assert_eq!(layout.library_width, LIBRARY_MIN_WIDTH);
        layout.set_library_width(900.0);
        assert!(!layout.library_collapsed);
        assert_eq!(layout.library_width, LIBRARY_MAX_WIDTH);
        layout.set_right_width(10.0);
        assert_eq!(layout.right_width, RIGHT_MIN_WIDTH);
    }

    #[test]
    fn zooms_in_fixed_steps() {
        let mut layout = Layout::default();
        layout.set_zoom(0.8);
        assert_eq!(layout.zoom, 0.8);
        layout.zoom_out();
        layout.zoom_out();
        assert_eq!(layout.zoom, 0.7);
        layout.set_zoom(9.0);
        assert_eq!(layout.zoom, 1.3);
        layout.zoom_in();
        assert_eq!(layout.zoom, 1.3);
        // A value between the steps counts as 100 %.
        layout.set_zoom(0.85);
        layout.zoom_in();
        assert_eq!(layout.zoom, 1.1);
    }

    #[test]
    fn is_saved_and_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        assert_eq!(Layout::load(&persist), Layout::default());
        let layout = Layout {
            library_width: 400.0,
            library_collapsed: true,
            right_panel: None,
            now_playing_open: false,
            right_width: 300.0,
            zoom: 1.2,
            mini_on_top: false,
            window: Some(window(900.0, 700.0, true)),
        };
        layout.save(&persist);
        assert_eq!(Layout::load(&persist), layout);
        let (state, version) = persist.read_state(FILE, KEY).unwrap();
        assert_eq!(version, 1);
        assert_eq!(state["libraryCollapsed"], true);
        assert!(state["rightPanel"].is_null());
    }

    #[test]
    fn migrates_the_first_version() {
        let old = serde_json::json!({ "rightPanel": "devices", "zoom": "big" });
        let layout = Layout::from_saved(&migrate(old, 0));
        assert_eq!(layout.right_panel, Some(RightPanel::Audio));
        assert_eq!(layout.zoom, 1.0);
        let closed = serde_json::json!({ "rightPanel": null, "nowPlayingOpen": false });
        let layout = Layout::from_saved(&migrate(closed, 0));
        assert_eq!(layout.right_panel, Some(RightPanel::NowPlaying));
        assert!(layout.now_playing_open);
    }

    #[test]
    fn remembers_only_the_normal_window() {
        let mut layout = Layout::default();
        layout.remember_window(PlayerView::Mini, window(340.0, 400.0, false));
        assert_eq!(layout.startup_window(), None);
        layout.remember_window(PlayerView::Shell, window(700.0, 650.0, false));
        assert_eq!(layout.startup_window(), Some(window(1280.0, 800.0, false)));
    }

    #[test]
    fn the_miniplayer_restores_the_window_it_shrank() {
        let mut state = PlayerViewState::default();
        let commands = state.open_mini(window(1000.0, 700.0, true), true);
        assert_eq!(state.view(), PlayerView::Mini);
        assert_eq!(commands.first(), Some(&WindowCommand::Unmaximize));
        assert_eq!(commands.last(), Some(&WindowCommand::AlwaysOnTop(true)));
        assert!(
            state
                .open_mini(window(340.0, 400.0, false), true)
                .is_empty()
        );
        assert_eq!(
            state.on_top_changed(false),
            Some(WindowCommand::AlwaysOnTop(false))
        );

        assert_eq!(
            state.back_to_shell(),
            [
                WindowCommand::AlwaysOnTop(false),
                WindowCommand::MinSize(800.0, 600.0),
                WindowCommand::Size(1000.0, 700.0),
                WindowCommand::Position(10.0, 20.0),
                WindowCommand::Maximize,
            ]
        );
        assert_eq!(state.view(), PlayerView::Shell);
        assert_eq!(state.on_top_changed(false), None);
    }

    #[test]
    fn switches_between_full_screen_and_miniplayer() {
        let mut state = PlayerViewState::default();
        assert_eq!(state.open_fullscreen(), [WindowCommand::Fullscreen(true)]);
        let commands = state.open_mini(window(1000.0, 700.0, false), false);
        assert_eq!(commands.first(), Some(&WindowCommand::Fullscreen(false)));
        let commands = state.open_fullscreen();
        assert_eq!(commands.first(), Some(&WindowCommand::AlwaysOnTop(false)));
        assert_eq!(commands.last(), Some(&WindowCommand::Fullscreen(true)));
        assert_eq!(state.back_to_shell(), [WindowCommand::Fullscreen(false)]);
        assert!(state.back_to_shell().is_empty());
    }

    #[test]
    fn the_layout_of_version_1_is_taken_over_once() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        persist.write(
            "webview.json",
            "localStorage",
            &serde_json::json!({
                "musify.layout": r#"{"state":{"libraryWidth":400,"zoom":1.2},"version":1}"#,
                "musify.player-view": r#"{"state":{"miniOnTop":false},"version":0}"#,
            }),
        );
        let mut layout = Layout::load(&persist);
        assert_eq!((layout.library_width, layout.zoom), (400.0, 1.2));
        assert!(!layout.mini_on_top);

        layout.set_zoom(0.9);
        layout.save(&persist);
        assert_eq!(Layout::load(&persist).zoom, 0.9);
    }
}
