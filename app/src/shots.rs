//! `--shots <folder> <name>…`: draws pages into picture files, without anybody at the screen.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{AnyWindowHandle, AsyncApp, Entity, Window};

use crate::gallery::Gallery;

pub async fn wait(cx: &AsyncApp, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

fn save(window: &mut Window, path: &PathBuf) {
    let saved = window
        .render_to_image()
        .and_then(|image| image.save(path).map_err(Into::into));
    match saved {
        Ok(()) => println!("saved {}", path.display()),
        Err(error) => eprintln!("{}: {error:#}", path.display()),
    }
}

pub async fn gallery(
    dir: PathBuf,
    names: Vec<String>,
    window: AnyWindowHandle,
    view: Entity<Gallery>,
    cx: &mut AsyncApp,
) {
    std::fs::create_dir_all(&dir).ok();
    wait(cx, 600).await;
    for name in names {
        let what = name.clone();
        window
            .update(cx, |_, window, cx| {
                musify_ui::close_menu(window, cx);
                view.update(cx, |view, cx| view.open(&what, window, cx));
            })
            .ok();
        wait(cx, 700).await;
        let path = dir.join(format!("{name}.png"));
        window.update(cx, |_, window, _| save(window, &path)).ok();
    }
    cx.update(|cx| cx.quit());
}
