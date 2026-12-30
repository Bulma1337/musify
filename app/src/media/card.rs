//! Cards of albums, playlists, artists and mixes in shelves and grids.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, Role, SharedString, Window, div};
use musify_ui::button::scaled_layer;
use musify_ui::theme::cover_shadow;
use musify_ui::*;

use super::{Act, Cover, Fallback, PlayButton};
use crate::state::{AppState as _, Route};

/// Space around the content of a card.
const PADDING: f32 = 12.;
const GAP: f32 = 8.;
/// Height of the title, and of a line of the subtitle.
const TITLE: f32 = 21.;
const SUBTITLE: f32 = 20.;

/// Height of a card with this many lines of subtitle.
pub(super) fn card_height(width: f32, subtitle_lines: usize) -> f32 {
    width + GAP + TITLE + SUBTITLE * subtitle_lines as f32
}

/// Width of the texts of a card.
pub(super) fn text_width(width: f32) -> f32 {
    width - 2. * PADDING
}

/// Draws the artwork of a card with this edge length.
type Art = Box<dyn FnOnce(f32) -> AnyElement>;

/// A click opens the page; the play button appears under the pointer and stays while it plays.
#[derive(IntoElement)]
pub struct MediaCard {
    id: ElementId,
    route: Route,
    title: SharedString,
    width: f32,
    cover: Option<String>,
    fallback: Fallback,
    round: bool,
    art: Option<Art>,
    subtitle: Option<AnyElement>,
    play: Option<(bool, Act)>,
}

impl MediaCard {
    /// `width` in design pixels, from [`super::shelf`] or [`super::card_grid`].
    pub fn new(
        id: impl Into<ElementId>,
        route: Route,
        title: impl Into<SharedString>,
        width: f32,
    ) -> Self {
        Self {
            id: id.into(),
            route,
            title: title.into(),
            width,
            cover: None,
            fallback: Fallback::default(),
            round: false,
            art: None,
            subtitle: None,
            play: None,
        }
    }

    pub fn cover(mut self, cover: Option<&str>) -> Self {
        self.cover = cover.map(str::to_owned);
        self
    }

    pub fn fallback(mut self, fallback: Fallback) -> Self {
        self.fallback = fallback;
        self
    }

    /// A round picture (artists).
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }

    /// Generated artwork instead of a cover; gets the edge length and should fill it.
    pub fn art<E: IntoElement>(mut self, draw: impl FnOnce(f32) -> E + 'static) -> Self {
        self.art = Some(Box::new(|size| draw(size).into_any_element()));
        self
    }

    /// Up to two lines below the title: a text or [`Links`].
    pub fn subtitle(mut self, subtitle: impl IntoElement) -> Self {
        self.subtitle = Some(subtitle.into_any_element());
        self
    }

    /// `playing`: whether it is what plays at the moment.
    pub fn play(
        mut self,
        playing: bool,
        on_play: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.play = Some((playing, Rc::new(on_play)));
        self
    }
}

impl RenderOnce for MediaCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let state = Interaction::new(id.clone(), window, cx);
        let grown = transition((id.clone(), "cover"), state.hovered, 300, window, cx);
        let edge = self.width - 2. * PADDING;
        let play = self.play.map(|(playing, on_play)| {
            let shown = playing || state.hovered || state.focus_within;
            let shown = transition((id.clone(), "play"), shown, 200, window, cx);
            (shown > 0.).then(|| {
                div()
                    .absolute()
                    .right(u(8.))
                    .bottom(u(8. * shown))
                    .opacity(shown)
                    .child(
                        PlayButton::new("play", playing, move |window, cx| on_play(window, cx))
                            .size(48.),
                    )
            })
        });
        let art = match self.art {
            Some(draw) => div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .rounded(u(4.))
                .shadow(cover_shadow())
                .child(draw(edge)),
            None => scaled_layer(1. + 0.02 * grown).child(
                Cover::new(self.cover.as_deref(), edge)
                    .fallback(self.fallback)
                    .round(self.round)
                    .fill(),
            ),
        };
        let lit = if state.focused { 1. } else { state.hover };
        let route = self.route;
        let title = self.title;
        state
            .track(div().id(id))
            .role(Role::Link)
            .aria_label(title.clone())
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(GAP))
            .w(u(self.width))
            .p(u(PADDING))
            .cursor_pointer()
            .child(
                scaled_layer(1. - 0.02 * state.press)
                    .rounded(u(6.))
                    .bg(theme::highlight().opacity(lit)),
            )
            .children(state.ring(6., cx))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .size(u(edge))
                    .child(art)
                    .children(play.flatten()),
            )
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .child(
                        div()
                            .id("title")
                            .truncate()
                            .type_px(14., TITLE)
                            .bold()
                            .tip(title.clone())
                            .child(title),
                    )
                    .children(self.subtitle.map(|subtitle| {
                        div()
                            .line_clamp(2)
                            .type_px(14., SUBTITLE)
                            .text_color(theme::subdued())
                            .child(subtitle)
                    })),
            )
            .on_click(move |_, _, cx| cx.navigate(route.clone()))
    }
}
