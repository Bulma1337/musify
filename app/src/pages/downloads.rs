//! Everything that is on this computer, or on its way.

use std::sync::Arc;

use crossbeam_channel::Receiver;
use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, ElementId, Entity, SharedString, Window, div, relative};
use musify_core::downloads::{
    CollectionEntry, CollectionKind, CollectionSnapshot, DownloadEntry, DownloadError,
    DownloadEvent, DownloadState, Downloads, percent,
};
use musify_core::i18n::format::format_bytes;
use musify_core::i18n::{t, t_with};
use musify_core::model::Track;
use musify_core::player::{ContextKind, PlayContext, Provider};
use musify_ui::*;

use crate::media::*;
use crate::pages::settings::StorageSettings;
use crate::state::data::error_text;
use crate::state::{self, AppState as _, Route, background};

/// Most rows of the "in progress" and "failed" lists; the rest is summed up.
const LIST_LIMIT: usize = 50;

/// What the page shows, gathered when the downloads change and not on every frame.
#[derive(Default)]
struct Shown {
    /// Running downloads first, at most [`LIST_LIMIT`].
    active: Vec<DownloadEntry>,
    active_count: usize,
    failed: Vec<DownloadEntry>,
    failed_count: usize,
    collections: Arc<[CollectionEntry]>,
    /// Finished tracks, the newest first.
    tracks: Arc<Vec<Arc<Track>>>,
    done_bytes: u64,
}

impl Shown {
    fn new(entries: Vec<DownloadEntry>, collections: Vec<CollectionEntry>) -> Self {
        let (mut active, mut failed, mut done) = (Vec::new(), Vec::new(), Vec::new());
        for entry in entries {
            match entry.state {
                DownloadState::Queued | DownloadState::Downloading => active.push(entry),
                DownloadState::Failed => failed.push(entry),
                DownloadState::Done => done.push(entry),
            }
        }
        // Stable, so the order of adding stays within both kinds.
        active.sort_by_key(|entry| entry.state != DownloadState::Downloading);
        done.sort_by_key(|entry| entry.added_at);
        let done_bytes = done.iter().map(|entry| entry.size_bytes).sum();
        let tracks = done.into_iter().rev().map(|entry| entry.track).collect();
        let (active_count, failed_count) = (active.len(), failed.len());
        active.truncate(LIST_LIMIT);
        failed.truncate(LIST_LIMIT);
        Self {
            active,
            active_count,
            failed,
            failed_count,
            collections: collections.into(),
            tracks: Arc::new(tracks),
            done_bytes,
        }
    }

    fn is_empty(&self) -> bool {
        self.active_count == 0
            && self.failed_count == 0
            && self.tracks.is_empty()
            && self.collections.is_empty()
    }
}

pub struct DownloadsPage {
    scroll: Scroll,
    events: Receiver<DownloadEvent>,
    /// The server `shown` was gathered for.
    server: Option<String>,
    shown: Shown,
    /// Made with the first drawing: it needs the window.
    storage: Option<Entity<StorageSettings>>,
}

impl DownloadsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            events: cx.services().downloads.subscribe(),
            server: None,
            shown: Shown::default(),
            storage: None,
        }
    }

    fn gather(&mut self, cx: &App) {
        let changed = self.events.try_iter().count() > 0;
        let server = cx.server_id();
        if !changed && self.server.as_deref() == Some(server) {
            return;
        }
        let downloads = &cx.services().downloads;
        self.shown = Shown::new(downloads.entries(server), downloads.collections(server));
        self.server = Some(server.to_owned());
    }
}

impl Render for DownloadsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.gather(cx);
        let storage = self
            .storage
            .get_or_insert_with(|| cx.new(|cx| StorageSettings::new(window, cx)))
            .clone();
        let width = page_width(&self.scroll, window, cx) - 48.;

        let mut sections: Vec<AnyElement> = Vec::new();
        if self.shown.is_empty() {
            sections.push(empty(cx.is_offline()).into_any_element());
        } else {
            sections.extend(self.active(cx));
            sections.extend(self.failed(cx));
            sections.extend(self.collections(width, window, cx));
            sections.extend(self.tracks(width));
        }

        let content = div()
            .px(u(24.))
            .pb(u(40.))
            .child(header(&self.shown, cx))
            .children(sections)
            .child(
                div()
                    .mt(u(32.))
                    .border_t_1()
                    .border_color(theme::divider())
                    .child(storage),
            );
        scroll_area("downloads", &self.scroll).child(content)
    }
}

