//! The form of the window: normal, full screen or miniplayer, and where it was.

use gpui::{App, Bounds, Pixels, Window, WindowBounds, point, px, size};
use musify_core::layout::{
    PlayerView, PlayerViewState, SHELL_DEFAULT_SIZE, SHELL_MIN_SIZE, WindowCommand, WindowGeometry,
};
use musify_platform::window::{NativeWindow, Placement};
use raw_window_handle::RawWindowHandle;

use super::AppState as _;
use super::layout::{change_view, on_top_command, remember_window};

/// The window for calls the toolkit does not offer. Use it in a spawned task only.
pub fn native(window: &Window) -> Option<NativeWindow> {
    let handle = raw_window_handle::HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Some(NativeWindow::new(handle.hwnd.get())),
        _ => None,
    }
}

fn geometry(window: &Window) -> WindowGeometry {
    let bounds = window.window_bounds();
    let maximized = matches!(bounds, WindowBounds::Maximized(_));
    let rect = bounds.get_bounds();
    WindowGeometry {
        x: f64::from(rect.origin.x / px(1.)),
        y: f64::from(rect.origin.y / px(1.)),
        width: f64::from(rect.size.width / px(1.)),
        height: f64::from(rect.size.height / px(1.)),
        maximized,
    }
}

/// Where the window opens: as it was, if that is still on a screen, else in the middle.
pub fn startup_bounds(cx: &App) -> WindowBounds {
    let saved = cx.layout().startup_window().and_then(|saved| {
        let bounds = Bounds::new(
            point(px(saved.x as f32), px(saved.y as f32)),
            size(px(saved.width as f32), px(saved.height as f32)),
        );
        on_a_screen(&bounds, cx).then_some(if saved.maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        })
    });
    saved.unwrap_or_else(|| {
        let (width, height) = SHELL_DEFAULT_SIZE;
        let size = size(px(width as f32), px(height as f32));
        WindowBounds::Windowed(Bounds::centered(None, size, cx))
    })
}

/// Enough of the title bar is visible to move the window.
fn on_a_screen(bounds: &Bounds<Pixels>, cx: &App) -> bool {
    let grip = Bounds::new(bounds.origin, size(bounds.size.width, px(64.)));
    cx.displays().iter().any(|display| {
        let visible = grip.intersect(&display.bounds());
        visible.size.width >= px(120.) && visible.size.height >= px(24.)
    })
}

/// To be called when the window has opened: from now on its place is remembered.
pub fn opened(window: &mut Window, cx: &mut App) {
    let (width, height) = SHELL_MIN_SIZE;
    run(vec![WindowCommand::MinSize(width, height)], window, cx);
}

/// To be called when the window was moved or resized.
pub fn moved(window: &Window, cx: &mut App) {
    if !window.is_fullscreen() {
        remember_window(cx, geometry(window));
    }
}

pub fn open_fullscreen(window: &mut Window, cx: &mut App) {
    let commands = change_view(cx, |view, _| view.open_fullscreen());
    run(commands, window, cx);
}

pub fn open_mini(window: &mut Window, cx: &mut App) {
    let place = geometry(window);
    let commands = change_view(cx, |view, on_top| view.open_mini(place, on_top));
    run(commands, window, cx);
}

pub fn back_to_shell(window: &mut Window, cx: &mut App) {
    let commands = change_view(cx, |view: &mut PlayerViewState, _| view.back_to_shell());
    run(commands, window, cx);
}

/// Whether the miniplayer stays above other windows.
pub fn set_mini_on_top(on: bool, window: &mut Window, cx: &mut App) {
    cx.update_layout(|layout| layout.mini_on_top = on);
    run(on_top_command(cx).into_iter().collect(), window, cx);
}

/// Carries out the commands, in order.
fn run(commands: Vec<WindowCommand>, window: &mut Window, cx: &mut App) {
    if let Some(WindowCommand::Fullscreen(on)) = commands
        .iter()
        .find(|command| matches!(command, WindowCommand::Fullscreen(_)))
        && window.is_fullscreen() != *on
    {
        window.toggle_fullscreen();
    }
    let Some(native) = native(window) else {
        return;
    };
    let mini = cx.player_view() == PlayerView::Mini;
    // In a task: the calls reach the window's procedure at once, which the toolkit must not be busy
    // with something else for.
    cx.spawn(async move |_| {
        thread_local! {
            /// Exactly where the window was before the miniplayer.
            static BEFORE_MINI: std::cell::Cell<Option<Placement>> =
                const { std::cell::Cell::new(None) };
        }
        let mut back_to = None;
        if mini {
            if commands.len() > 1 {
                BEFORE_MINI.set(native.placement());
            }
        } else {
            back_to = BEFORE_MINI.take();
        }
        for command in commands {
            match command {
                WindowCommand::Fullscreen(_) => {}
                WindowCommand::MinSize(width, height) => native.set_min_size(width, height),
                WindowCommand::AlwaysOnTop(on) => native.set_on_top(on),
                WindowCommand::Unmaximize => native.restore(),
                WindowCommand::Size(width, height) => match back_to {
                    Some(place) => native.set_placement(&place),
                    None => native.set_size(width, height),
                },
                // Both are part of the placement.
                WindowCommand::Position(..) | WindowCommand::Maximize => {}
            }
        }
    })
    .detach();
}
