//! The home page: quick access and the shelves the user chose.

use std::collections::HashSet;

use chrono::Timelike as _;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Role, SharedString, Window, div, linear_color_stop, linear_gradient,
};
use musify_core::greeting::greeting_for_hour;
use musify_core::i18n::t;
use musify_core::model::{Album, AlbumListType, Playlist};
use musify_core::player::ContextKind;
use musify_core::settings::home::normalize_home_sections;
use musify_ui::*;

use crate::media::*;
use crate::pages::auto_playlist::auto_shelf;
use crate::pages::recap::recap_banner;
use crate::pages::settings::open_home_section;
use crate::state::actions::{play_album, play_playlist};
use crate::state::data::{self, error_text};
use crate::state::{self, AppState as _, Route};

const QUICK_LIMIT: usize = 8;
/// Window width (design pixels) from which the quick access has four columns instead of two.
const FOUR_COLUMNS: f32 = 1536.;
const QUICK_GAP: f32 = 12.;
/// Edge of the cover of a quick tile, and the radius of the tile.
const TILE: f32 = 64.;
const RADIUS: f32 = 6.;
/// Padding of the page on both sides.
const SIDE: f32 = 24.;

/// The album rows, with the key of their title.
const ALBUM_SHELVES: [(&str, AlbumListType, &str); 5] = [
    (
        "recentlyPlayed",
        AlbumListType::RecentlyPlayed,
        "home.recentlyPlayed",
    ),
    (
        "recentlyAdded",
        AlbumListType::RecentlyAdded,
        "home.recentlyAdded",
    ),
    ("mostPlayed", AlbumListType::MostPlayed, "home.mostPlayed"),
    ("random", AlbumListType::Random, "home.random"),
    ("starred", AlbumListType::Starred, "home.starred"),
];

pub struct HomePage {
    scroll: Scroll,
}

impl HomePage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
        }
    }
}

/// One tile of the quick access.
#[derive(Clone, Copy, Debug)]
enum Quick<'a> {
    Album(&'a Album),
    Playlist(&'a Playlist),
}

impl Quick<'_> {
    fn key(&self) -> String {
        match self {
            Self::Album(album) => format!("album-{}", album.id),
            Self::Playlist(playlist) => format!("playlist-{}", playlist.id),
        }
    }
}

/// Alternates recently played albums and playlists, without duplicates, up to the limit.
fn quick_access<'a>(albums: &'a [Album], playlists: &'a [Playlist]) -> Vec<Quick<'a>> {
    let mut seen = HashSet::new();
    (0..albums.len().max(playlists.len()))
        .flat_map(|i| {
            let album = albums.get(i).map(Quick::Album);
            let playlist = playlists.get(i).map(Quick::Playlist);
            album.into_iter().chain(playlist)
        })
        // A server that lists something twice would give two elements the same id.
        .filter(|entry| seen.insert(entry.key()))
        .take(QUICK_LIMIT)
        .collect()
}

impl Render for HomePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.content(window, cx);
        let soft = cx.accent().soft();
        let greeting = t(greeting_for_hour(chrono::Local::now().hour()));
        let page = div()
            .relative()
            .w_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(u(320.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(soft, 0.),
                        linear_color_stop(soft.opacity(0.), 1.),
                    )),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .px(u(SIDE))
                    .pt(u(64.))
                    .pb(u(40.))
                    .child(div().type_3xl().extrabold().tight().child(greeting))
                    .child(content),
            );
        scroll_area("home", &self.scroll).child(page)
    }
}

impl HomePage {
    /// What is below the greeting: the spinner, an error, the empty state or the rows.
    fn content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lists =
            ALBUM_SHELVES.map(|(_, kind, _)| data::album_list(kind, data::SHELF_ALBUMS, cx));
        let playlists = data::playlists(cx);

        let loading = lists.iter().any(|q| q.is_pending()) || playlists.is_pending();
        let all_failed = lists.iter().all(|q| q.failed().is_some()) && playlists.failed().is_some();
        let has_content = lists
            .iter()
            .any(|q| q.data.as_ref().is_some_and(|albums| !albums.is_empty()))
            || playlists.data.as_ref().is_some_and(|all| !all.is_empty());

        if loading && !has_content {
            return div()
                .py(u(96.))
                .center()
                .text_color(theme::subdued())
                .child(Spinner::new(32.))
                .into_any_element();
        }
        if all_failed {
            let text = lists[0].failed().map(error_text);
            return div()
                .py(u(64.))
                .text_color(theme::subdued())
                .children(text)
                .into_any_element();
        }
        if !has_content {
            return empty();
        }