impl DownloadsPage {
    fn active(&self, cx: &App) -> Option<AnyElement> {
        let count = self.shown.active_count;
        (count > 0).then(|| {
            let list = rows(&self.shown.active, count, cx);
            section(t("downloads.page.active"), Some(count), None, list).into_any_element()
        })
    }

    fn failed(&self, cx: &App) -> Option<AnyElement> {
        let count = self.shown.failed_count;
        (count > 0).then(|| {
            let retry = Button::new("retry-all", t("downloads.retryAll"))
                .secondary()
                .size(ButtonSize::Sm)
                .disabled(cx.is_offline())
                .on_click(|_, _, cx| {
                    with_provider(cx, |downloads, provider| {
                        downloads.retry_all_failed(&**provider)
                    });
                });
            let list = rows(&self.shown.failed, count, cx);
            let action = Some(retry.into_any_element());
            section(t("downloads.page.failed"), Some(count), action, list).into_any_element()
        })
    }

    fn collections(&self, width: f32, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
        let collections = self.shown.collections.clone();
        if collections.is_empty() {
            return None;
        }
        let cards = collections.clone();
        let grid = card_grid(
            "downloaded-collections",
            width,
            collections.len(),
            |i| subtitle(&collections[i]),
            move |i, width, _, _| card(&cards[i], width).into_any_element(),
            window,
            cx,
        )
        .into_any_element();
        let title = t("downloads.page.collections");
        Some(section(title, None, None, grid).into_any_element())
    }

    fn tracks(&self, width: f32) -> Option<AnyElement> {
        let tracks = self.shown.tracks.clone();
        if tracks.is_empty() {
            return None;
        }
        let count = tracks.len();
        let played = tracks.clone();
        let list = TrackList::new(
            "downloaded-tracks",
            tracks,
            &self.scroll,
            width,
            move |index, _, cx| {
                let context = PlayContext::new(ContextKind::Mix, None, &t("downloads.title"));
                let tracks = (*played).clone();
                cx.update_player(|player| player.play_tracks(tracks, index, context));
            },
        )
        .into_any_element();
        let title = t("downloads.page.tracks");
        Some(section(title, Some(count), None, list).into_any_element())
    }
}

/// What to tell the user about a failed change of the downloads.
pub(super) fn download_message(error: &DownloadError) -> String {
    match error {
        DownloadError::Provider(error) => error_text(error),
        DownloadError::Busy => t("downloads.storage.moveBusy"),
        other => other.to_string(),
    }
}

/// Changes downloads in the background; a failure becomes a message.
fn change(cx: &mut App, job: impl FnOnce() -> Result<(), DownloadError> + Send + 'static) {
    background(cx, job, |result, cx| {
        if let Err(error) = result {
            let message = download_message(&error).into();
            toast_error(t_with("downloads.error", &[("message", message)]), cx);
        }
        cx.touch();
    });
}

fn with_provider(
    cx: &mut App,
    job: impl FnOnce(&Downloads, &Provider) -> Result<(), DownloadError> + Send + 'static,
) {
    let Some(provider) = cx.provider() else {
        return;
    };
    let downloads = cx.services().downloads.clone();
    change(cx, move || job(&downloads, &provider));
}

fn header(shown: &Shown, cx: &App) -> Div {
    let accent = cx.accent();
    let count = shown.tracks.len();
    let summary = (count > 0).then(|| {
        let size = format_bytes(shown.done_bytes).into();
        t_with(
            "downloads.page.summary",
            &[("count", count.into()), ("size", size)],
        )
    });
    div()
        .flex()
        .items_end()
        .gap(u(16.))
        .pt(u(40.))
        .pb(u(8.))
        .child(
            div()
                .flex_none()
                .center()
                .size(u(64.))
                .rounded(u(8.))
                .bg(accent.soft())
                .text_color(accent.base)
                .child(icon(Icon::CircleArrowDown).size(36.)),
        )
        .child(
            div()
                .min_w_0()
                .child(
                    div()
                        .type_px(32., 40.)
                        .extrabold()
                        .tight()
                        .child(t("downloads.title")),
                )
                .children(
                    summary.map(|text| div().type_sm().text_color(theme::subdued()).child(text)),
                ),
        )
}

