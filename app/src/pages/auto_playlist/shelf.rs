//! The automatic playlists on the home page.

use gpui::prelude::*;
use gpui::{AnyElement, App, Window};
use musify_core::auto_playlists::{AutoRef, auto_slug};
use musify_core::i18n::t;
use musify_core::player::ContextKind;

use super::{auto_cover, load, play_context, text_of};
use crate::media::*;
use crate::state::actions::play_or_toggle;
use crate::state::{AppState as _, Route, data};

/// Space between a card's edge and its artwork, on both sides together.
const CARD_PADDING: f32 = 24.;

/// Nothing while there is not enough history. `width` is that of the shelf in design pixels.
pub fn auto_shelf(width: f32, cx: &mut App) -> Option<AnyElement> {
    let lists = data::available_auto_playlists(cx).data?;
    let cx: &App = cx;
    let cards = shelf(
        "auto-playlists",
        t("autoPlaylists.shelfTitle"),
        None,
        width,
        lists.len(),
        |i, width| card(lists[i], width, cx),
    )?;
    Some(cards.into_any_element())
}

fn card(auto: AutoRef, width: f32, cx: &App) -> AnyElement {
    let context = play_context(auto);
    let playing = cx
        .player()
        .is_context_playing(ContextKind::Mix, context.id.as_deref());
    let art = auto_cover(auto, width - CARD_PADDING, cx);
    let slug = auto_slug(auto);
    let history = cx.services().history.clone();

    MediaCard::new(
        slug.clone(),
        Route::Auto(slug),
        text_of("title", auto),
        width,
    )
    .art(move |_| art)
    .subtitle(text_of("short", auto))
    .play(playing, move |_: &mut Window, cx: &mut App| {
        let history = history.clone();
        play_or_toggle(
            context.clone(),
            move |server| load(server, &history, auto).map(|list| list.tracks),
            cx,
        );
    })
    .into_any_element()
}