        let width = page_width(&self.scroll, window, cx) - 2. * SIDE;
        let albums = |i: usize| lists[i].data.as_deref().map_or(&[][..], Vec::as_slice);
        let all_playlists = playlists.data.as_deref().map_or(&[][..], Vec::as_slice);

        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(recap_banner(width, window, cx));
        let quick = quick_access(albums(0), all_playlists);
        if !quick.is_empty() {
            rows.push(quick_grid(&quick, width, window, cx));
        }
        let sections = normalize_home_sections(&cx.settings().home_sections);
        for section in sections {
            if !section.visible {
                continue;
            }
            match section.id.as_str() {
                "autoPlaylists" => rows.extend(auto_shelf(width, cx)),
                "playlists" => rows.extend(playlist_shelf(all_playlists, width, cx)),
                id => {
                    let found = ALBUM_SHELVES.iter().position(|(known, ..)| *known == id);
                    if let Some(i) = found {
                        let (id, kind, title) = ALBUM_SHELVES[i];
                        rows.extend(album_shelf(id, kind, title, albums(i), width, cx));
                    }
                }
            }
        }
        rows.push(customize_link(window, cx));

        div()
            .mt(u(24.))
            .flex()
            .flex_col()
            .gap(u(32.))
            .children(rows)
            .into_any_element()
    }
}

fn empty() -> AnyElement {
    div()
        .py(u(96.))
        .flex()
        .flex_col()
        .items_center()
        .gap(u(4.))
        .text_center()
        .child(div().type_xl().bold().child(t("home.emptyTitle")))
        .child(
            div()
                .max_w(u(448.))
                .text_color(theme::subdued())
                .child(t("home.emptyText")),
        )
        .into_any_element()
}

fn album_shelf(
    id: &'static str,
    kind: AlbumListType,
    title: &str,
    albums: &[Album],
    width: f32,
    cx: &App,
) -> Option<AnyElement> {
    let more = Some(Route::Albums(kind));
    shelf(id, t(title), more, width, albums.len(), |i, width| {
        album_card(&albums[i], width, cx).into_any_element()
    })
    .map(IntoElement::into_any_element)
}

fn playlist_shelf(playlists: &[Playlist], width: f32, cx: &App) -> Option<AnyElement> {
    let title = t("home.playlists");
    shelf(
        "playlists",
        title,
        None,
        width,
        playlists.len(),
        |i, width| playlist_card(&playlists[i], width, cx).into_any_element(),
    )
    .map(IntoElement::into_any_element)
}

fn playlist_card(playlist: &Playlist, width: f32, cx: &App) -> MediaCard {
    let (id, name) = (playlist.id.clone(), playlist.name.clone());
    let playing = cx
        .player()
        .is_context_playing(ContextKind::Playlist, Some(&playlist.id));
    MediaCard::new(
        SharedString::from(format!("playlist-{}", playlist.id)),
        Route::Playlist(playlist.id.clone()),
        playlist.name.clone(),
        width,
    )
    .cover(playlist.cover.as_deref())
    .fallback(Fallback::Playlist)
    .when_some(playlist.owner.clone(), |card, owner| card.subtitle(owner))
    .play(playing, move |_, cx| play_playlist(&id, &name, cx))
}

fn quick_grid(entries: &[Quick], width: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let window_width = window.viewport_size().width / upx(1., window);
    let columns = if window_width >= FOUR_COLUMNS { 4 } else { 2 };
    let tile_width = (width - QUICK_GAP * (columns - 1) as f32) / columns as f32;
    let mut grid = div()
        .id("quick-access")
        .role(Role::Region)
        .aria_label(t("home.quickAccess"))
        .flex()
        .flex_col()
        .gap(u(QUICK_GAP));
    for row in entries.chunks(columns) {
        let mut line = div().flex().gap(u(QUICK_GAP));
        for entry in row {
            line = line.child(quick_tile(*entry, tile_width, window, cx));
        }
        grid = grid.child(line);
    }
    grid.into_any_element()
}

