//! The shuffle button beside a page's play button.

use gpui::{App, ElementId, SharedString};
use musify_core::i18n::t;
use musify_core::model::Tracks;
use musify_core::player::{PlayContext, ShuffleMode};
use musify_ui::*;

use crate::state::AppState as _;

/// Lit while shuffle is on (like the one in the player bar) and toggles it. Turning it on starts the
/// page at a random track unless it is what plays already. `label` is its name while it is off.
pub fn shuffle_toggle(
    id: impl Into<ElementId>,
    context: PlayContext,
    tracks: impl Fn() -> Tracks + 'static,
    label: impl Into<SharedString>,
    cx: &App,
) -> IconButton {
    let on = cx.player().queue().shuffle() != ShuffleMode::Off;
    let label = if on {
        t("player.shuffleOff").into()
    } else {
        label.into()
    };
    IconButton::new(id, Icon::Shuffle, label)
        .size(40.)
        .icon_size(24.)
        .active(on)
        .on_click(move |_, _, cx| {
            cx.update_player(|player| {
                if on {
                    player.set_shuffle(ShuffleMode::Off);
                    return;
                }
                player.set_shuffle(ShuffleMode::Shuffle);
                if !player.is_context_active(context.kind, context.id.as_deref()) {
                    let ticket = player.ticket();
                    player.play_loaded(ticket, tracks(), None, context.clone());
                }
            });
        })
}
