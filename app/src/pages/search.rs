//! Search results, and all genres while nothing is typed.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, KeyboardButton, MouseButton, MouseDownEvent, Role,
    SharedString, Toggled, Window, div, relative,
};
use musify_core::genre_color::genre_color;
use musify_core::i18n::format::format_duration;
use musify_core::i18n::{t, t_with};
use musify_core::model::{Genre, SearchResult, Track, Tracks};
use musify_core::player::{ContextKind, PlayContext};
use musify_core::reorder::DraggedTracks;
use musify_core::search::{SearchFilter, TOP_TRACK_ROWS, TopResult, pick_top_result, sort_genres};
use musify_ui::button::scaled_layer;
use musify_ui::*;

use crate::media::*;
use crate::state::actions::{play_album, play_artist};
use crate::state::data::error_text;
use crate::state::{self, AppState as _, Route, data};

/// Smallest width and the height of a genre tile, and the space between tiles.
const TILE_MIN: f32 = 180.;
const TILE_HEIGHT: f32 = 180.;
const GAP: f32 = 24.;
/// From this window width the top result and the tracks are beside each other.
const WIDE: f32 = 1024.;

/// The results on screen. They stay while those of a changed text are on their way.
struct Shown {
    server: String,
    data: Arc<SearchResult>,
    /// The tracks on their own, for the track list.
    tracks: Arc<Tracks>,
}

type Genres = (Arc<Vec<Genre>>, Rc<[Genre]>);

pub struct SearchPage {
    scroll: Scroll,
    /// The text of the last frame, to start at the top for a new one.
    text: String,
    filter: SearchFilter,
    shown: Option<Shown>,
    /// The genres as loaded, and sorted for the tiles.
    genres: Option<Genres>,
}

impl SearchPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            text: String::new(),
            filter: SearchFilter::default(),
            shown: None,
            genres: None,
        }
    }
}

impl Render for SearchPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Route::Search(text) = cx.route() {
            let text = text.trim();
            if text != self.text {
                self.text = text.to_owned();
                self.scroll.set_top(0.);
            }
        }
        let content = if self.text.is_empty() {
            self.filter = SearchFilter::default();
            self.shown = None;
            self.browse(window, cx)
        } else {
            self.results(window, cx)
        };
        scroll_area("search", &self.scroll).child(content)
    }
}

/// How many genre tiles fit beside each other.
fn tile_columns(width: f32) -> usize {
    (((width + GAP) / (TILE_MIN + GAP)) as usize).max(1)
}

/// Widths of the top result and of the tracks beside it (2 : 3).
fn split(width: f32) -> (f32, f32) {
    let left = ((width - GAP) * 0.4).max(0.);
    (left, (width - GAP - left).max(0.))
}

/// What the top result card says, and where it leads.
#[derive(Debug, PartialEq)]
struct Card {
    title: String,
    /// The artists; empty for an artist.
    subtitle: String,
    chip: &'static str,
    cover: Option<String>,
    route: Option<Route>,
}

fn card_facts(top: &TopResult) -> Card {
    match top {
        TopResult::Artist(artist) => Card {
            title: artist.name.clone(),
            subtitle: String::new(),
            chip: "search.typeArtist",
            cover: artist.cover.clone(),
            route: Some(Route::Artist(artist.id.clone())),
        },
        TopResult::Album(album) => Card {
            title: album.name.clone(),
            subtitle: album.artist_line.clone(),
            chip: "search.typeAlbum",
            cover: album.cover.clone(),
            route: Some(Route::Album(album.id.clone())),
        },
        TopResult::Track(track) => Card {
            title: track.title.clone(),
            subtitle: track.artist_line.clone(),
            chip: "search.typeTrack",
            cover: track.cover.clone(),
            route: track
                .album
                .as_ref()
                .map(|album| Route::Album(album.id.clone())),
        },
    }
}

fn heading(text: String) -> gpui::Div {
    div().type_2xl().bold().tight().truncate().child(text)
}

/// A spinner in a box of this height.
fn waiting(height: f32) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(u(height))
        .text_color(theme::subdued())
        .child(Spinner::new(24.))
        .into_any_element()
}

// --- Genres ---------------------------------------------------------------------------------------

