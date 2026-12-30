//! A ranked list (songs, artists, albums or genres) with covers, play counts and a play button.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Role, SharedString, Window, div};
use musify_core::history::{StatRow, Summary, track_rows};
use musify_core::i18n::format::format_number;
use musify_core::i18n::{t, t_with};
use musify_core::model::Tracks;
use musify_core::player::{ContextKind, PlayContext};
use musify_ui::*;

use crate::media::*;
use crate::state::actions::{ask, play_album, play_artist};
use crate::state::{AppState as _, Route};

/// Rows shown before "show more".
const COLLAPSED: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TopKind {
    Track,
    Artist,
    Album,
    Genre,
}

impl TopKind {
    pub(super) const ALL: [Self; 4] = [Self::Track, Self::Artist, Self::Album, Self::Genre];

    fn rows(self, summary: &Summary) -> &[StatRow] {
        match self {
            Self::Track => &summary.top_tracks,
            Self::Artist => &summary.top_artists,
            Self::Album => &summary.top_albums,
            Self::Genre => &summary.top_genres,
        }
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Track => "stats.topSongs",
            Self::Artist => "stats.topArtists",
            Self::Album => "stats.topAlbums",
            Self::Genre => "stats.topGenres",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Genre => "genre",
        }
    }
}

/// The page a row opens; a track opens its album.
fn link_for(kind: TopKind, row: &StatRow) -> Option<Route> {
    match kind {
        TopKind::Artist => row.id.clone().map(Route::Artist),
        TopKind::Album => row.id.clone().map(Route::Album),
        TopKind::Genre => Some(Route::Genre(row.title.clone())),
        TopKind::Track => row.album_id.clone().map(Route::Album),
    }
}

fn shown(rows: usize, expanded: bool) -> usize {
    if expanded { rows } else { rows.min(COLLAPSED) }
}

/// Fetches the tracks of the list and starts it at the chosen row.
fn play_tracks(summary: Arc<Summary>, index: usize, context_id: String, cx: &mut App) {
    let context = PlayContext::new(ContextKind::Mix, Some(&context_id), &t("stats.topSongs"));
    ask(
        cx,
        move |server| {
            let rows = &summary.top_tracks;
            Ok(match rows.get(index) {
                Some(start) => track_rows(server, rows, start),
                None => (Tracks::new(), 0),
            })
        },
        move |(tracks, index), cx| {
            // Nothing could be loaded: better go on with what plays than clear the queue.
            if !tracks.is_empty() {
                cx.update_player(|player| player.play_tracks(tracks, index, context));
            }
        },
    );
}

fn play_button(
    kind: TopKind,
    index: usize,
    summary: &Arc<Summary>,
    context_id: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if kind == TopKind::Genre {
        return None;
    }
    let row = kind.rows(summary).get(index)?;
    let Some(item) = row.id.clone() else {
        // Keeps the play counts in one line.
        return Some(div().flex_none().size(u(32.)).into_any_element());
    };
    let title = row.title.clone();
    let label = SharedString::from(t_with("stats.playRow", &[("title", (&row.title).into())]));
    let id = SharedString::from(format!("stats-play-{}-{index}", kind.name()));
    let state = Interaction::new(id.clone(), window, cx);
    let (summary, context_id) = (summary.clone(), context_id.to_owned());
    let button = state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex_none()
        .center()
        .size(u(32.))
        .rounded_full()
        .cursor_pointer()
        .text_color(mix(theme::subdued(), theme::text(), state.hover))
        // Only there under the pointer, or when reached with the keyboard.
        .opacity(if state.focused { 1. } else { 0. })
        .group_hover("stats-row", |style| style.opacity(1.))
        .tip(label)
        .children(state.ring(999., cx))
        .child(
            icon(Icon::Play)
                .size(16.)
                .filled(true)
                .scale(state.scale(1.05, 0.9)),
        )
        .on_click(move |_, _, cx| match kind {
            TopKind::Track => play_tracks(summary.clone(), index, context_id.clone(), cx),
            TopKind::Artist => play_artist(&item, &title, cx),
            TopKind::Album => play_album(&item, &title, cx),
            TopKind::Genre => {}
        });
    Some(button.into_any_element())
}

