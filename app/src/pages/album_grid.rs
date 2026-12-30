//! All albums of a kind ("Show all" of a shelf), loaded block by block while scrolling.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Window, canvas, div, linear_color_stop, linear_gradient,
};
use musify_core::i18n::t;
use musify_core::model::{Album, AlbumListOptions, AlbumListType};
use musify_ui::*;

use crate::media::*;
use crate::state::data::{self, error_text};
use crate::state::{self, AppState as _, Query};

/// Albums of one request.
const PAGE_SIZE: usize = 60;
/// The next block is asked for when the end of the grid is this close to the visible part.
const AHEAD: f32 = 600.;

/// What is shown, kept until a block changes: thousands of albums are not put together every frame.
#[derive(Default)]
struct Loaded {
    pages: Vec<Arc<Vec<Album>>>,
    albums: Arc<Vec<Album>>,
    subtitles: Vec<String>,
    /// The server may have more.
    more: bool,
}

pub struct AlbumGridPage {
    kind: AlbumListType,
    scroll: Scroll,
    /// Blocks asked for so far.
    wanted: usize,
    server: String,
    loaded: Loaded,
}

impl AlbumGridPage {
    pub fn new(kind: AlbumListType, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            kind,
            scroll: Scroll::new(),
            wanted: 1,
            server: cx.server_id().to_owned(),
            loaded: Loaded::default(),
        }
    }
}

fn title_key(kind: AlbumListType) -> &'static str {
    match kind {
        AlbumListType::RecentlyPlayed => "browse.recentlyPlayed",
        AlbumListType::RecentlyAdded => "browse.recentlyAdded",
        AlbumListType::MostPlayed => "browse.mostPlayed",
        AlbumListType::Random => "browse.random",
        AlbumListType::Starred => "browse.starred",
        AlbumListType::AlphabeticalByName => "browse.alphabeticalByName",
        AlbumListType::AlphabeticalByArtist => "browse.alphabeticalByArtist",
        AlbumListType::HighestRated => "browse.highestRated",
        AlbumListType::ByYear => "browse.byYear",
        AlbumListType::ByGenre => "browse.byGenre",
    }
}

/// The `n`-th block, which starts after `offset` albums.
fn block(kind: AlbumListType, n: usize, offset: usize, cx: &mut App) -> Query<Vec<Album>> {
    // "Random" is a new selection on every visit.
    let stale = match kind {
        AlbumListType::Random => Duration::ZERO,
        _ => data::STALE,
    };
    cx.query(format!("albums/{kind:?}/page/{n}"), stale, move |fetch| {
        let options = AlbumListOptions {
            size: Some(PAGE_SIZE as u32),
            offset: Some(offset as u32),
            ..AlbumListOptions::default()
        };
        fetch.provider.album_list(kind, &options)
    })
}

/// The albums of all blocks, each once, and whether another block is worth asking for: the last one
/// was full and brought something new. (A library that changes, or "random", repeats albums.)
fn merge(pages: &[Arc<Vec<Album>>]) -> (Vec<Album>, bool) {
    let mut seen = HashSet::new();
    let mut albums = Vec::new();
    let mut added = 0;
    for page in pages {
        let before = albums.len();
        let new = page.iter().filter(|album| seen.insert(album.id.as_str()));
        albums.extend(new.cloned());
        added = albums.len() - before;
    }
    let full = pages.last().is_some_and(|page| page.len() >= PAGE_SIZE);
    (albums, full && added > 0)
}