impl SearchPage {
    /// "Browse everything": colorful genre tiles.
    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let query = data::genres(cx);
        if let Some(loaded) = &query.data {
            let known = self.genres.as_ref();
            if !known.is_some_and(|(from, _)| Arc::ptr_eq(from, loaded)) {
                let mut sorted = (**loaded).clone();
                sort_genres(&mut sorted);
                self.genres = Some((loaded.clone(), sorted.into()));
            }
        }
        let note = |text: String| {
            div()
                .text_color(theme::subdued())
                .child(text)
                .into_any_element()
        };
        let body = match (&query.data, query.failed()) {
            (None, Some(error)) => note(error_text(error)),
            (None, None) => waiting(160.),
            (Some(genres), _) if genres.is_empty() => note(t("search.noGenres")),
            (Some(_), _) => match &self.genres {
                Some((_, sorted)) => {
                    let width = page_width(&self.scroll, window, cx) - 2. * GAP;
                    tiles(sorted.clone(), tile_columns(width))
                }
                None => waiting(160.),
            },
        };
        // The last row of tiles brings the space below the page with it.
        let tiled = query.data.as_ref().is_some_and(|genres| !genres.is_empty());
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .px(u(GAP))
            .pt(u(GAP))
            .when(!tiled, |this| this.pb(u(GAP)))
            .child(heading(t("search.browseAll")))
            .child(body)
            .into_any_element()
    }
}

fn tiles(genres: Rc<[Genre]>, columns: usize) -> AnyElement {
    let rows = genres.len().div_ceil(columns);
    virtual_rows(
        "genres",
        move |_, window| (rows, upx(TILE_HEIGHT + GAP, window)),
        move |row, _, window, cx| {
            let first = row * columns;
            let mut cells = Vec::with_capacity(columns);
            for i in first..first + columns {
                cells.push(match genres.get(i) {
                    Some(genre) => tile(i, genre, window, cx),
                    // Keeps the tiles of a short last row as wide as the others.
                    None => div()
                        .flex_basis(relative(0.))
                        .flex_grow(1.)
                        .into_any_element(),
                });
            }
            div()
                .flex()
                .items_start()
                .gap(u(GAP))
                .size_full()
                .children(cells)
                .into_any_element()
        },
    )
    .into_any_element()
}

fn tile(index: usize, genre: &Genre, window: &mut Window, cx: &mut App) -> AnyElement {
    let state = Interaction::new(("genre", index), window, cx);
    let name = SharedString::from(genre.name.clone());
    let route = Route::Genre(genre.name.clone());
    let count = genre.album_count.filter(|&count| count > 0).map(|count| {
        div()
            .mt_auto()
            .type_sm()
            .text_color(theme::white(0.75))
            .child(t_with("search.albumsCount", &[("count", count.into())]))
    });
    state
        .track(div().id(("genre", index)))
        .role(Role::Link)
        .aria_label(name.clone())
        .relative()
        .flex_basis(relative(0.))
        .flex_grow(1.)
        .min_w_0()
        .h(u(TILE_HEIGHT))
        .cursor_pointer()
        .child(
            scaled_layer(state.scale(1.02, 1.02))
                .rounded(u(8.))
                .bg(theme::hex(genre_color(&genre.name))),
        )
        .children(state.ring(8., cx))
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .p(u(16.))
                .overflow_hidden()
                .text_color(theme::white(1.))
                .child(div().line_clamp(2).type_px(20., 25.).bold().child(name))
                .children(count),
        )
        .on_click(move |_, _, cx| cx.navigate(route.clone()))
        .into_any_element()
}

// --- Results --------------------------------------------------------------------------------------

