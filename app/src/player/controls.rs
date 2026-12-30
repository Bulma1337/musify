//! What the player bar, the full screen and the miniplayer share.

use gpui::prelude::*;
use gpui::{App, ElementId};
use musify_core::model::{StarrableKind, Track};
use musify_ui::*;

use crate::media::HeartIcon;
use crate::state::AppState as _;
use crate::state::actions::{is_starred, set_starred};

/// The heart beside the title of the playing track. `size` is that of the icon in design pixels.
pub fn like_button(id: impl Into<ElementId>, track: &Track, size: f32, cx: &App) -> IconButton {
    use musify_core::i18n::t;

    let starred = is_starred(StarrableKind::Track, &track.id, track.starred, cx);
    let label = if starred {
        "menu.removeFromLiked"
    } else {
        "menu.addToLiked"
    };
    let heart = gpui::SharedString::from(format!("heart-{}", track.id));
    let track_id = track.id.clone();
    IconButton::new(id, Icon::Heart, t(label))
        .active(starred)
        .disabled(cx.is_offline())
        .content(move |scale| HeartIcon::new(heart, starred, size).scale(scale))
        .on_click(move |_, _, cx| {
            set_starred(StarrableKind::Track, vec![track_id.clone()], !starred, cx);
        })
}
