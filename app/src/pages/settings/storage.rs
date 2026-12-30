//! Downloads folder, storage space and the streaming cache.

use std::path::PathBuf;

use crossbeam_channel::Receiver;
use futures::StreamExt as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Global, PathPromptOptions, Role, SharedString, Window, div,
    relative,
};
use musify_core::downloads::{DownloadError, DownloadEvent, MoveProgress, StorageInfo};
use musify_core::i18n::format::format_bytes;
use musify_core::i18n::{t, t_with};
use musify_core::io;
use musify_core::settings::CACHE_LIMITS_GB;
use musify_ui::motion::QUICK;
use musify_ui::*;

use crate::pages::downloads::download_message;
use crate::state::{self, AppState as _, background};

/// What all instances of the section share: the settings and the downloads page each have one, and a
/// move started in one must show (and lock the buttons) in the other.
#[derive(Default)]
struct Shared {
    moving: Option<MoveProgress>,
    /// Counts changes made here, so that every instance reads the sizes again.
    changes: u64,
}

impl Global for Shared {}

/// The section "Storage" of the settings.
pub struct StorageSettings {
    info: Option<StorageInfo>,
    cache_bytes: Option<u64>,
    clearing: bool,
    events: Receiver<DownloadEvent>,
    /// Number of changes and server the sizes were read for; `None` reads them again.
    read_for: Option<(u64, String)>,
    /// Finished downloads and whether any are running, as of the last event.
    downloaded: (usize, bool),
}

impl StorageSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        // A page that is returned to must not show the sizes of last time.
        state::on_navigate(cx, |this: &mut Self, cx| {
            this.read_for = None;
            cx.notify();
        });
        Self {
            info: None,
            cache_bytes: None,
            clearing: false,
            events: cx.services().downloads.subscribe(),
            read_for: None,
            downloaded: (0, false),
        }
    }

    /// Reads the sizes again when a download finished or was removed, not on every progress step.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let events = self.events.try_iter().count();
        let changes = cx.try_global::<Shared>().map_or(0, |shared| shared.changes);
        let server = cx.server_id().to_owned();
        let now = Some((changes, server.clone()));
        let mut stale = self.read_for != now;
        if events > 0 || stale {
            let downloads = &cx.services().downloads;
            let downloaded = (downloads.summary(&server).done, downloads.is_busy());
            stale |= downloaded != self.downloaded;
            self.downloaded = downloaded;
        }
        if !stale {
            return;
        }
        self.read_for = now;
        let services = cx.services().clone();
        let this = cx.entity().downgrade();
        background(
            cx,
            move || {
                let info = services.downloads.storage_info();
                (info, services.engine.cache_size())
            },
            move |(info, cache), cx| {
                // The view may be gone by now.
                let _ = this.update(cx, |this, cx| {
                    match info {
                        Ok(info) => this.info = Some(info),
                        Err(e) => log::warn!("could not read the storage sizes: {e}"),
                    }
                    this.cache_bytes = Some(cache);
                    cx.notify();
                });
            },
        );
    }

    fn change_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            // The view may be gone by now; then nothing is moved.
            let _ = this.update(cx, |this, cx| this.move_to(dir, cx));
        })
        .detach();
    }

    fn move_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.info.as_ref().is_some_and(|info| info.dir == dir) || moving(cx).is_some() {
            return;
        }
        set_moving(
            Some(MoveProgress {
                moved_bytes: 0,
                total_bytes: 0,
                moved_files: 0,
                total_files: 0,
                done: false,
            }),
            cx,
        );
        let downloads = cx.services().downloads.clone();
        // `Ok` is a step of the way, `Err` carries how it ended.
        let (sender, mut steps) = futures::channel::mpsc::unbounded();
        io::run(move || {
            let result = downloads.move_folder(&dir, &mut |step| {
                let _ = sender.unbounded_send(Ok(step));
            });
            let _ = sender.unbounded_send(Err(result));
        });
        // Not tied to this view: the move is reported even if the page was closed meanwhile.
        cx.spawn(async move |_, cx| {
            while let Some(step) = steps.next().await {
                cx.update(|cx| match step {
                    Ok(progress) => set_moving(Some(progress), cx),
                    Err(result) => moved(result, cx),
                });
            }
        })
        .detach();
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        self.clearing = true;
        cx.notify();
        let engine = cx.services().engine.clone();
        let this = cx.entity().downgrade();
        background(
            cx,
            move || engine.clear_cache(),
            move |result, cx| {
                match result {
                    Ok(()) => toast(t("downloads.storage.cacheCleared"), cx),
                    Err(e) => toast_error(e.to_string(), cx),
                }
                let _ = this.update(cx, |this, cx| {
                    this.clearing = false;
                    cx.notify();
                });
                sizes_changed(cx);
            },
        );
    }

    fn folder_row(&self, is_moving: bool, cx: &mut Context<Self>) -> Div {
        let dir = self.info.as_ref().map(|info| info.dir.clone());
        let busy = self.info.as_ref().is_some_and(|info| info.busy);
        let shown: SharedString = match &dir {
            Some(dir) => dir.display().to_string().into(),
            None => "…".into(),
        };
        let change = Button::new("change-folder", t("downloads.storage.change"))
            .secondary()
            .size(ButtonSize::Sm)
            .disabled(is_moving || dir.is_none() || busy)
            .on_click(cx.listener(|this, _, _, cx| this.change_folder(cx)));
        // The tooltip says why the button is off; the button itself can't have one then.
        let change = div()
            .id("change-folder-tip")
            .child(change)
            .when(busy, |this| this.tip(t("downloads.storage.moveBusy")));
        let open = Button::new("open-folder", t("downloads.storage.open"))
            .ghost()
            .size(ButtonSize::Sm)
            .disabled(dir.is_none())
            .on_click(move |_, _, cx| {
                if let Some(dir) = &dir {
                    cx.reveal_path(dir);
                }
            });
        row(
            t("downloads.storage.folder"),
            Some(shown.into_any_element()),
            vec![change.into_any_element(), open.into_any_element()],
        )
    }

    fn downloads_row(&self, is_moving: bool) -> Div {
        let text = match &self.info {
            Some(info) => {
                let count = (info.track_count as usize).into();
                let detail = t_with("downloads.storage.downloadsDetail", &[("count", count)]);
                format!("{} • {detail}", format_bytes(info.downloads_bytes))
            }
            None => "…".to_owned(),
        };
        let nothing = self
            .info
            .as_ref()
            .is_none_or(|info| info.track_count == 0 && info.downloads_bytes == 0);
        let remove = Button::new("remove-all", t("downloads.storage.removeAll"))
            .secondary()
            .size(ButtonSize::Sm)
            .disabled(is_moving || nothing)
            .on_click(|_, window, cx| ask_to_remove_all(window, cx));
        row(
            t("downloads.storage.downloads"),
            Some(text.into_any_element()),
            vec![remove.into_any_element()],
        )
    }

    fn cache_row(&self, cx: &mut Context<Self>) -> Div {
        let size = self
            .cache_bytes
            .map_or_else(|| "…".to_owned(), format_bytes);
        let text = div()
            .child(div().child(size))
            .child(div().mt(u(4.)).child(t("downloads.storage.cacheHint")));
        let clear = Button::new("clear-cache", t("downloads.storage.clearCache"))
            .secondary()
            .size(ButtonSize::Sm)
            .loading(self.clearing)
            .on_click(cx.listener(|this, _, _, cx| this.clear_cache(cx)));
        row(
            t("downloads.storage.cache"),
            Some(text.into_any_element()),
            vec![clear.into_any_element()],
        )
    }
}