fn row_view(
    kind: TopKind,
    index: usize,
    row: &StatRow,
    play: Option<AnyElement>,
) -> impl IntoElement + use<> {
    let name = kind.name();
    let cover = (kind != TopKind::Genre).then(|| {
        Cover::new(row.cover.as_deref(), 40.)
            .round(kind == TopKind::Artist)
            .fallback(match kind {
                TopKind::Artist => Fallback::Artist,
                TopKind::Track => Fallback::Track,
                TopKind::Album | TopKind::Genre => Fallback::Album,
            })
            .flat()
    });
    let title = SharedString::from(row.title.clone());
    let title_id = SharedString::from(format!("stats-title-{name}-{index}"));
    let title = match link_for(kind, row) {
        Some(route) => page_link(title_id, title.clone(), route)
            .medium()
            .tip(title)
            .into_any_element(),
        None => div()
            .id(title_id)
            .truncate()
            .medium()
            .child(title.clone())
            .tip(title)
            .into_any_element(),
    };
    let subtitle = matches!(kind, TopKind::Track | TopKind::Album)
        .then(|| row.artist.clone())
        .flatten()
        .filter(|artist| !artist.is_empty());
    let plays = t_with("stats.playsCount", &[("count", row.plays.into())]);

    div()
        .id(SharedString::from(format!("stats-row-{name}-{index}")))
        .group("stats-row")
        .flex()
        .items_center()
        .gap(u(12.))
        .px(u(8.))
        .py(u(6.))
        .rounded(u(6.))
        .type_px(14., 21.)
        .hover(|style| style.bg(theme::highlight()))
        .child(
            div()
                .w(u(20.))
                .flex_none()
                .text_right()
                .type_sm()
                .tabular()
                .text_color(theme::subdued())
                .child((index + 1).to_string()),
        )
        .children(cover)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(title)
                .children(subtitle.map(|artist| {
                    div()
                        .truncate()
                        .type_sm()
                        .text_color(theme::subdued())
                        .child(artist)
                })),
        )
        .child(
            div()
                .id(SharedString::from(format!("stats-plays-{name}-{index}")))
                .flex_none()
                .type_sm()
                .tabular()
                .text_color(theme::subdued())
                .child(format_number(row.plays as f64))
                .tip(plays),
        )
        .children(play)
}

/// One of the four lists, `width` design pixels wide. `toggle` shows all rows or five again.
#[allow(clippy::too_many_arguments)]
pub(super) fn top_list(
    kind: TopKind,
    summary: &Arc<Summary>,
    expanded: bool,
    width: f32,
    context_id: &str,
    toggle: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rows = kind.rows(summary);
    let title = SharedString::from(t(kind.title_key()));

    let header = div()
        .flex()
        .items_end()
        .justify_between()
        .gap(u(12.))
        .mb(u(8.))
        .px(u(8.))
        .child(div().type_lg().bold().tight().child(title.clone()))
        .when(!rows.is_empty(), |this| {
            this.child(
                div()
                    // Stands on the baseline of the heading.
                    .pb(u(4.))
                    .type_xs()
                    .text_color(theme::subdued())
                    .child(t("stats.plays")),
            )
        });

    let mut list = Vec::new();
    for (index, row) in rows.iter().take(shown(rows.len(), expanded)).enumerate() {
        let play = play_button(kind, index, summary, context_id, window, cx);
        list.push(row_view(kind, index, row, play));
    }

    let more = (rows.len() > COLLAPSED).then(|| {
        let id = SharedString::from(format!("stats-more-{}", kind.name()));
        let state = Interaction::new(id.clone(), window, cx);
        let button = state
            .track(div().id(id))
            .role(Role::Button)
            .relative()
            .px(u(8.))
            .type_sm()
            .bold()
            .cursor_pointer()
            .text_color(theme::subdued())
            .hover(|style| style.text_color(theme::text()))
            .children(state.ring(4., cx))
            .child(t(if expanded {
                "stats.showLess"
            } else {
                "stats.showMore"
            }))
            .on_click(move |_, _, cx| toggle(cx));
        div().flex().mt(u(8.)).child(button)
    });

    div()
        .id(SharedString::from(format!("stats-top-{}", kind.name())))
        .role(Role::Region)
        .aria_label(title)
        .w(u(width))
        .flex_none()
        .rounded(u(8.))
        .bg(theme::elevated())
        .p(u(16.))
        .child(header)
        .map(|this| {
            if rows.is_empty() {
                this.child(
                    div()
                        .px(u(8.))
                        .py(u(16.))
                        .type_sm()
                        .text_color(theme::subdued())
                        .child(t("stats.noData")),
                )
            } else {
                this.children(list)
            }
        })
        .children(more)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_rows_until_expanded() {
        assert_eq!(shown(3, false), 3);
        assert_eq!(shown(10, false), 5);
        assert_eq!(shown(10, true), 10);
    }

    #[test]
    fn rows_link_to_their_pages() {
        let row = StatRow {
            id: Some("t1".into()),
            title: "Rock".into(),
            album_id: Some("al1".into()),
            ..StatRow::default()
        };
        assert!(link_for(TopKind::Track, &row) == Some(Route::Album("al1".into())));
        assert!(link_for(TopKind::Artist, &row) == Some(Route::Artist("t1".into())));
        assert!(link_for(TopKind::Genre, &row) == Some(Route::Genre("Rock".into())));
        assert!(link_for(TopKind::Album, &StatRow::default()).is_none());
    }
}