fn empty(offline: bool) -> Div {
    let (title, hint) = if offline {
        (
            "downloads.offline.emptyTitle",
            "downloads.offline.emptyHint",
        )
    } else {
        ("downloads.page.emptyTitle", "downloads.page.emptyHint")
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(12.))
        .py(u(64.))
        .text_center()
        .child(
            icon(Icon::CircleArrowDown)
                .size(48.)
                .stroke(1.5)
                .color(theme::subdued()),
        )
        .child(div().type_2xl().bold().tight().child(t(title)))
        .child(
            div()
                .max_w(u(384.))
                .text_color(theme::subdued())
                .child(t(hint)),
        )
}

/// A titled part of the page, with a count beside the title and a button at the end.
fn section(
    title: String,
    count: Option<usize>,
    action: Option<AnyElement>,
    body: AnyElement,
) -> Div {
    let heading = div()
        .flex()
        .items_baseline()
        .min_w_0()
        .gap(u(8.))
        .child(div().type_2xl().bold().tight().child(title))
        .children(count.map(|count| {
            div()
                .type_base()
                .text_color(theme::subdued())
                .child(count.to_string())
        }));
    div()
        .mt(u(32.))
        .child(
            div()
                .flex()
                .items_end()
                .justify_between()
                .gap(u(16.))
                .mb(u(8.))
                .px(u(16.))
                .child(heading)
                .children(action),
        )
        .child(body)
}

/// The listed entries, and how many more there are.
fn rows(entries: &[DownloadEntry], count: usize, cx: &App) -> AnyElement {
    let rest = count.saturating_sub(entries.len());
    let more = (rest > 0).then(|| {
        let songs = t_with("common.songs", &[("count", rest.into())]);
        div()
            .px(u(16.))
            .py(u(8.))
            .type_sm()
            .text_color(theme::subdued())
            .child(format!("{songs} …"))
    });
    div()
        .children(entries.iter().map(|entry| download_row(entry, cx)))
        .children(more)
        .into_any_element()
}

/// The share of a download that has arrived, 0…1.
fn fraction(entry: &DownloadEntry) -> f64 {
    match entry.bytes_total {
        Some(total) if total > 0 => entry.bytes_done as f64 / total as f64,
        _ => 0.,
    }
}