impl Render for StorageSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(cx);
        let progress = moving(cx);
        let is_moving = progress.is_some();

        let mut rows = vec![self.folder_row(is_moving, cx).into_any_element()];
        if let Some(progress) = &progress {
            rows.push(move_bar(progress, window, cx).into_any_element());
        }
        rows.push(self.downloads_row(is_moving).into_any_element());
        rows.push(self.cache_row(cx).into_any_element());
        rows.push(limit_row(window, cx).into_any_element());

        let rows = rows.into_iter().enumerate().map(|(i, row)| {
            div()
                .when(i > 0, |this| {
                    this.border_t_1().border_color(theme::divider())
                })
                .child(row)
        });
        div()
            .py(u(24.))
            .child(
                div()
                    .type_2xl()
                    .bold()
                    .tight()
                    .child(t("downloads.storage.title")),
            )
            .child(div().mt(u(8.)).flex().flex_col().children(rows))
    }
}

fn moving(cx: &App) -> Option<MoveProgress> {
    cx.try_global::<Shared>()
        .and_then(|shared| shared.moving.clone())
}

fn set_moving(progress: Option<MoveProgress>, cx: &mut App) {
    cx.default_global::<Shared>().moving = progress;
    cx.touch();
}

fn sizes_changed(cx: &mut App) {
    cx.default_global::<Shared>().changes += 1;
    cx.touch();
}

