//! Cover art: square or round, with an icon where there is no picture.

use gpui::prelude::*;
use gpui::{App, BoxShadow, Window, div};
use musify_ui::theme::cover_shadow;
use musify_ui::*;

use crate::state::picture_source;

/// The icon where there is no picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fallback {
    Track,
    #[default]
    Album,
    Playlist,
    Artist,
    /// White on the accent color.
    Liked,
}

impl Fallback {
    fn icon(self) -> Icon {
        match self {
            Self::Track => Icon::Music,
            Self::Album => Icon::Disc3,
            Self::Playlist => Icon::ListMusic,
            Self::Artist => Icon::Mic2,
            Self::Liked => Icon::Heart,
        }
    }
}

#[derive(IntoElement)]
pub struct Cover {
    cover: Option<String>,
    size: f32,
    fill: bool,
    fallback: Fallback,
    round: bool,
    radius: f32,
    shadow: Vec<BoxShadow>,
}

impl Cover {
    /// `size` is the edge length in design pixels.
    pub fn new(cover: Option<&str>, size: f32) -> Self {
        Self {
            cover: cover.map(str::to_owned),
            size,
            fill: false,
            fallback: Fallback::default(),
            round: false,
            radius: 4.,
            shadow: cover_shadow(),
        }
    }

    pub fn fallback(mut self, fallback: Fallback) -> Self {
        self.fallback = fallback;
        self
    }

    pub fn round(mut self, round: bool) -> Self {
        self.round = round;
        self
    }

    /// Radius of the corners (default 4).
    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn flat(self) -> Self {
        self.shadow(Vec::new())
    }

    pub fn shadow(mut self, shadow: Vec<BoxShadow>) -> Self {
        self.shadow = shadow;
        self
    }

    /// As large as the element around it, which is about `size` large.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

impl RenderOnce for Cover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = self.cover.map_or(ImageState::Missing, |cover| {
            let source = picture_source(&cover, cx);
            let px = picture_px(self.size, window);
            Images::get(&ImageKey { source, px }, cx)
        });
        let liked = self.fallback == Fallback::Liked;
        let accent = cx.accent();
        let (round, radius) = (self.round, self.radius);
        div()
            .relative()
            .flex_none()
            .map(|this| match self.fill {
                true => this.size_full(),
                false => this.size(u(self.size)),
            })
            .map(|this| match round {
                true => this.rounded_full(),
                false => this.rounded(u(radius)),
            })
            .map(|this| match liked {
                true => this.bg(theme::slanted(
                    135.,
                    1.,
                    1.,
                    (accent.press, 0.),
                    (accent.base, 0.5),
                )),
                false => this.bg(theme::highlight()),
            })
            .shadow(self.shadow)
            // The third color lies over the lower half, because gradients have two stops.
            .when(liked, |this| {
                let clear = accent.hover.opacity(0.);
                this.child(theme::slanted_layer(
                    135.,
                    (clear, 0.5),
                    (accent.hover, 1.),
                    radius,
                ))
            })
            .map(|this| match state {
                ImageState::Ready(image) => {
                    this.child(picture(image).size_full().map(|image| match round {
                        true => image.rounded_full(),
                        false => image.rounded(u(radius)),
                    }))
                }
                ImageState::Loading => this,
                ImageState::Missing => {
                    let icon = icon(self.fallback.icon())
                        .size(self.size * 0.36)
                        .stroke(1.5)
                        .filled(liked)
                        .color(if liked {
                            theme::white(1.)
                        } else {
                            theme::subdued()
                        });
                    this.center().child(icon)
                }
            })
    }
}