impl SearchPage {
    fn results(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let query = data::search(&self.text, cx);
        let server = cx.server_id().to_owned();
        if let Some(loaded) = &query.data {
            let known = self.shown.as_ref();
            if !known.is_some_and(|shown| Arc::ptr_eq(&shown.data, loaded)) {
                self.shown = Some(Shown {
                    server: server.clone(),
                    data: loaded.clone(),
                    tracks: Arc::new(loaded.tracks.clone()),
                });
            }
        } else if query.failed().is_some()
            || self
                .shown
                .as_ref()
                .is_some_and(|shown| shown.server != server)
        {
            self.shown = None;
        }

        let Some(shown) = &self.shown else {
            return match query.failed() {
                Some(error) => div()
                    .p(u(GAP))
                    .text_color(theme::subdued())
                    .child(error_text(error))
                    .into_any_element(),
                None => waiting(256.),
            };
        };
        let (result, tracks) = (shown.data.clone(), shown.tracks.clone());

        if result.tracks.is_empty() && result.albums.is_empty() && result.artists.is_empty() {
            return self.nothing_found();
        }

        let filter = self.filter.effective(&result);
        let width = page_width(&self.scroll, window, cx);
        let name = t_with("search.context", &[("query", self.text.clone().into())]);
        let context = PlayContext::new(ContextKind::Search, None, &name);
        let chips = self.chips(&result, filter, window, cx);
        let page = div()
            .flex()
            .flex_col()
            .gap(u(GAP))
            .pt(u(16.))
            .pb(u(32.))
            .child(chips);

        match filter {
            SearchFilter::All => self
                .overview(page, result, context, width, window, cx)
                .into_any_element(),
            SearchFilter::Tracks => {
                let played = tracks.clone();
                let list = TrackList::new(
                    "tracks",
                    tracks,
                    &self.scroll,
                    width - 2. * GAP,
                    move |index, _, cx| {
                        let tracks = (*played).clone();
                        cx.update_player(|player| {
                            player.play_tracks(tracks, index, context.clone());
                        });
                    },
                )
                .origin("search");
                page.child(div().px(u(GAP)).child(list)).into_any_element()
            }
            SearchFilter::Albums => {
                let (texts, albums) = (result.clone(), result);
                let grid = card_grid(
                    "albums",
                    width - GAP,
                    albums.albums.len(),
                    move |i| album_subtitle_text(&texts.albums[i]),
                    move |i, width, _, cx| {
                        album_card(&albums.albums[i], width, cx).into_any_element()
                    },
                    window,
                    cx,
                )
                .into_any_element();
                page.child(div().px(u(12.)).child(grid)).into_any_element()
            }
            SearchFilter::Artists => {
                let count = result.artists.len();
                let grid = card_grid(
                    "artists",
                    width - GAP,
                    count,
                    |_| t("search.typeArtist"),
                    move |i, width, _, cx| artist_card(&result, i, width, cx).into_any_element(),
                    window,
                    cx,
                )
                .into_any_element();
                page.child(div().px(u(12.)).child(grid)).into_any_element()
            }
        }
    }

    fn nothing_found(&self) -> AnyElement {
        let title = t_with(
            "search.noResultsTitle",
            &[("query", self.text.clone().into())],
        );
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(u(8.))
            .px(u(GAP))
            .py(u(96.))
            .text_center()
            .child(div().w_full().type_2xl().bold().tight().child(title))
            .child(
                div()
                    .w_full()
                    .text_color(theme::subdued())
                    .child(t("search.noResultsHint")),
            )
            .into_any_element()
    }

    /// The filter chips; only those that would show something.
    fn chips(
        &self,
        result: &SearchResult,
        chosen: SearchFilter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut chips = Vec::new();
        for (i, filter) in SearchFilter::ALL.into_iter().enumerate() {
            if !filter.is_available(result) {
                continue;
            }
            let on = filter == chosen;
            let state = Interaction::new(("chip", i), window, cx);
            let label = SharedString::from(t(filter.key()));
            let background = if on {
                theme::text()
            } else {
                theme::mix(theme::white(0.1), theme::white(0.2), state.hover)
            };
            let chip = state
                .track(div().id(("chip", i)))
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(u(32.))
                .px(u(16.))
                .rounded_full()
                .bg(background)
                .type_sm()
                .semibold()
                .text_color(if on { theme::black(1.) } else { theme::text() })
                .cursor_pointer()
                .children(state.ring(16., cx))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.filter = filter;
                    cx.notify();
                }));
            chips.push(chip);
        }
        div()
            .id("filters")
            .role(Role::Group)
            .aria_label(t("search.filters"))
            .flex()
            .flex_wrap()
            .gap(u(8.))
            .px(u(GAP))
            .children(chips)
            .into_any_element()
    }

    /// Without a filter: the top result beside the first tracks, then artists and albums.
    fn overview(
        &self,
        page: gpui::Div,
        result: Arc<SearchResult>,
        context: PlayContext,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let wide = window.viewport_size().width / upx(1., window) >= WIDE;
        let inner = width - 2. * GAP;
        let (left, right) = if wide { split(inner) } else { (inner, inner) };

        let top = pick_top_result(&result, &self.text).map(|top| {
            let card = top_card(&top, &result, &context, window, cx);
            div()
                .flex()
                .flex_col()
                .flex_none()
                .gap(u(12.))
                .w(u(left))
                .child(heading(t("search.topResult")))
                .child(card)
        });
        let mut rows = Vec::new();
        for (index, track) in result.tracks.iter().take(TOP_TRACK_ROWS).enumerate() {
            rows.push(compact_row(index, track, &result, &context, window, cx));
        }
        let tracks = (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .flex_none()
                .min_w_0()
                .gap(u(12.))
                .w(u(right))
                .child(heading(t("search.tracks")))
                .child(div().flex().flex_col().children(rows))
        });

        let app: &App = cx;
        let artists = shelf(
            "artists",
            t("search.artists"),
            None,
            width,
            result.artists.len(),
            |i, width| artist_card(&result, i, width, app).into_any_element(),
        )
        .map(IntoElement::into_any_element);
        let albums = shelf(
            "albums",
            t("search.albums"),
            None,
            width,
            result.albums.len(),
            |i, width| album_card(&result.albums[i], width, app).into_any_element(),
        )
        .map(IntoElement::into_any_element);

        page.child(
            div()
                .flex()
                .items_start()
                .when(!wide, |this| this.flex_col())
                .gap(u(GAP))
                .px(u(GAP))
                .children(top)
                .children(tracks),
        )
        .children(artists)
        .children(albums)
    }
}

