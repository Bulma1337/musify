//! The building blocks of pages with music: covers, cards, page headers, track lists and what
//! belongs to them. They know the app's state; the plain controls are in `musify-ui`.

mod badges;
mod card;
mod cover;
mod downloads;
mod grid;
mod header;
mod heart;
mod play_button;
mod shuffle;
mod track_list;
mod track_menu;

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, ElementId, SharedString, Stateful, Window, div};
use musify_core::i18n::t;
use musify_core::model::{Album, ArtistRef, Track};
use musify_core::provider::{ErrorKind, ProviderError};
use musify_ui::*;

use crate::shell::main_width;
use crate::state::data::error_text;
use crate::state::{AppState as _, CoverColor, Route, cover_color};

pub use badges::{downloaded_glyph, explicit_badge, quality_badge};
pub use card::MediaCard;
pub use cover::{Cover, Fallback};
pub use downloads::{download_button, download_mark};
pub use grid::{card_grid, shelf};
pub use header::PageHeader;
pub use heart::HeartIcon;
pub use play_button::PlayButton;
pub use shuffle::shuffle_toggle;
pub use track_list::{TrackDrag, TrackList, drag_label, pull};
pub use track_menu::track_menu;

/// What a click does.
pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// The header color while the cover's is not known, or without a cover.
pub const FALLBACK_COLOR: CoverColor = 0x48_4a_58;

/// The color of a page header; a neutral slate while it loads.
pub fn header_color(cover: Option<&str>, cx: &mut App) -> CoverColor {
    cover_color(cover, cx).unwrap_or(FALLBACK_COLOR)
}

/// Width of a page's content in design pixels: the main view without the scrollbar.
pub fn page_width(scroll: &Scroll, window: &Window, cx: &App) -> f32 {
    let bar = if scroll.overflows() {
        musify_ui::scroll::SCROLLBAR
    } else {
        0.
    };
    main_width(window, cx) - bar
}

/// Adds artists to a text, each a link to their page.
pub fn artists(mut links: Links, artists: &[ArtistRef], last_separator: &str) -> Links {
    for (i, artist) in artists.iter().enumerate() {
        if i > 0 {
            let last = i + 1 == artists.len();
            links = links.text(if last { last_separator } else { ", " });
        }
        links = links.maybe_link(&artist.name, artist.id.clone().map(artist_page));
    }
    links
}

fn artist_page(id: String) -> impl Fn(&mut Window, &mut App) + 'static {
    move |_, cx| cx.navigate(Route::Artist(id.clone()))
}

/// The performers of a track, each a link to their page.
pub fn track_artists(id: impl Into<ElementId>, track: &Track) -> Links {
    if track.artists.is_empty() {
        Links::new(id).text(&track.artist_line)
    } else {
        artists(Links::new(id), &track.artists, ", ")
    }
}

/// "2015 • Kollegah & Farid Bang" under an album card, each artist a link to their page.
pub fn album_subtitle(id: impl Into<ElementId>, album: &Album) -> Links {
    let named: Vec<ArtistRef> = album
        .artists
        .iter()
        .filter(|artist| !artist.name.is_empty())
        .cloned()
        .collect();
    let mut links = Links::new(id);
    if let Some(year) = album.year {
        links = links.text(&year.to_string());
        if !named.is_empty() || !album.artist_line.is_empty() {
            links = links.text(" • ");
        }
    }
    if named.is_empty() {
        links.text(&album.artist_line)
    } else {
        artists(links, &named, " & ")
    }
}

/// The plain text of [`album_subtitle`].
pub fn album_subtitle_text(album: &Album) -> String {
    album_subtitle("", album).into_text()
}

/// The card of an album with its year and artists; its play button plays the album.
pub fn album_card(album: &Album, width: f32, cx: &App) -> MediaCard {
    use crate::state::actions::play_album;
    use musify_core::player::ContextKind;
    let (id, name) = (album.id.clone(), album.name.clone());
    let playing = cx
        .player()
        .is_context_playing(ContextKind::Album, Some(&album.id));
    MediaCard::new(
        SharedString::from(format!("album-{}", album.id)),
        Route::Album(album.id.clone()),
        album.name.clone(),
        width,
    )
    .cover(album.cover.as_deref())
    .subtitle(album_subtitle("artists", album))
    .play(playing, move |_, cx| play_album(&id, &name, cx))
}

/// Text that opens a page and is underlined under the pointer.
pub fn page_link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    route: Route,
) -> Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .cursor_pointer()
        .hover(|style| style.underline())
        .child(text.into())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.navigate(route.clone());
        })
}

/// A page while its content loads.
pub fn page_spinner() -> AnyElement {
    div()
        .w_full()
        .p(u(64.))
        .center()
        .child(Spinner::new(24.))
        .into_any_element()
}

/// A page whose content could not be loaded. `missing` is the text for something that does not exist.
pub fn page_error(error: &ProviderError, missing: &str) -> AnyElement {
    let text = if error.kind == ErrorKind::NotFound {
        t(missing)
    } else {
        error_text(error)
    };
    div()
        .p(u(24.))
        .text_color(theme::subdued())
        .child(text)
        .into_any_element()
}
