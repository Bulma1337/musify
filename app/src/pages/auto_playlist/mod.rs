//! An automatic playlist from the listening history, its cover, and the shelf of the home page.

mod cover;
mod shelf;

pub use cover::auto_cover;
pub use shelf::auto_shelf;

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Window, div};
use musify_core::auto_playlists::{
    AutoPlaylist, AutoRef, auto_context_id, load_auto_playlist, parse_auto_slug,
    save_auto_playlist, saved_playlist_name,
};
use musify_core::color::accent_header_color;
use musify_core::history::History;
use musify_core::i18n::format::{format_date, format_long_duration};
use musify_core::i18n::{t, t_with};
use musify_core::model::{Playlist, Track};
use musify_core::player::{ContextKind, PlayContext};
use musify_core::provider::{self, ErrorKind, MusicProvider, ProviderError};
use musify_ui::*;

use crate::media::*;
use crate::state::{self, AppState as _, Route, data};

pub struct AutoPlaylistPage {
    slug: String,
    scroll: Scroll,
    /// "Save as playlist" is under way.
    saving: bool,
}

impl AutoPlaylistPage {
    pub fn new(slug: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            slug,
            scroll: Scroll::new(),
            saving: false,
        }
    }
}

impl Render for AutoPlaylistPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match parse_auto_slug(&self.slug) {
            Some(auto) => self.content(auto, window, cx),
            None => div()
                .p(u(24.))
                .text_color(theme::subdued())
                .child(t("autoPlaylists.notFound"))
                .into_any_element(),
        };
        scroll_area("auto", &self.scroll).child(content)
    }
}

/// The key of a text that exists once for every kind of list.
fn key(group: &str, auto: AutoRef) -> String {
    format!("autoPlaylists.{group}.{}", auto.kind_key())
}

/// A text of this kind of list; the year lists put their year into it.
fn text_of(group: &str, auto: AutoRef) -> String {
    match auto {
        AutoRef::TopYear(year) => t_with(&key(group, auto), &[("year", year.into())]),
        _ => t(&key(group, auto)),
    }
}

/// What the player is told it plays.
fn play_context(auto: AutoRef) -> PlayContext {
    let id = auto_context_id(auto);
    PlayContext::new(ContextKind::Mix, Some(&id), &text_of("title", auto))
}

/// The edge of the cover in the page's header, as `PageHeader` computes it.
fn header_edge(width: f32) -> f32 {
    (22. * (width - 48.) / 100.).clamp(128., 232.)
}

/// Loads a list (blocks). Nothing found only because every request failed is an error, not an empty
/// history.
fn load(
    server: &dyn MusicProvider,
    history: &History,
    auto: AutoRef,
) -> provider::Result<AutoPlaylist> {
    let now = chrono::Local::now().timestamp_millis();
    let list = load_auto_playlist(server, history, auto, now)
        .map_err(|error| ProviderError::new(ErrorKind::InvalidResponse, error.to_string()))?;
    if list.tracks.is_empty() && list.failed > 0 {
        return Err(unreachable_server());
    }
    Ok(list)
}

fn unreachable_server() -> ProviderError {
    ProviderError::new(ErrorKind::Network, "tracks could not be loaded")
}

/// Saves what is shown as a server playlist (blocks). A list with gaps from failed requests is
/// loaded again first, so that no shortened playlist is saved without a word.
fn save(
    server: &dyn MusicProvider,
    history: &History,
    auto: AutoRef,
    shown: &AutoPlaylist,
    name: &str,
) -> provider::Result<Playlist> {
    if shown.failed == 0 {
        return save_auto_playlist(server, name, &shown.tracks);
    }
    let complete = load(server, history, auto)?;
    if complete.failed > 0 {
        return Err(unreachable_server());
    }
    save_auto_playlist(server, name, &complete.tracks)
}

/// The tracks of a loaded list, shared with the track list without copying them.
struct Listed(Arc<AutoPlaylist>);

impl AsRef<[Arc<Track>]> for Listed {
    fn as_ref(&self) -> &[Arc<Track>] {
        &self.0.tracks
    }
}

impl AutoPlaylistPage {
    fn content(
        &mut self,
        auto: AutoRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = data::auto_playlist(auto, cx);
        match (&query.data, query.failed()) {
            (Some(list), _) if list.tracks.is_empty() && list.failed > 0 => {
                page_error(&unreachable_server(), "autoPlaylists.notFound")
            }
            (Some(list), _) => self.playlist(auto, list, window, cx),
            (None, Some(error)) => page_error(error, "autoPlaylists.notFound"),
            (None, None) => div()
                .w_full()
                .h(u(256.))
                .center()
                .text_color(theme::subdued())
                .child(Spinner::new(24.))
                .into_any_element(),
        }
    }