fn artist_card(result: &SearchResult, index: usize, width: f32, cx: &App) -> MediaCard {
    let artist = &result.artists[index];
    let (id, name) = (artist.id.clone(), artist.name.clone());
    let playing = cx
        .player()
        .is_context_playing(ContextKind::Artist, Some(&artist.id));
    MediaCard::new(
        SharedString::from(format!("artist-{}", artist.id)),
        Route::Artist(artist.id.clone()),
        artist.name.clone(),
        width,
    )
    .cover(artist.cover.as_deref())
    .fallback(Fallback::Artist)
    .round()
    .subtitle(t("search.typeArtist"))
    .play(playing, move |_, cx| play_artist(&id, &name, cx))
}

/// The large "Top result" card: cover, name, kind, and a play button under the pointer.
fn top_card(
    top: &TopResult,
    result: &Arc<SearchResult>,
    context: &PlayContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let facts = card_facts(top);
    let playing = match top {
        TopResult::Artist(artist) => cx
            .player()
            .is_context_playing(ContextKind::Artist, Some(&artist.id)),
        TopResult::Album(album) => cx
            .player()
            .is_context_playing(ContextKind::Album, Some(&album.id)),
        TopResult::Track(_) => cx.player().is_context_playing(ContextKind::Search, None),
    };
    let state = Interaction::new("top-result", window, cx);
    let shown = playing || state.hovered || state.focus_within;
    let shown = transition("top-play", shown, 200, window, cx);

    let play: Act = match top {
        TopResult::Artist(artist) => {
            let (id, name) = (artist.id.clone(), artist.name.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| play_artist(&id, &name, cx))
        }
        TopResult::Album(album) => {
            let (id, name) = (album.id.clone(), album.name.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| play_album(&id, &name, cx))
        }
        TopResult::Track(track) => {
            let index = result.tracks.iter().position(|other| other.id == track.id);
            let (result, context) = (result.clone(), context.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let tracks = result.tracks.clone();
                cx.update_player(|player| {
                    player.play_tracks(tracks, index.unwrap_or(0), context.clone());
                });
            })
        }
    };
    let button = (shown > 0.).then(|| {
        div()
            .absolute()
            .right(u(20.))
            .bottom(u(20. - 8. * (1. - shown)))
            .opacity(shown)
            .child(
                PlayButton::new("top-result-play", playing, move |window, cx| {
                    play(window, cx)
                })
                .size(48.),
            )
    });

    let (round, fallback) = match top {
        TopResult::Artist(_) => (true, Fallback::Artist),
        TopResult::Album(_) => (false, Fallback::Album),
        TopResult::Track(_) => (false, Fallback::Track),
    };
    let title = SharedString::from(facts.title);
    let subtitle = (!facts.subtitle.is_empty()).then(|| {
        div()
            .min_w_0()
            .truncate()
            .text_color(theme::subdued())
            .child(facts.subtitle)
    });
    let lit = if state.focused { 1. } else { state.hover };

    let card = div().id("top-result");
    // Without an album there is nothing to open.
    let card = match facts.route {
        Some(route) => state
            .track(card)
            .role(Role::Link)
            .aria_label(title.clone())
            .cursor_pointer()
            .on_click(move |_, _, cx| cx.navigate(route.clone())),
        None => state.track_pointer(card),
    };
    card.relative()
        .flex()
        .flex_col()
        .gap(u(20.))
        .w_full()
        .p(u(20.))
        .rounded(u(8.))
        .bg(theme::mix(theme::elevated(), theme::highlight(), lit))
        .children(state.ring(8., cx))
        .child(
            Cover::new(facts.cover.as_deref(), 92.)
                .round(round)
                .fallback(fallback),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .id("top-title")
                        .truncate()
                        .type_3xl()
                        .bold()
                        .tight()
                        .tip(title.clone())
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(u(8.))
                        .min_w_0()
                        .mt(u(8.))
                        .type_sm()
                        .children(subtitle)
                        .child(
                            div()
                                .flex_none()
                                .px(u(12.))
                                .py(u(4.))
                                .rounded_full()
                                .bg(theme::surface())
                                .bold()
                                .child(t(facts.chip)),
                        ),
                ),
        )
        .children(button)
        .into_any_element()
}

