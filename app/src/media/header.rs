//! The head of album, playlist and similar pages: colored, with a big cover and title, and the row
//! with the play button. While scrolling, a compact bar takes over.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Div, IntoElement, SharedString, Window, div, linear_color_stop,
    linear_gradient,
};
use musify_core::color::darken;
use musify_ui::theme::shadow;
use musify_ui::*;

use super::{Act, Cover, Fallback, PlayButton, header_color};
use crate::state::CoverColor;

/// Height of the compact bar.
const BAR: f32 = 64.;
/// Scroll distance over which the bar's background fades in before the header is gone.
const FADE: f32 = 160.;
/// Space above and below the row with the play button, and the button's size.
const ROW_PADDING: f32 = 24.;
const BUTTON: f32 = 56.;
/// The color below the header runs out after this distance.
const RUN_OUT: f32 = 232.;

type Art = Box<dyn FnOnce(f32) -> AnyElement>;

/// The compact bar's background fades in while the header scrolls away; its play button and title
/// appear once the big play button is gone, so there is never a second one.
#[derive(IntoElement)]
pub struct PageHeader {
    scroll: Scroll,
    width: f32,
    kind: SharedString,
    title: SharedString,
    cover: Option<String>,
    fallback: Fallback,
    round: bool,
    picture: Option<SharedString>,
    art: Option<Art>,
    color: Option<CoverColor>,
    description: Option<AnyElement>,
    meta: Vec<AnyElement>,
    play: (bool, Act),
    actions: Vec<AnyElement>,
    title_action: Option<AnyElement>,
    cover_action: Option<(SharedString, Icon, Act)>,
}

/// Font size of the title; `share` is a hundredth of the header's inner width.
fn title_size(title: &str, share: f32) -> f32 {
    match title.chars().count() {
        0..=16 => (7. * share).clamp(32., 96.),
        17..=32 => (5.5 * share).clamp(32., 72.),
        33..=60 => (4. * share).clamp(28., 48.),
        _ => (3. * share).clamp(24., 32.),
    }
}

impl PageHeader {
    /// `kind` is "Album", "Playlist" …, `width` the page's ([`super::page_width`]).
    pub fn new(
        scroll: &Scroll,
        width: f32,
        kind: impl Into<SharedString>,
        title: impl Into<SharedString>,
        playing: bool,
        on_play: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            scroll: scroll.clone(),
            width,
            kind: kind.into(),
            title: title.into(),
            cover: None,
            fallback: Fallback::default(),
            round: false,
            picture: None,
            art: None,
            color: None,
            description: None,
            meta: Vec::new(),
            play: (playing, Rc::new(on_play)),
            actions: Vec::new(),
            title_action: None,
            cover_action: None,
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
    pub fn round(mut self) -> Self {
        self.round = true;
        self
    }
    /// A picture that is not one of the server's covers (`state::artist_image`).
    pub fn picture(mut self, picture: Option<SharedString>) -> Self {
        self.picture = picture;
        self
    }
    /// Generated artwork instead of a cover; gets the edge length and should fill it.
    pub fn art<E: IntoElement>(mut self, draw: impl FnOnce(f32) -> E + 'static) -> Self {
        self.art = Some(Box::new(|size| draw(size).into_any_element()));
        self
    }
    /// Another color than the cover's.
    pub fn color(mut self, color: CoverColor) -> Self {
        self.color = Some(color);
        self
    }
    /// Up to two lines below the title.
    pub fn description(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }
    /// Adds a part to the last line: owner, year, number of tracks …
    pub fn meta(mut self, part: impl IntoElement) -> Self {
        self.meta.push(part.into_any_element());
        self
    }
    /// Adds a button beside the play button.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
    /// A small button beside the title.
    pub fn title_action(mut self, action: impl IntoElement) -> Self {
        self.title_action = Some(action.into_any_element());
        self
    }
    /// Makes the cover a button that shows its label under the pointer.
    pub fn cover_action(
        mut self,
        label: impl Into<SharedString>,
        icon: Icon,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.cover_action = Some((label.into(), icon, Rc::new(on_click)));
        self
    }
}

/// The bar at the top while the page is scrolled down.
fn compact_bar(
    fade: f32,
    compact: bool,
    color: CoverColor,
    title: SharedString,
    (playing, on_play): (bool, Act),
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let shown = transition("compact-bar", compact, 200, window, cx);
    div()
        .relative()
        .w_full()
        .h(u(BAR))
        .mb(u(-BAR))
        .when(compact, |this| this.block_mouse_except_scroll())
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .bg(theme::hex(darken(color, 0.6)).opacity(fade)),
        )
        .when(shown > 0., |this| {
            this.child(
                div()
                    .relative()
                    .top(u(8. * (1. - shown)))
                    .opacity(shown)
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .h_full()
                    .px(u(24.))
                    .child(
                        PlayButton::new("compact-play", playing, move |window, cx| {
                            on_play(window, cx);
                        })
                        .size(44.),
                    )
                    .child(div().min_w_0().truncate().type_2xl().bold().child(title)),
            )
        })
}

