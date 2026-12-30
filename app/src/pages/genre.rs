//! A genre: a header in its color, popular albums and tracks.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Window, div, linear_color_stop, linear_gradient};
use musify_core::genre_color::genre_page_colors;
use musify_core::i18n::t;
use musify_core::model::{PageOptions, Tracks};
use musify_core::player::{ContextKind, PlayContext, ShuffleMode};
use musify_core::provider::ProviderError;
use musify_ui::*;

use crate::media::*;
use crate::state::data::{self, error_text};
use crate::state::{self, AppState as _, Query};

const ALBUMS: u32 = 30;
const TRACKS: u32 = 100;

pub struct GenrePage {
    name: String,
    scroll: Scroll,
}

impl GenrePage {
    pub fn new(name: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            name,
            scroll: Scroll::new(),
        }
    }
}

/// Font size of the name: `clamp(40px, 7vw, 96px)`.
fn title_size(window_width: f32) -> f32 {
    (window_width * 0.07).clamp(40., 96.)
}

fn genre_tracks(name: &str, cx: &mut App) -> Query<Tracks> {
    if name.is_empty() {
        return Query::default();
    }
    let genre = name.to_owned();
    cx.query(format!("genreTracks/{name}"), data::STALE, move |fetch| {
        let page = PageOptions {
            size: Some(TRACKS),
            offset: None,
        };
        fetch.provider.tracks_by_genre(&genre, page)
    })
}

/// The play button: pauses or continues the genre if it is what plays; otherwise shuffle is turned
/// on and it starts anywhere.
fn shuffle_play(context: PlayContext, tracks: Tracks, cx: &mut App) {
    cx.update_player(|player| {
        if player.is_context_active(context.kind, context.id.as_deref()) {
            player.toggle_play();
            return;
        }
        player.set_shuffle(ShuffleMode::Shuffle);
        let ticket = player.ticket();
        player.play_loaded(ticket, tracks, None, context);
    });
}

fn header(name: &str, window: &Window) -> Div {
    let colors = genre_page_colors(name);
    let size = title_size(window.viewport_size().width / upx(1., window));
    div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .px(u(24.))
        .pt(u(96.))
        .pb(u(24.))
        .bg(linear_gradient(
            180.,
            linear_color_stop(theme::hex(colors.base), 0.),
            linear_color_stop(theme::hex(colors.dark), 1.),
        ))
        .child(div().type_sm().semibold().child(t("genre.kind")))
        .child(
            div()
                .min_w_0()
                .type_px(size, size * 1.05)
                .extrabold()
                .tight()
                .child(name.to_owned()),
        )
}

fn section(title: &str, bottom: f32, content: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .pb(u(bottom))
        .child(div().px(u(36.)).type_2xl().bold().tight().child(t(title)))
        .child(div().px(u(24.)).child(content))
}

fn loading() -> AnyElement {
    div()
        .w_full()
        .flex()
        .center()
        .py(u(48.))
        .text_color(theme::subdued())
        .child(Spinner::new(24.))
        .into_any_element()
}

/// A line of text in place of a section's content.
fn note(text: String) -> AnyElement {
    div()
        .px(u(12.))
        .text_color(theme::subdued())
        .child(text)
        .into_any_element()
}

fn failure(error: &ProviderError) -> AnyElement {
    note(error_text(error))
}

impl GenrePage {
    fn albums(&self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let query = data::genre_albums(&self.name, ALBUMS, cx);
        let albums = match (&query.data, query.failed()) {
            (Some(albums), _) => albums.clone(),
            (None, Some(error)) => return failure(error),
            (None, None) => return loading(),
        };
        let shown = albums.clone();
        card_grid(
            "albums",
            width,
            albums.len(),
            |i| album_subtitle_text(&albums[i]),
            move |i, width, _, cx| album_card(&shown[i], width, cx).into_any_element(),
            window,
            cx,
        )
        .into_any_element()
    }

    fn tracks(&self, tracks: &Query<Tracks>, width: f32, context: PlayContext) -> AnyElement {
        let list: &Arc<Tracks> = match (&tracks.data, tracks.failed()) {
            (Some(list), _) => list,
            (None, Some(error)) => return failure(error),
            (None, None) => return loading(),
        };
        if list.is_empty() {
            return note(t("genre.empty"));
        }
        let played = list.clone();
        TrackList::new(
            "tracks",
            list.clone(),
            &self.scroll,
            width,
            move |index, _, cx| {
                let tracks = (*played).clone();
                cx.update_player(|player| player.play_tracks(tracks, index, context.clone()));
            },
        )
        .into_any_element()
    }
}

impl Render for GenrePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Both sections have 24 px on each side.
        let width = page_width(&self.scroll, window, cx) - 48.;
        let context = PlayContext::new(ContextKind::Genre, Some(&self.name), &self.name);
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Genre, Some(&self.name));
        let tracks = genre_tracks(&self.name, cx);

        let play = {
            let (context, list) = (context.clone(), tracks.data.clone());
            move |_: &mut Window, cx: &mut App| {
                if let Some(list) = list.as_ref().filter(|list| !list.is_empty()) {
                    shuffle_play(context.clone(), (**list).clone(), cx);
                }
            }
        };
        let albums = self.albums(width, window, cx);
        let list = self.tracks(&tracks, width, context);

        let content = div()
            .flex()
            .flex_col()
            .child(header(&self.name, window))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(u(24.))
                    .py(u(24.))
                    .child(PlayButton::new("play", playing, play)),
            )
            .child(section("genre.albums", 24., albums))
            .child(section("genre.tracks", 40., list));
        scroll_area("genre", &self.scroll).child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_grows_with_the_window() {
        assert_eq!(title_size(400.), 40.);
        assert!((title_size(1280.) - 89.6).abs() < 0.001);
        assert_eq!(title_size(2560.), 96.);
    }
}