fn download_row(entry: &DownloadEntry, cx: &App) -> AnyElement {
    let track = &entry.track;
    let id: SharedString = track.id.clone().into();
    let failed = entry.state == DownloadState::Failed;
    let downloading = entry.state == DownloadState::Downloading;
    let done = percent(fraction(entry));
    let status: SharedString = match entry.state {
        DownloadState::Failed => entry
            .error
            .clone()
            .unwrap_or_else(|| t("downloads.state.failed")),
        DownloadState::Downloading => {
            t_with("downloads.state.downloading", &[("percent", done.into())])
        }
        DownloadState::Queued | DownloadState::Done => t("downloads.state.queued"),
    }
    .into();
    let title: SharedString = track.title.clone().into();

    let bar = downloading.then(|| {
        div()
            .flex_none()
            .h(u(4.))
            .w(u(96.))
            .rounded_full()
            .bg(theme::highlight())
            .child(
                div()
                    .h_full()
                    .w(relative(f32::from(done) / 100.))
                    .rounded_full()
                    .child(cx.accent().layer(1., 999.)),
            )
    });
    let text = div().id("status").child(status.clone()).tip(status);
    let text = if failed {
        text.min_w_0().truncate().text_color(theme::danger())
    } else {
        text.flex_none().tabular()
    };

    let retry = failed.then(|| {
        let track_id = id.clone();
        IconButton::new("retry", Icon::RotateCw, t("downloads.retry"))
            .icon_size(16.)
            .disabled(cx.is_offline())
            .on_click(move |_, _, cx| {
                let track_id = track_id.clone();
                with_provider(cx, move |downloads, provider| {
                    downloads.retry(&**provider, &track_id)
                });
            })
    });
    let label = t(if failed {
        "downloads.remove"
    } else {
        "downloads.cancel"
    });
    let track_id = track.id.clone();
    let cancel = IconButton::new("cancel", Icon::X, label).on_click(move |_, _, cx| {
        let downloads = cx.services().downloads.clone();
        let server = cx.server_id().to_owned();
        let ids = [track_id.clone()];
        change(cx, move || downloads.cancel_downloads(&server, &ids));
    });

    div()
        .id(ElementId::from(id))
        .flex()
        .items_center()
        .h(u(56.))
        .gap(u(12.))
        .px(u(16.))
        .rounded(u(4.))
        .hover(|style| style.bg(theme::white(0.1)))
        .child(
            Cover::new(track.cover.as_deref(), 40.)
                .fallback(Fallback::Track)
                .flat(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .id("title")
                        .truncate()
                        .type_base()
                        .tip(title.clone())
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .type_sm()
                        .text_color(theme::subdued())
                        .child(track.artist_line.clone()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .w(u(224.))
                .gap(u(12.))
                .type_sm()
                .text_color(theme::subdued())
                .children(bar)
                .child(text),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(4.))
                .children(retry)
                .child(cancel),
        )
        .into_any_element()
}

/// "Album • artists", "Playlist • 3 songs" or "Collection • 3 songs".
fn subtitle(collection: &CollectionEntry) -> String {
    let songs = || {
        let count = collection.track_ids.len().into();
        t_with("common.songs", &[("count", count)])
    };
    match &collection.snapshot {
        CollectionSnapshot::Album { album } => {
            let kind = t("downloads.page.kindAlbum");
            format!("{kind} • {}", album.album.artist_line)
        }
        CollectionSnapshot::Playlist { .. } => {
            format!("{} • {}", t("downloads.page.kindPlaylist"), songs())
        }
        CollectionSnapshot::Favorites { .. } => {
            format!("{} • {}", t("downloads.page.kindFavorites"), songs())
        }
    }
}

fn card(collection: &CollectionEntry, width: f32) -> MediaCard {
    let item = collection.item_id.clone();
    let route = match collection.kind {
        CollectionKind::Album => Route::Album(item),
        CollectionKind::Playlist => Route::Playlist(item),
        CollectionKind::Favorites => Route::Liked,
    };
    let key: SharedString = format!("{}:{}", collection.kind.as_str(), collection.item_id).into();
    let card =
        MediaCard::new(key, route, collection.name.clone(), width).subtitle(subtitle(collection));
    match &collection.snapshot {
        CollectionSnapshot::Album { album } => card.cover(album.album.cover.as_deref()),
        CollectionSnapshot::Playlist { playlist } => card
            .cover(playlist.cover.as_deref())
            .fallback(Fallback::Playlist),
        CollectionSnapshot::Favorites { .. } => card.fallback(Fallback::Liked),
    }
}

#[cfg(test)]
mod tests {
    use musify_core::settings::QualityPreset;

    use super::*;

    fn entry(id: &str, state: DownloadState, added_at: i64) -> DownloadEntry {
        DownloadEntry {
            track: Arc::new(Track {
                id: id.to_owned(),
                ..Track::default()
            }),
            state,
            quality: QualityPreset::Original,
            individual: true,
            bytes_done: 0,
            bytes_total: None,
            error: None,
            path: None,
            size_bytes: 10,
            added_at,
        }
    }

    #[test]
    fn running_downloads_come_first_and_finished_ones_newest_first() {
        use DownloadState::{Done, Downloading, Failed, Queued};
        let shown = Shown::new(
            vec![
                entry("q", Queued, 1),
                entry("old", Done, 2),
                entry("d", Downloading, 3),
                entry("f", Failed, 4),
                entry("new", Done, 5),
            ],
            Vec::new(),
        );
        let active: Vec<&str> = shown.active.iter().map(|e| e.track.id.as_str()).collect();
        let tracks: Vec<&str> = shown.tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(active, ["d", "q"]);
        assert_eq!(tracks, ["new", "old"]);
        assert_eq!((shown.failed_count, shown.done_bytes), (1, 20));
    }

    #[test]
    fn long_lists_are_cut_but_counted() {
        let entries = (0..60)
            .map(|i| entry(&i.to_string(), DownloadState::Queued, i))
            .collect();
        let shown = Shown::new(entries, Vec::new());
        assert_eq!((shown.active.len(), shown.active_count), (LIST_LIMIT, 60));
        assert!(!shown.is_empty());
        assert!(Shown::default().is_empty());
    }

    #[test]
    fn the_share_of_a_download() {
        let mut download = entry("a", DownloadState::Downloading, 0);
        assert_eq!(fraction(&download), 0.);
        download.bytes_total = Some(200);
        download.bytes_done = 50;
        assert_eq!(fraction(&download), 0.25);
    }
}