/// The end of a move, however it went.
fn moved(result: Result<(), DownloadError>, cx: &mut App) {
    match result {
        Ok(()) => toast(t("downloads.storage.moved"), cx),
        Err(DownloadError::Busy) => toast_error(t("downloads.storage.moveBusy"), cx),
        Err(e) => {
            let message = download_message(&e).into();
            toast_error(
                t_with("downloads.storage.moveFailed", &[("message", message)]),
                cx,
            );
        }
    }
    set_moving(None, cx);
    sizes_changed(cx);
}

fn ask_to_remove_all(window: &mut Window, cx: &mut App) {
    let question = Confirm {
        title: t("downloads.storage.removeAllTitle").into(),
        text: t("downloads.storage.removeAllBody").into(),
        cancel: t("downloads.storage.cancel").into(),
        confirm: t("downloads.storage.removeAll").into(),
        danger: true,
    };
    confirm(question, window, cx, |_, cx| {
        let downloads = cx.services().downloads.clone();
        background(
            cx,
            move || downloads.remove_all(),
            |result, cx| {
                match result {
                    Ok(()) => toast(t("downloads.storage.removeAllDone"), cx),
                    Err(e) => toast_error(download_message(&e), cx),
                }
                sizes_changed(cx);
            },
        );
    });
}

/// Title and explanation on the left, the controls on the right; below when there is no room.
fn row(title: String, description: Option<AnyElement>, controls: Vec<AnyElement>) -> Div {
    let texts = div()
        .flex_1()
        .flex_basis(u(256.))
        .min_w_0()
        .child(div().bold().child(title))
        .children(description.map(|text| {
            div()
                .mt(u(2.))
                .type_sm()
                .text_color(theme::subdued())
                .child(text)
        }));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(u(24.))
        .gap_y(u(12.))
        .py(u(16.))
        .child(texts)
        .child(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(u(8.))
                .children(controls),
        )
}

/// How far the move is, 0…1; the bar goes by bytes, the text by files.
fn move_fraction(progress: &MoveProgress) -> f32 {
    if progress.total_bytes == 0 {
        return 0.;
    }
    (progress.moved_bytes as f64 / progress.total_bytes as f64).clamp(0., 1.) as f32
}

fn move_bar(progress: &MoveProgress, window: &mut Window, cx: &mut App) -> Div {
    let fraction = transition_to("move-bar", move_fraction(progress), QUICK, window, cx);
    let text = t_with(
        "downloads.storage.moving",
        &[
            ("moved", progress.moved_files.into()),
            ("total", progress.total_files.into()),
        ],
    );
    div()
        .py(u(12.))
        .child(
            div()
                .mb(u(8.))
                .type_sm()
                .text_color(theme::subdued())
                .child(text),
        )
        .child(
            div().h(u(6.)).rounded_full().bg(theme::highlight()).child(
                div()
                    .h_full()
                    .w(relative(fraction))
                    .rounded_full()
                    .child(cx.accent().layer(1., 999.)),
            ),
        )
}

/// The size limit of the streaming cache as a row of pills.
fn limit_row(window: &mut Window, cx: &mut App) -> Div {
    let chosen = cx.settings().cache_limit_gb;
    let pills: Vec<AnyElement> = CACHE_LIMITS_GB
        .iter()
        .map(|&gb| {
            let id = ("cache-limit", gb as usize);
            let state = Interaction::new(id, window, cx);
            let on = transition(
                ("cache-limit-on", gb as usize),
                chosen == gb,
                QUICK,
                window,
                cx,
            );
            let label: SharedString =
                t_with("downloads.storage.gigabytes", &[("count", gb.into())]).into();
            let rest = mix(theme::highlight(), theme::press(), state.hover);
            state
                .track(div().id(id))
                .role(Role::RadioButton)
                .aria_label(label.clone())
                .relative()
                .center()
                .h(u(32.))
                .px(u(12.))
                .rounded_full()
                .type_sm()
                .bg(mix(rest, theme::text(), on))
                .text_color(mix(theme::text(), theme::black(1.), on))
                .cursor_pointer()
                .children(state.ring(999., cx))
                .child(label)
                .on_click(move |_, _, cx| {
                    cx.update_settings(|settings| settings.cache_limit_gb = gb);
                })
                .into_any_element()
        })
        .collect();
    let group = div().flex().gap(u(4.)).children(pills);
    row(
        t("downloads.storage.cacheLimit"),
        None,
        vec![group.into_any_element()],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_move_bar_goes_by_bytes() {
        let progress = |moved_bytes, total_bytes| MoveProgress {
            moved_bytes,
            total_bytes,
            moved_files: 0,
            total_files: 3,
            done: false,
        };
        assert_eq!(move_fraction(&progress(0, 0)), 0.);
        assert_eq!(move_fraction(&progress(25, 100)), 0.25);
        assert_eq!(move_fraction(&progress(200, 100)), 1.);
    }
}