/// Whether both are the very same blocks.
fn same(a: &[Arc<Vec<Album>>], b: &[Arc<Vec<Album>>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

fn spinner(size: f32) -> Div {
    div()
        .w_full()
        .flex()
        .center()
        .text_color(theme::subdued())
        .child(Spinner::new(size))
}

fn note(text: String, padding: f32) -> AnyElement {
    div()
        .py(u(padding))
        .text_color(theme::subdued())
        .child(text)
        .into_any_element()
}

impl AlbumGridPage {
    /// Collects the blocks that are there, and starts loading the missing one. Returns whether one
    /// is on its way, and what went wrong.
    fn load(&mut self, cx: &mut Context<Self>) -> (bool, Option<String>) {
        if self.server != cx.server_id() {
            self.server = cx.server_id().to_owned();
            self.wanted = 1;
            self.loaded = Loaded::default();
        }
        let mut pages: Vec<Arc<Vec<Album>>> = Vec::with_capacity(self.wanted);
        let (mut offset, mut pending, mut error) = (0, false, None);
        for n in 0..self.wanted {
            let query = block(self.kind, n, offset, cx);
            if let Some(failed) = &query.error {
                error = Some(error_text(failed));
            }
            // Data dropped after a long time elsewhere must not shorten the page meanwhile.
            let Some(page) = query.data.or_else(|| self.loaded.pages.get(n).cloned()) else {
                pending = query.error.is_none();
                break;
            };
            let full = page.len() >= PAGE_SIZE;
            offset += page.len();
            pages.push(page);
            if !full {
                break;
            }
        }
        if !same(&pages, &self.loaded.pages) {
            let (albums, more) = merge(&pages);
            self.loaded = Loaded {
                subtitles: albums.iter().map(album_subtitle_text).collect(),
                albums: Arc::new(albums),
                pages,
                more,
            };
        }
        (pending, error)
    }

    /// Lies below the grid and asks for the next block once it comes near the visible part.
    fn sentinel(&self, pending: bool, failed: bool, cx: &mut Context<Self>) -> Div {
        let asked = self.wanted;
        // Not while a block is on its way, and no endless retries after a failure.
        let can_load = self.loaded.more && self.loaded.pages.len() == asked && !failed;
        let page = cx.entity().downgrade();
        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .h(u(64.))
            .children(pending.then(|| spinner(24.)))
            .children(can_load.then(|| {
                canvas(
                    move |bounds, window, cx| {
                        let edge = window.content_mask().bounds.bottom() + upx(AHEAD, window);
                        if bounds.top() > edge {
                            return;
                        }
                        // Not while drawing: the change has to start another frame.
                        cx.defer(move |cx| {
                            page.update(cx, |page, cx| {
                                if page.wanted == asked {
                                    page.wanted += 1;
                                    cx.notify();
                                }
                            })
                            .ok();
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full()
            }))
    }

    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (pending, error) = self.load(cx);
        if self.loaded.pages.is_empty() {
            return match error {
                Some(error) => note(error, 32.),
                None => spinner(32.).py(u(96.)).into_any_element(),
            };
        }
        if self.loaded.albums.is_empty() {
            return match error {
                Some(error) => note(error, 32.),
                None => note(t("browse.empty"), 32.),
            };
        }
        let width = page_width(&self.scroll, window, cx) - 48.;
        let (albums, subtitles) = (self.loaded.albums.clone(), &self.loaded.subtitles);
        let grid = card_grid(
            "albums",
            width,
            albums.len(),
            |i| subtitles[i].clone(),
            move |i, width, _, cx| album_card(&albums[i], width, cx).into_any_element(),
            window,
            cx,
        )
        .into_any_element();
        let failed = error.is_some();
        div()
            .flex()
            .flex_col()
            .child(grid)
            .children(error.map(|error| note(error, 16.)))
            .child(self.sentinel(pending, failed, cx))
            .into_any_element()
    }
}

impl Render for AlbumGridPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tint = cx.accent().soft();
        let content = self.content(window, cx);
        let page = div()
            .relative()
            .px(u(24.))
            .pt(u(64.))
            .pb(u(40.))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(u(240.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(tint, 0.),
                        linear_color_stop(tint.opacity(0.), 1.),
                    )),
            )
            .child(
                div()
                    .relative()
                    .mb(u(16.))
                    .px(u(12.))
                    .type_3xl()
                    .extrabold()
                    .tight()
                    .child(t(title_key(self.kind))),
            )
            .child(content);
        scroll_area("albums", &self.scroll).child(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(ids: std::ops::Range<usize>) -> Arc<Vec<Album>> {
        let album = |id: usize| Album {
            id: id.to_string(),
            ..Album::default()
        };
        Arc::new(ids.map(album).collect())
    }

    #[test]
    fn a_full_block_may_have_a_successor() {
        assert!(!merge(&[]).1);
        assert!(merge(&[page(0..60)]).1);
        assert!(!merge(&[page(0..59)]).1);
        let (albums, more) = merge(&[page(0..60), page(60..70)]);
        assert_eq!((albums.len(), more), (70, false));
    }

    #[test]
    fn repeated_albums_are_shown_once() {
        let (albums, more) = merge(&[page(0..60), page(30..90)]);
        assert_eq!((albums.len(), more), (90, true));
        // Nothing new: asking on would never end.
        let (albums, more) = merge(&[page(0..60), page(0..60)]);
        assert_eq!((albums.len(), more), (60, false));
    }

    #[test]
    fn only_new_data_rebuilds_the_list() {
        let first = page(0..2);
        assert!(same(&[first.clone()], &[first.clone()]));
        assert!(!same(&[first.clone()], &[page(0..2)]));
        assert!(!same(&[first], &[]));
    }
}
