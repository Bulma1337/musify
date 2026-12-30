//! Musify, a desktop music player for Navidrome, Subsonic and Jellyfin.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "shots")]
mod gallery;
mod library;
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

use shell::Shell;

fn main() {
    #[cfg(feature = "shots")]
    if shots::requested() {
        return shots::run();
    }
    gpui_platform::application()
        .with_assets(musify_ui::assets::Assets)
        .run(|cx| {
            gpui_component::init(cx);
            state::start(cx);
            cx.on_app_quit(|cx| {
                state::shut_down(cx);
                async {}
            })
            .detach();
            open_window(cx);
        });
}

fn window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(state::window::startup_bounds(cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Musify".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn open_window(cx: &mut App) {
    let options = window_options(cx);
    let opened = cx.open_window(options, |window, cx| {
        state::window::opened(window, cx);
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