impl RenderOnce for PageHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let color = match self.color {
            Some(color) => color,
            None => header_color(self.cover.as_deref(), cx),
        };
        let tint = |alpha: f32| theme::hex(color).opacity(alpha);
        let share = (self.width - 48.) / 100.;
        let edge = (22. * share).clamp(128., 232.);

        let probe = Probe::new("page-header", window, cx);
        let unit = upx(1., window) / gpui::px(1.);
        let height = probe.bounds().size.height / gpui::px(1.) / unit;
        // How far the header reaches below the bar, and the play button.
        let below = height - self.scroll.top() / unit - BAR;
        let drawn = height > 0.;
        let fade = if drawn {
            (1. - below / FADE).clamp(0., 1.)
        } else {
            0.
        };
        let compact = drawn && below + ROW_PADDING + BUTTON <= 0.;
        let bar = compact_bar(
            fade,
            compact,
            color,
            self.title.clone(),
            self.play.clone(),
            window,
            cx,
        );

        let cover = match self.art {
            Some(draw) => div()
                .size(u(edge))
                .rounded(u(4.))
                .shadow(vec![shadow(4., 60., 0.5)])
                .child(draw(edge)),
            None => div().child(
                Cover::new(self.cover.as_deref(), edge)
                    .picture(self.picture)
                    .fallback(self.fallback)
                    .round(self.round),
            ),
        };
        let round = self.round;
        let cover = div()
            .relative()
            .flex_none()
            .group("cover")
            .child(cover)
            .children(self.cover_action.map(|(label, name, on_click)| {
                div()
                    .id("change-cover")
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(u(8.))
                    .map(|this| match round {
                        true => this.rounded_full(),
                        false => this.rounded(u(4.)),
                    })
                    .bg(theme::black(0.6))
                    .type_sm()
                    .bold()
                    .cursor_pointer()
                    .opacity(0.)
                    .group_hover("cover", |style| style.opacity(1.))
                    .child(icon(name).size(28.))
                    .child(label)
                    .on_click(move |_, window, cx| on_click(window, cx))
            }));

        let size = title_size(&self.title, share);
        let texts = div()
            .flex()
            .flex_1()
            .flex_col()
            .min_w_0()
            .gap(u(8.))
            .child(div().type_sm().semibold().child(self.kind))
            .child(
                div()
                    .group("title")
                    .flex()
                    .items_end()
                    .min_w_0()
                    .gap(u(12.))
                    .child(
                        div()
                            .min_w_0()
                            .line_clamp(3)
                            .type_px(size, size * 1.05)
                            .extrabold()
                            .tight()
                            .child(self.title),
                    )
                    .children(self.title_action.map(|action| {
                        div()
                            .flex_none()
                            .mb(u(5.6))
                            .opacity(0.6)
                            .group_hover("title", |style| style.opacity(1.))
                            .child(action)
                    })),
            )
            .children(self.description.map(|description| {
                div()
                    .line_clamp(2)
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(description)
            }))
            .when(!self.meta.is_empty(), |this| {
                this.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(u(4.))
                        .type_sm()
                        .children(self.meta),
                )
            });

        let (playing, on_play) = self.play;
        let row = ROW_PADDING * 2. + BUTTON;
        div()
            .flex()
            .flex_none()
            .flex_col()
            .w_full()
            .child(sticky(0., None, bar))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_none()
                    .items_end()
                    .gap(u(24.))
                    .px(u(24.))
                    .pt(u(80.))
                    .pb(u(24.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(tint(1.), 0.),
                        linear_color_stop(tint(0.55), 1.),
                    ))
                    .child(probe.watch())
                    .child(cover)
                    .child(texts),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(24.))
                    .h(u(row))
                    .px(u(24.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(tint(0.35), 0.),
                        linear_color_stop(tint(0.35 * (1. - row / RUN_OUT)), 1.),
                    ))
                    .child(PlayButton::new("play", playing, move |window, cx| {
                        on_play(window, cx);
                    }))
                    .when(!self.actions.is_empty(), |this| {
                        this.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(u(16.))
                                .children(self.actions),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_are_smaller() {
        assert!((title_size("Neon Circuits", 5.08) - 35.56).abs() < 0.001);
        assert_eq!(title_size("Neon Circuits", 20.), 96.);
        assert_eq!(title_size(&"a".repeat(32), 5.), 32.);
        assert_eq!(title_size(&"a".repeat(33), 10.), 40.);
        assert_eq!(title_size(&"a".repeat(61), 5.), 24.);
    }
}