/// Cover on the left, bold title, play button under the pointer.
fn quick_tile(entry: Quick, width: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let (id, title, cover, fallback, route, kind) = match entry {
        Quick::Album(album) => (
            album.id.clone(),
            album.name.clone(),
            album.cover.clone(),
            Fallback::Album,
            Route::Album(album.id.clone()),
            ContextKind::Album,
        ),
        Quick::Playlist(playlist) => (
            playlist.id.clone(),
            playlist.name.clone(),
            playlist.cover.clone(),
            Fallback::Playlist,
            Route::Playlist(playlist.id.clone()),
            ContextKind::Playlist,
        ),
    };
    let playing = cx.player().is_context_playing(kind, Some(&id));
    let element = SharedString::from(format!("quick-{}", entry.key()));
    let state = Interaction::new(element.clone(), window, cx);
    let lit = if state.focused { 1. } else { state.hover };
    let shown = playing || state.hovered || state.focus_within;
    let shown = transition(
        SharedString::from(format!("{element}-play")),
        shown,
        200,
        window,
        cx,
    );
    let title = SharedString::from(title);
    let play = {
        let name = title.clone();
        let is_album = matches!(entry, Quick::Album(_));
        move |_: &mut Window, cx: &mut App| {
            if is_album {
                play_album(&id, &name, cx);
            } else {
                play_playlist(&id, &name, cx);
            }
        }
    };

    // Only the left corners are round, like the clipped cover before: GPUI clips to rectangles,
    // so the picture is drawn in two strips, the left one with round corners.
    let strip = |left: f32, strip_width: f32, radius: f32| {
        div()
            .absolute()
            .top_0()
            .left(u(left))
            .w(u(strip_width))
            .h(u(TILE))
            .overflow_hidden()
            .child(
                div().absolute().top_0().left(u(-left)).child(
                    Cover::new(cover.as_deref(), TILE)
                        .fallback(fallback)
                        .radius(radius)
                        .flat(),
                ),
            )
    };
    let picture = div()
        .relative()
        .flex_none()
        .size(u(TILE))
        .child(strip(0., RADIUS, RADIUS))
        .child(strip(RADIUS, TILE - RADIUS, 0.));

    state
        .track(div().id(element))
        .role(Role::Link)
        .aria_label(title.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(12.))
        .w(u(width))
        .pr(u(12.))
        .rounded(u(RADIUS))
        .bg(mix(theme::elevated(), theme::highlight(), lit))
        .cursor_pointer()
        .children(state.ring(RADIUS, cx))
        .child(picture)
        .child(
            div()
                .id("title")
                .flex_1()
                .min_w_0()
                .truncate()
                .bold()
                .tip(title.clone())
                .child(title),
        )
        .child(
            div()
                .flex_none()
                .opacity(shown)
                .child(PlayButton::new("play", playing, play).size(36.)),
        )
        .on_click(move |_, _, cx| cx.navigate(route.clone()))
        .into_any_element()
}

/// The link to the settings below the last row.
fn customize_link(window: &mut Window, cx: &mut App) -> AnyElement {
    let state = Interaction::new("customize-home", window, cx);
    let link = state
        .track(div().id("customize-home"))
        .role(Role::Link)
        .relative()
        .type_sm()
        .bold()
        .text_color(theme::subdued())
        .cursor_pointer()
        .hover(|style| style.text_color(theme::text()).underline())
        .children(state.ring(4., cx))
        .child(t("home.customize"))
        .on_click(|_, _, cx| open_home_section(cx));
    // In a row of its own, so that only the text is the link.
    div().flex().child(link).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn albums(ids: &[&str]) -> Vec<Album> {
        ids.iter()
            .map(|id| Album {
                id: (*id).to_owned(),
                ..Album::default()
            })
            .collect()
    }

    fn playlists(ids: &[&str]) -> Vec<Playlist> {
        ids.iter()
            .map(|id| Playlist {
                id: (*id).to_owned(),
                ..Playlist::default()
            })
            .collect()
    }

    fn keys(entries: &[Quick]) -> Vec<String> {
        entries.iter().map(Quick::key).collect()
    }

    #[test]
    fn albums_and_playlists_alternate() {
        let (a, p) = (albums(&["1", "2", "3"]), playlists(&["1"]));
        assert_eq!(
            keys(&quick_access(&a, &p)),
            ["album-1", "playlist-1", "album-2", "album-3"]
        );
    }

    #[test]
    fn at_most_eight_and_nothing_twice() {
        let a = albums(&["1", "1", "2", "3", "4", "5"]);
        let p = playlists(&["a", "b", "c", "d", "e"]);
        let found = keys(&quick_access(&a, &p));
        assert_eq!(found.len(), QUICK_LIMIT);
        assert_eq!(found[..3], ["album-1", "playlist-a", "playlist-b"]);
        assert!(quick_access(&[], &[]).is_empty());
    }
}
