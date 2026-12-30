//! Downloading from pages, rows and menus.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, div};
use musify_core::downloads::{
    CollectionKind, CollectionSpec, DownloadError, DownloadState, percent,
};
use musify_core::i18n::{t, t_with};
use musify_core::model::Track;
use musify_core::player::Provider;
use musify_ui::*;

use super::downloaded_glyph;
use crate::state::data::error_text;
use crate::state::{AppState as _, Services, background};

/// What to tell the user about a failed download.
pub fn download_error(error: &DownloadError) -> String {
    match error {
        DownloadError::Provider(error) => error_text(error),
        DownloadError::Busy => t("downloads.storage.moveBusy"),
        other => other.to_string(),
    }
}

/// Changes downloads in the background; failures become a message.
pub fn change_downloads<T: Send + 'static>(
    cx: &mut App,
    change: impl FnOnce(&Services, &Provider) -> Result<T, DownloadError> + Send + 'static,
    done: impl FnOnce(T, &mut App) + 'static,
) {
    let Some(provider) = cx.provider() else {
        return;
    };
    let services = cx.services().clone();
    background(
        cx,
        move || change(&services, &provider),
        move |result, cx| {
            match result {
                Ok(value) => done(value, cx),
                Err(error) => {
                    let message = download_error(&error).into();
                    toast_error(t_with("downloads.error", &[("message", message)]), cx);
                }
            }
            cx.touch();
        },
    );
}

/// The download button in the header of an album, a playlist or the favorites: an arrow, a ring that
/// fills while downloading, a filled circle once everything is on this computer. Another click
/// cancels or removes. `spec` is what gets downloaded.
pub fn download_button(
    kind: CollectionKind,
    item_id: &str,
    spec: impl Fn() -> CollectionSpec + 'static,
    cx: &App,
) -> IconButton {
    let server = cx.server_id();
    let status = cx
        .services()
        .downloads
        .collection_status(server, kind, item_id);
    let downloading = status.registered && status.active > 0;
    let failed = status.registered && !downloading && status.failed > 0;
    let downloaded = status.registered && !downloading && !failed;
    let offline = cx.is_offline();

    let label = if downloading {
        let percent = percent(status.progress).into();
        t_with("downloads.toggle.downloading", &[("percent", percent)])
    } else if failed {
        t("downloads.toggle.failed")
    } else if downloaded {
        t("downloads.toggle.downloaded")
    } else if offline {
        t("downloads.toggle.needsConnection")
    } else {
        t("downloads.toggle.download")
    };
    let button = IconButton::new("download", Icon::CircleArrowDown, label)
        .size(40.)
        .icon_size(28.)
        .disabled(offline && !status.registered);
    let button = if downloading {
        let progress = status.progress as f32;
        button.content(move |_| ProgressRing::new("download-progress", progress, 28.))
    } else if failed {
        button.content(|scale| {
            icon(Icon::CircleAlert)
                .size(28.)
                .color(theme::danger())
                .scale(scale)
        })
    } else if downloaded {
        let accent = cx.accent();
        button.content(move |scale| downloaded_glyph(28., scale, accent))
    } else {
        button
    };
    let item_id = item_id.to_owned();
    button.on_click(move |_, _, cx| {
        if downloading || downloaded {
            let item_id = item_id.clone();
            change_downloads(
                cx,
                move |services, provider| {
                    let server = &provider.server().id;
                    let downloads = &services.downloads;
                    downloads.remove_collection_download(server, kind, &item_id)
                },
                move |(), cx| {
                    let message = if downloading {
                        "downloads.cancelled"
                    } else {
                        "downloads.removed"
                    };
                    toast(t(message), cx);
                },
            );
        } else {
            let spec = spec();
            change_downloads(
                cx,
                move |services, provider| {
                    services.downloads.download_collection(&**provider, &spec)
                },
                |(), cx| toast(t("downloads.started"), cx),
            );
        }
    })
}

/// The mark in track rows: an accent circle for downloaded tracks, a muted arrow while waiting.
pub fn download_mark(track_id: &str, cx: &App) -> Option<AnyElement> {
    let state = cx.services().downloads.state_of(cx.server_id(), track_id)?;
    let mark = div().id("downloaded").flex_none();
    match state {
        DownloadState::Done => Some(
            mark.tip(t("downloads.indicator.done"))
                .child(downloaded_glyph(16., 1., cx.accent()))
                .into_any_element(),
        ),
        DownloadState::Queued | DownloadState::Downloading => Some(
            mark.tip(t("downloads.indicator.pending"))
                .child(icon(Icon::CircleArrowDown).size(16.).color(theme::muted()))
                .into_any_element(),
        ),
        DownloadState::Failed => None,
    }
}

/// "Download", or "Remove download" when all these tracks are downloaded.
pub(super) fn menu_item(tracks: &[Arc<Track>], cx: &App) -> MenuItem {
    let is_done = |track: &Arc<Track>, cx: &App| {
        let state = cx.services().downloads.state_of(cx.server_id(), &track.id);
        state == Some(DownloadState::Done)
    };
    if !tracks.is_empty() && tracks.iter().all(|track| is_done(track, cx)) {
        let ids: Vec<String> = tracks.iter().map(|track| track.id.clone()).collect();
        return MenuItem::new(t("downloads.menu.remove"))
            .icon(icon(Icon::CircleX))
            .on_select(move |_, cx| {
                let ids = ids.clone();
                change_downloads(
                    cx,
                    move |services, provider| {
                        let server = &provider.server().id;
                        services.downloads.remove_track_downloads(server, &ids)
                    },
                    |result, cx| {
                        if !result.removed.is_empty() {
                            let count = result.removed.len().into();
                            toast(t_with("downloads.menu.removed", &[("count", count)]), cx);
                        } else if !result.kept.is_empty() {
                            toast(t("downloads.menu.kept"), cx);
                        }
                    },
                );
            });
    }
    let missing: Vec<Arc<Track>> = tracks
        .iter()
        .filter(|track| !is_done(track, cx))
        .cloned()
        .collect();
    let offline = cx.is_offline();
    MenuItem::new(t("downloads.menu.download"))
        .icon(icon(Icon::CircleArrowDown))
        .disabled(offline)
        .with_tip_if(offline)
        .on_select(move |_, cx| {
            let missing = missing.clone();
            let count = missing.len();
            change_downloads(
                cx,
                move |services, provider| services.downloads.download_tracks(&**provider, &missing),
                move |(), cx| {
                    let count = count.into();
                    toast(t_with("downloads.menu.started", &[("count", count)]), cx);
                },
            );
        })
}

/// The hint on everything that needs the server.
pub(super) trait OfflineTip {
    fn with_tip_if(self, offline: bool) -> Self;
}

impl OfflineTip for MenuItem {
    fn with_tip_if(self, offline: bool) -> Self {
        if offline {
            self.tip(t("downloads.offline.unavailable"))
        } else {
            self
        }
    }
}