/// A row of the short track list beside the top result. Double click or Enter plays.
fn compact_row(
    index: usize,
    track: &Arc<Track>,
    result: &Arc<SearchResult>,
    context: &PlayContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = Interaction::new(("hit", index), window, cx);
    let current = cx.player().is_current_track(&track.server_id, &track.id);
    let title_color = if current {
        cx.accent().base
    } else {
        theme::text()
    };
    let drag: TrackDrag = Rc::new(DraggedTracks::new(
        "search",
        vec![track.clone()],
        vec![index],
    ));
    let (result, context, menu_track) = (result.clone(), context.clone(), track.clone());

    state
        .track(div().id(("hit", index)))
        .role(Role::Button)
        .aria_label(track.title.clone())
        .flex()
        .items_center()
        .gap(u(12.))
        .w_full()
        .h(u(56.))
        .px(u(8.))
        .rounded(u(4.))
        .type_sm()
        .when(state.focused, |this| this.bg(theme::white(0.1)))
        .hover(|style| style.bg(theme::white(0.1)))
        .child(
            Cover::new(track.cover.as_deref(), 40.)
                .fallback(Fallback::Track)
                .flat(),
        )
        .child(
            div()
                .flex_grow(1.)
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .type_base()
                        .text_color(title_color)
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(theme::subdued())
                        .child(track.artist_line.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .tabular()
                .text_color(theme::subdued())
                .child(format_duration(track.duration_ms)),
        )
        .on_click(move |event, _, cx| {
            let play = match event {
                ClickEvent::Keyboard(key) => matches!(key.button, KeyboardButton::Enter),
                _ => event.click_count() == 2,
            };
            if play {
                let tracks = result.tracks.clone();
                cx.update_player(|player| player.play_tracks(tracks, index, context.clone()));
            }
        })
        .on_mouse_down(
            MouseButton::Right,
            move |event: &MouseDownEvent, window, cx| {
                let menu = track_menu(vec![menu_track.clone()], |menu| menu, cx);
                open_menu(menu, Anchor::Point(event.position), window, cx);
            },
        )
        .on_drag(drag, |drag, offset, _, cx| drag_label(drag, offset, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use musify_core::model::{Album, Artist};

    use super::*;

    #[test]
    fn as_many_genre_tiles_as_fit() {
        assert_eq!(tile_columns(100.), 1);
        assert_eq!(tile_columns(383.), 1);
        assert_eq!(tile_columns(384.), 2);
        assert_eq!(tile_columns(508.), 2);
        assert_eq!(tile_columns(600.), 3);
    }

    #[test]
    fn the_top_result_takes_two_fifths() {
        let (left, right) = split(508.);
        assert!((left - 193.6).abs() < 0.001);
        assert!((right - 290.4).abs() < 0.001);
    }

    #[test]
    fn the_card_says_what_it_found() {
        let artist = card_facts(&TopResult::Artist(Artist {
            id: "ar".to_owned(),
            name: "Aurora".to_owned(),
            ..Artist::default()
        }));
        assert_eq!(artist.subtitle, "");
        assert_eq!(artist.chip, "search.typeArtist");
        assert_eq!(artist.route, Some(Route::Artist("ar".to_owned())));

        let album = card_facts(&TopResult::Album(Album {
            id: "al".to_owned(),
            artist_line: "Aurora".to_owned(),
            ..Album::default()
        }));
        assert_eq!(album.subtitle, "Aurora");
        assert_eq!(album.route, Some(Route::Album("al".to_owned())));

        // A track without an album leads nowhere.
        let track = card_facts(&TopResult::Track(Arc::new(Track::default())));
        assert_eq!(track.chip, "search.typeTrack");
        assert_eq!(track.route, None);
    }
}
