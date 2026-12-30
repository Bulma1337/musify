//! The favorite tracks, the newest first.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div};
use musify_core::color::accent_header_color;
use musify_core::downloads::{CollectionKind, FAVORITES_ID, favorites_spec, sort_favorites};
use musify_core::i18n::format::format_relative_date;
use musify_core::i18n::{t, t_with};
use musify_core::model::{Starred, Tracks};
use musify_core::player::{ContextKind, PlayContext};
use musify_ui::*;

use crate::media::*;
use crate::state::actions::play_liked;
use crate::state::data::{self, error_text};
use crate::state::{self, AppState as _};

pub struct LikedPage {
    scroll: Scroll,
    /// The sorted tracks and the data they were made from: sorting is not for every frame.
    sorted: Option<(Arc<Starred>, Arc<Tracks>)>,
}

impl LikedPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            sorted: None,
        }
    }

    fn tracks(&mut self, starred: &Arc<Starred>) -> Arc<Tracks> {
        match &self.sorted {
            Some((from, tracks)) if Arc::ptr_eq(from, starred) => tracks.clone(),
            _ => {
                let tracks = Arc::new(sort_favorites(starred.tracks.clone()));
                self.sorted = Some((starred.clone(), tracks.clone()));
                tracks
            }
        }
    }

    fn page(
        &mut self,
        starred: &Arc<Starred>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tracks = self.tracks(starred);
        let width = page_width(&self.scroll, window, cx);
        let title = t("liked.title");
        let username = cx
            .provider()
            .map(|provider| provider.server().username.clone())
            .unwrap_or_default();
        let count = t_with("liked.trackCount", &[("count", tracks.len().into())]);
        let playing = cx.player().is_context_playing(ContextKind::Liked, None);

        let download = {
            let (tracks, title, username) = (tracks.clone(), title.clone(), username.clone());
            download_button(
                CollectionKind::Favorites,
                FAVORITES_ID,
                move || favorites_spec((*tracks).clone(), &title, Some(&username)),
                cx,
            )
        };
        let header = PageHeader::new(
            &self.scroll,
            width,
            t("liked.kind"),
            title.clone(),
            playing,
            |_, cx| play_liked(cx),
        )
        .fallback(Fallback::Liked)
        .color(accent_header_color(&cx.settings().accent))
        .meta(div().bold().child(username))
        .meta(div().flex().child(div().mx(u(4.)).child("•")).child(count))
        .action(download);

        let content = if tracks.is_empty() {
            empty().into_any_element()
        } else {
            let played = tracks.clone();
            let context = PlayContext::new(ContextKind::Liked, None, &title);
            TrackList::new(
                "tracks",
                tracks,
                &self.scroll,
                width - 48.,
                move |index, _, cx| {
                    let tracks = (*played).clone();
                    cx.update_player(|player| player.play_tracks(tracks, index, context.clone()));
                },
            )
            .added_at(|track, _| format_relative_date(track.starred_at.as_deref()))
            .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .child(header)
            .child(div().px(u(24.)).pb(u(32.)).child(content))
            .into_any_element()
    }
}

/// What is shown without any favorite.
fn empty() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(12.))
        .py(u(64.))
        .text_center()
        .child(
            icon(Icon::Heart)
                .size(48.)
                .stroke(1.5)
                .color(theme::subdued()),
        )
        .child(div().type_2xl().bold().tight().child(t("liked.emptyTitle")))
        .child(
            div()
                .max_w(u(384.))
                .text_color(theme::subdued())
                .child(t("liked.emptyHint")),
        )
}

impl Render for LikedPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = data::starred(cx);
        let content = match (&query.data, query.failed()) {
            (Some(starred), _) => self.page(starred, window, cx),
            (None, Some(error)) => div()
                .p(u(24.))
                .text_color(theme::subdued())
                .child(error_text(error))
                .into_any_element(),
            (None, None) => div()
                .w_full()
                .h(u(256.))
                .flex()
                .center()
                .text_color(theme::subdued())
                .child(Spinner::new(24.))
                .into_any_element(),
        };
        scroll_area("liked", &self.scroll).child(content)
    }
}
