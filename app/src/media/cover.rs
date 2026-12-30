//! Cover art: square or round, with an icon where there is no picture.

use gpui::prelude::*;
use gpui::{App, BoxShadow, SharedString, Window, div, linear_color_stop, linear_gradient};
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
    source: Source,
    size: f32,
    fill: bool,
    fallback: Fallback,
    round: bool,
    radius: f32,
    shadow: Vec<BoxShadow>,
}

enum Source {
    None,
    Cover(String),
    Picture(SharedString),
}

impl Cover {
    /// `size` is the edge length in design pixels.
    pub fn new(cover: Option<&str>, size: f32) -> Self {
        Self {
            source: cover.map_or(Source::None, |cover| Source::Cover(cover.to_owned())),
            size,
            fill: false,
            fallback: Fallback::default(),
            round: false,
            radius: 4.,
            shadow: cover_shadow(),
        }
    }

    /// Shows this picture if there is one, instead of the cover (see `state::artist_image`).
    pub fn picture(mut self, picture: Option<SharedString>) -> Self {
        if let Some(picture) = picture {
            self.source = Source::Picture(picture);
        }
        self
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
        let source = match self.source {
            Source::None => None,
            Source::Cover(cover) => Some(picture_source(&cover, cx)),
            Source::Picture(source) => Some(source),
        };
        let state = source.map_or(ImageState::Missing, |source| {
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
                true => this.bg(linear_gradient(
                    135.,
                    linear_color_stop(accent.press, 0.),
                    linear_color_stop(accent.hover, 1.),
                )),
                false => this.bg(theme::highlight()),
            })
            .shadow(self.shadow)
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
