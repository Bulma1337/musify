//! Musify, a desktop music player for Navidrome, Subsonic and Jellyfin.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(feature = "shots")]
mod gallery;
#[cfg(feature = "shots")]
mod shots;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px,
    size,
};
use gpui_component::Root;
use musify_ui::{TypeExt as _, overlay, theme};

struct Shell {
    #[cfg(feature = "shots")]
    gallery: Entity<gallery::Gallery>,
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .size_full()
            .p(px(8.))
            .bg(theme::backdrop())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .type_px(14., 21.);
        #[cfg(feature = "shots")]
        let page = page.child(
            div()
                .size_full()
                .rounded(px(8.))
                .bg(theme::surface())
                .child(self.gallery.clone()),
        );
        page.child(overlay::layer(cx))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    gpui_platform::application()
        .with_assets(musify_ui::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            theme::init("glut", 1., cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1280.), px(800.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Musify".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                focus: args.is_empty(),
                ..Default::default()
            };
            let shell: std::rc::Rc<std::cell::RefCell<Option<Entity<Shell>>>> = Default::default();
            let made = shell.clone();
            let task = cx.open_window(options, move |window, cx| {
                let view = cx.new(|cx| {
                    let _ = (&window, &cx);
                    Shell {
                        #[cfg(feature = "shots")]
                        gallery: cx.new(|cx| gallery::Gallery::new(window, cx)),
                    }
                });
                *made.borrow_mut() = Some(view.clone());
                cx.new(|cx| Root::new(view, window, cx))
            });
            cx.spawn(async move |cx| {
                let Ok(window) = task.await else { return };
                let _ = (&window, &shell, &args);
                #[cfg(feature = "shots")]
                if args.first().is_some_and(|flag| flag == "--gallery") {
                    let view = shell
                        .borrow()
                        .as_ref()
                        .map(|shell| cx.update(|cx| shell.read(cx).gallery.clone()));
                    if let Some(view) = view {
                        let names = args[2..].to_vec();
                        shots::gallery(args[1].clone().into(), names, window.into(), view, cx)
                            .await;
                    }
                }
            })
            .detach();
        });
}