    fn playlist(
        &mut self,
        auto: AutoRef,
        list: &Arc<AutoPlaylist>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = page_width(&self.scroll, window, cx);
        let context = play_context(auto);
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Mix, context.id.as_deref());

        let play = {
            let (context, list) = (context.clone(), list.clone());
            move |_: &mut Window, cx: &mut App| {
                cx.update_player(|player| {
                    if let Some(ticket) = player.play_or_toggle(&context) {
                        let tracks = list.tracks.clone();
                        player.play_loaded(ticket, tracks, Some(0), context.clone());
                    }
                });
            }
        };

        let art = auto_cover(auto, header_edge(width), cx);
        let username = cx
            .provider()
            .map(|provider| provider.server().username.clone())
            .unwrap_or_default();
        let mut header = PageHeader::new(
            &self.scroll,
            width,
            t("autoPlaylists.kind"),
            text_of("title", auto),
            playing,
            play,
        )
        .art(move |_| art)
        .color(accent_header_color(&cx.settings().accent))
        .description(text_of("description", auto))
        .meta(div().bold().child(username));

        if !list.tracks.is_empty() {
            let count = t_with(
                "autoPlaylists.trackCount",
                &[("count", list.tracks.len().into())],
            );
            let duration =
                format_long_duration(list.tracks.iter().map(|track| track.duration_ms).sum());
            header = header.meta(
                div()
                    .flex()
                    .child(div().mx(u(4.)).child("•"))
                    .child(format!("{count}, {duration}")),
            );
            let shown = list.clone();
            header = header.action(
                Button::new("save", t("autoPlaylists.save"))
                    .secondary()
                    .size(ButtonSize::Sm)
                    .icon(icon(Icon::ListPlus).size(16.))
                    .loading(self.saving)
                    .on_click(
                        cx.listener(move |page, _, _, cx| page.save_as(auto, shown.clone(), cx)),
                    ),
            );
        }

        let body = if list.tracks.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(u(8.))
                .py(u(64.))
                .text_center()
                .child(
                    div()
                        .type_2xl()
                        .bold()
                        .tight()
                        .child(t("autoPlaylists.emptyTitle")),
                )
                .child(
                    div()
                        .max_w(u(384.))
                        .text_color(theme::subdued())
                        .child(t("autoPlaylists.emptyHint")),
                )
                .into_any_element()
        } else {
            let played = list.clone();
            TrackList::new(
                "tracks",
                Arc::new(Listed(list.clone())),
                &self.scroll,
                width - 48.,
                move |index, _, cx| {
                    let (tracks, context) = (played.tracks.clone(), context.clone());
                    cx.update_player(|player| player.play_tracks(tracks, index, context));
                },
            )
            .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(div().px(u(24.)).pb(u(32.)).child(body))
            .into_any_element()
    }

    fn save_as(&mut self, auto: AutoRef, shown: Arc<AutoPlaylist>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(provider) = cx.provider() else {
            return;
        };
        let history = cx.services().history.clone();
        let today = format_date(Some(&chrono::Local::now().to_rfc3339()));
        let name = saved_playlist_name(&text_of("title", auto), auto, &today);
        let written = name.clone();
        self.saving = true;
        cx.notify();
        let page = cx.weak_entity();
        state::background(
            cx,
            move || save(&*provider, &history, auto, &shown, &written),
            move |result, cx| {
                // The page may be gone by now; the playlist is there either way.
                let _ = page.update(cx, |page, cx| {
                    page.saving = false;
                    cx.notify();
                });
                match result {
                    Ok(playlist) => {
                        cx.invalidate("playlists");
                        let name = [("name", name.into())];
                        toast(t_with("autoPlaylists.saved", &name), cx);
                        cx.navigate(Route::Playlist(playlist.id));
                    }
                    Err(error) => toast_error(data::error_text(&error), cx),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_chosen_by_the_kind() {
        assert_eq!(
            key("title", AutoRef::TopYear(2026)),
            "autoPlaylists.title.topYear"
        );
        assert_eq!(
            key("short", AutoRef::HeavyRotation),
            "autoPlaylists.short.heavyRotation"
        );
    }

    #[test]
    fn the_header_cover_grows_with_the_page() {
        assert_eq!(header_edge(400.), 128.);
        assert!((header_edge(848.) - 176.).abs() < 0.001);
        assert_eq!(header_edge(2000.), 232.);
    }
}
