//! Musify, a desktop music player for Navidrome, Subsonic and Jellyfin.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "shots")]
mod gallery;
mod library;
mod logging;
mod media;
mod pages;
mod panel;
mod player;
mod shell;
#[cfg(feature = "shots")]
mod shots;
mod state;

use gpui::prelude::*;
use gpui::{App, TitlebarOptions, WindowOptions};
use gpui_component::Root;
use musify_core::paths;
use musify_platform::single_instance;

use shell::Shell;
use state::system::{self, Bell, Outside};

fn main() {
    #[cfg(feature = "shots")]
    if shots::requested() {
        return shots::run();
    }
    let (bell, events) = Bell::new();
    let ring = bell.clone();
    let Some(_instance) =
        single_instance::claim(&paths::identifier(), move || ring.ring(Outside::Show))
    else {
        return;
    };
    // Before anything opens a file in the folders.
    paths::move_old_data();
    logging::start(&paths::cache_dir().join("logs"));
    log::info!("Musify {}", env!("CARGO_PKG_VERSION"));
    musify_platform::notify::set_process_id(&paths::identifier());
    // Started by Windows: stays in the corner of the taskbar until the user opens the window.
    let minimized = std::env::args().any(|argument| argument == "--minimized");
    gpui_platform::application()
        .with_assets(musify_ui::assets::Assets)
        .run(move |cx| {
            gpui_component::init(cx);
            state::start(cx);
            cx.on_app_quit(|cx| {
                system::shut_down(cx);
                state::shut_down(cx);
                if let Some(install) = state::updates::install_on_close(cx) {
                    install();
                }
                async {}
            })
            .detach();
            state::updates::start(cx);
            cx.background_spawn(async { paths::remove_browser_data() })
                .detach();
            open_window(!minimized, bell, events, cx);
        });
}

fn window_options(show: bool, cx: &App) -> WindowOptions {
    WindowOptions {
        show,
        focus: show,
        window_bounds: Some(state::window::startup_bounds(cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Musify".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn open_window(show: bool, bell: Bell, events: system::Events, cx: &mut App) {
    let options = window_options(show, cx);
    let opened = cx.open_window(options, move |window, cx| {
        state::window::opened(window, cx);
        system::start(bell, events, window, cx);
        let shell = cx.new(|cx| Shell::new(window, cx));
        cx.new(|cx| Root::new(shell, window, cx))
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opened.await {
            log::error!("the window could not be opened: {error:#}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}
