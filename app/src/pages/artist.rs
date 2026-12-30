//! An artist: popular tracks, albums, similar artists and the biography.

use std::cmp::Reverse;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Hsla, Role, SharedString, Stateful, TextRun, Window, div, font,
    linear_color_stop, linear_gradient,
};
use musify_core::html_text::strip_html;
use musify_core::i18n::t;
use musify_core::model::{
    Album, ArtistDetail, ArtistInfo, ArtistRef, ReleaseType, StarrableKind, Track,
};
use musify_core::player::{ContextKind, PlayContext};
use musify_ui::*;

use crate::media::*;
use crate::state::actions::{is_starred, play_artist, set_starred};
use crate::state::{self, AppState as _, Route, artist_image, data};

/// Popular tracks shown at first, and after "Show more".
const FEW_TRACKS: usize = 5;
const MANY_TRACKS: usize = 10;
/// Height of the compact bar, as on the other pages.
const BAR: f32 = 64.;
/// Scroll distance over which the bar's background fades in before the hero is gone.
const FADE: f32 = 160.;
/// Space around the play button below the hero, and the button's size.
const ROW_PADDING: f32 = 24.;
const BUTTON: f32 = 56.;
/// Lines of the biography while it is collapsed.
const BIO_LINES: usize = 6;

/// Which releases the discography shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    Popular,
    Albums,
    Singles,
}

impl Filter {
    const ALL: [Self; 3] = [Self::Popular, Self::Albums, Self::Singles];

    fn label(self) -> &'static str {
        match self {
            Self::Popular => "artist.filterPopular",
            Self::Albums => "artist.filterAlbums",
            Self::Singles => "artist.filterSingles",
        }
    }
}

/// The biography as plain text, kept so that it is not stripped and measured on every frame.
struct Biography {
    of: Arc<Option<ArtistInfo>>,
    text: SharedString,
    /// The width it was measured at (window pixels), and whether it was longer than the clamp.
    measured: Option<(f32, bool)>,
}

pub struct ArtistPage {
    id: String,
    scroll: Scroll,
    filter: Filter,
    all_tracks: bool,
    whole_biography: bool,
    biography: Option<Biography>,
}

impl ArtistPage {
    pub fn new(id: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            id,
            scroll: Scroll::new(),
            filter: Filter::default(),
            all_tracks: false,
            whole_biography: false,
            biography: None,
        }
    }
}

impl Render for ArtistPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = data::artist(&self.id, cx);
        let content = match (&query.data, query.failed()) {
            (Some(artist), _) => self.page(artist, window, cx),
            (None, Some(error)) => page_error(error, "artist.notFound"),
            (None, None) => page_spinner(),
        };
        scroll_area("artist", &self.scroll).child(content)
    }
}

/// Positions of the albums a filter shows, in their order.
fn shown_releases(albums: &[Album], filter: Filter) -> Vec<usize> {
    let kind = |album: &Album| album.release_type;
    let mut shown: Vec<usize> = (0..albums.len())
        .filter(|&i| match filter {
            Filter::Popular => true,
            Filter::Albums => matches!(kind(&albums[i]), None | Some(ReleaseType::Album)),
            Filter::Singles => matches!(
                kind(&albums[i]),
                Some(ReleaseType::Single | ReleaseType::Ep)
            ),
        })
        .collect();
    if filter == Filter::Popular {
        // Stable: albums played equally often keep the server's order.
        shown.sort_by_key(|&i| Reverse(albums[i].play_count.unwrap_or(0)));
    }
    shown
}

/// "2021 • Album" below a card of the discography.
fn release_subtitle(album: &Album) -> String {
    let kind = t(match album.release_type {
        Some(ReleaseType::Single) => "artist.typeSingle",
        Some(ReleaseType::Ep) => "artist.typeEp",
        Some(ReleaseType::Compilation) => "artist.typeCompilation",
        Some(ReleaseType::Live) => "artist.typeLive",
        _ => "artist.typeAlbum",
    });
    match album.year {
        Some(year) => format!("{year} • {kind}"),
        None => kind,
    }
}

/// `white-space: pre-line`: line breaks stay, other runs of spaces become one.
fn pre_line(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            let words = line.split([' ', '\t', '\r', '\u{c}']);
            let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
            words.join(" ")
        })
        .collect();
    lines.join("\n")
}

/// Font size of the name on the picture, for a hero this wide.
fn hero_title_size(width: f32) -> f32 {
    (width * 0.08).clamp(40., 96.)
}

/// Whether the biography needs more lines than the collapsed card shows.
fn overflows_clamp(text: &SharedString, width: f32, window: &Window) -> bool {
    let run = TextRun {
        len: text.len(),
        font: font(theme::FONT),
        color: theme::subdued(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let size = upx(14., window);
    let wrap = upx(width, window);
    window
        .text_system()
        .shape_text(text.clone(), size, &[run], Some(wrap), None)
        .map(|lines| {
            let count: usize = lines
                .iter()
                .map(|line| 1 + line.wrap_boundaries().len())
                .sum();
            count > BIO_LINES
        })
        .unwrap_or(false)
}

fn heading(key: &str) -> Div {
    div().type_2xl().bold().tight().child(t(key))
}

/// A small bold text that is a button ("Show more", "Read more").
fn text_button(
    id: &'static str,
    label: String,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let state = Interaction::new(id, window, cx);
    state
        .track(div().id(id))
        .role(Role::Button)
        .relative()
        .cursor_pointer()
        .type_sm()
        .bold()
        .children(state.ring(4., cx))
        .child(label)
}

fn favorite_button(artist: &ArtistDetail, cx: &App) -> IconButton {
    let id = artist.artist.id.clone();
    let favorite = is_starred(StarrableKind::Artist, &id, artist.artist.starred, cx);
    let heart = SharedString::from(format!("heart-{id}"));
    IconButton::new(
        "favorite",
        Icon::Heart,
        t(if favorite {
            "artist.unfavorite"
        } else {
            "artist.favorite"
        }),
    )
    .size(40.)
    .active(favorite)
    .content(move |scale| HeartIcon::new(heart, favorite, 28.).scale(scale))
    .on_click(move |_, _, cx| {
        set_starred(StarrableKind::Artist, vec![id.clone()], !favorite, cx);
        toast(
            t(if favorite {
                "artist.unfavorited"
            } else {
                "artist.favorited"
            }),
            cx,
        );
    })
}

impl ArtistPage {
    fn page(
        &mut self,
        artist: &Arc<ArtistDetail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = artist.artist.id.clone();
        let width = page_width(&self.scroll, window, cx);
        let info = data::artist_info(&id, cx).data;
        let extra = info.as_ref().and_then(|info| info.as_ref().as_ref());
        let picture = extra
            .and_then(|extra| extra.image_url.as_deref())
            .filter(|url| !url.is_empty())
            .map(|url| artist_image(&id, url, cx));

        let header = match picture {
            Some(picture) => self.hero(artist, picture, width, window, cx),
            None => self.plain_header(artist, width, cx),
        };
        let popular = self.popular(artist, width, window, cx);
        let discography = self.discography(artist, width, window, cx);
        let similar = extra.and_then(|extra| similar_artists(extra, width));
        let about = self.about(info.as_ref(), width, window, cx);

        div()
            .flex()
            .flex_col()
            .gap(u(40.))
            .pb(u(40.))
            .child(header)
            .children(popular)
            .children(discography)
            .children(similar)
            .children(about)
            .into_any_element()
    }

    /// The header of an artist without a large picture: the same as albums and playlists have.
    fn plain_header(&self, artist: &ArtistDetail, width: f32, cx: &App) -> AnyElement {
        let id = artist.artist.id.clone();
        let name = artist.artist.name.clone();
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Artist, Some(&id));
        PageHeader::new(
            &self.scroll,
            width,
            t("artist.kind"),
            name.clone(),
            playing,
            move |_, cx| play_artist(&id, &name, cx),
        )
        .cover(artist.artist.cover.as_deref())
        .fallback(Fallback::Artist)
        .round()
        .action(favorite_button(artist, cx))
        .into_any_element()
    }

    /// The large picture with the name on it, and the buttons below.
    fn hero(
        &self,
        artist: &ArtistDetail,
        picture_source: SharedString,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = artist.artist.id.clone();
        let name = artist.artist.name.clone();
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Artist, Some(&id));
        let unit = upx(1., window) / gpui::px(1.);
        let window_height = window.viewport_size().height / gpui::px(1.) / unit;
        let height = (window_height * 0.4).max(256.);

        // Loaded in coarse steps, so that resizing the window does not reload it all the time.
        let px = picture_px(width.max(height), window).div_ceil(256) * 256;
        let key = ImageKey {
            source: picture_source,
            px,
        };
        let image = match Images::get(&key, cx) {
            ImageState::Ready(image) => {
                Some(picture(image).absolute().top_0().left_0().size_full())
            }
            ImageState::Loading | ImageState::Missing => None,
        };

        // Three stops (surface, black/30, black/20) as two halves.
        let shade = |from: Hsla, to: Hsla| {
            linear_gradient(180., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
        };
        let size = hero_title_size(width);
        let top = div()
            .relative()
            .w_full()
            .h(u(height))
            .overflow_hidden()
            .children(image)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(u(height / 2.))
                    .bg(shade(theme::black(0.2), theme::black(0.3))),
            )
            .child(
                div()
                    .absolute()
                    .top(u(height / 2.))
                    .bottom_0()
                    .left_0()
                    .w_full()
                    .bg(shade(theme::black(0.3), theme::surface())),
            )
            .child(
                div()
                    .absolute()
                    .bottom(u(24.))
                    .left(u(24.))
                    .right_0()
                    .pr(u(24.))
                    .child(
                        div()
                            .line_clamp(2)
                            .text_ellipsis()
                            .type_px(size, size)
                            .extrabold()
                            .tight()
                            .child(name.clone()),
                    ),
            );

        let row = div()
            .flex()
            .items_center()
            .gap(u(24.))
            .px(u(24.))
            .pt(u(ROW_PADDING))
            .child(PlayButton::new("play", playing, move |_, cx| {
                play_artist(&id, &name, cx);
            }))
            .child(favorite_button(artist, cx));

        div()
            .flex()
            .flex_none()
            .flex_col()
            .w_full()
            .child(top)
            .child(row)
            .into_any_element()
    }

    fn popular(
        &self,
        artist: &ArtistDetail,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let who = ArtistRef {
            id: Some(artist.artist.id.clone()),
            name: artist.artist.name.clone(),
        };
        let tracks = data::top_tracks(&who, cx).data?;
        if tracks.is_empty() {
            return None;
        }
        let limit = if self.all_tracks {
            MANY_TRACKS
        } else {
            FEW_TRACKS
        };
        // The queue is what is visible, not everything the server sent.
        let visible: Arc<Vec<Arc<Track>>> = if tracks.len() <= limit {
            tracks.clone()
        } else {
            Arc::new(tracks[..limit].to_vec())
        };
        let context = PlayContext::new(
            ContextKind::Artist,
            Some(&artist.artist.id),
            &artist.artist.name,
        );
        let played = visible.clone();
        let list = TrackList::new(
            "popular",
            visible,
            &self.scroll,
            width - 48.,
            move |index, _, cx| {
                let tracks = (*played).clone();
                cx.update_player(|player| player.play_tracks(tracks, index, context.clone()));
            },
        )
        .no_album();

        let toggle = (tracks.len() > FEW_TRACKS).then(|| {
            let label = t(if self.all_tracks {
                "artist.showLess"
            } else {
                "artist.showMore"
            });
            let button = text_button("more-tracks", label, window, cx)
                .text_color(theme::subdued())
                .hover(|style| style.text_color(theme::text()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.all_tracks = !this.all_tracks;
                    cx.notify();
                }));
            div().flex().child(button)
        });

        Some(
            div()
                .flex()
                .flex_col()
                .gap(u(8.))
                .px(u(24.))
                .child(heading("artist.popular"))
                .child(list)
                .children(toggle),
        )
    }

    fn chip(&self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = ("filter", filter as usize);
        let state = Interaction::new(id, window, cx);
        let active = self.filter == filter;
        let (fill, color) = if active {
            (theme::text(), theme::backdrop())
        } else {
            let fill = mix(theme::highlight(), theme::press(), state.hover);
            (fill, theme::text())
        };
        state
            .track(div().id(id))
            .role(Role::Button)
            .aria_toggled(if active {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .h(u(32.))
            .px(u(16.))
            .rounded_full()
            .cursor_pointer()
            .bg(fill)
            .text_color(color)
            .type_sm()
            .medium()
            .children(state.ring(999., cx))
            .child(t(filter.label()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = filter;
                cx.notify();
            }))
    }

    fn discography(
        &self,
        artist: &Arc<ArtistDetail>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if artist.albums.is_empty() {
            return None;
        }
        let chips: Vec<Stateful<Div>> = Filter::ALL
            .into_iter()
            .map(|filter| self.chip(filter, window, cx))
            .collect();
        let shown = shown_releases(&artist.albums, self.filter);
        let releases = if shown.is_empty() {
            div()
                .px(u(12.))
                .py(u(16.))
                .text_color(theme::subdued())
                .child(t("artist.noReleases"))
                .into_any_element()
        } else {
            let shown = Arc::new(shown);
            let (cards, order) = (artist.clone(), shown.clone());
            card_grid(
                "releases",
                width - 24.,
                shown.len(),
                |i| release_subtitle(&artist.albums[shown[i]]),
                move |i, width, _, _| {
                    let album = &cards.albums[order[i]];
                    MediaCard::new(
                        SharedString::from(format!("album-{}", album.id)),
                        Route::Album(album.id.clone()),
                        album.name.clone(),
                        width,
                    )
                    .cover(album.cover.as_deref())
                    .subtitle(release_subtitle(album))
                    .into_any_element()
                },
                window,
                cx,
            )
            .into_any_element()
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap(u(12.))
                .px(u(12.))
                .child(heading("artist.discography").px(u(12.)))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(u(8.))
                        .px(u(12.))
                        .children(chips),
                )
                .child(releases),
        )
    }

    /// The stripped biography of this answer; `None` if there is no text.
    fn biography(&mut self, info: &Arc<Option<ArtistInfo>>) -> Option<&mut Biography> {
        let known = self
            .biography
            .as_ref()
            .is_some_and(|known| Arc::ptr_eq(&known.of, info));
        if !known {
            let html = info.as_ref().as_ref().and_then(|i| i.biography.as_deref());
            let text = pre_line(&strip_html(html.unwrap_or_default()));
            self.biography = Some(Biography {
                of: info.clone(),
                text: text.into(),
                measured: None,
            });
        }
        self.biography.as_mut().filter(|b| !b.text.is_empty())
    }

    fn about(
        &mut self,
        info: Option<&Arc<Option<ArtistInfo>>>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let expanded = self.whole_biography;
        let biography = self.biography(info?)?;
        // The page's and the card's padding on both sides.
        let inner = width - 96.;
        let overflowing = match biography.measured {
            Some((at, overflowing)) if at == inner => overflowing,
            _ => {
                let overflowing = overflows_clamp(&biography.text, inner, window);
                biography.measured = Some((inner, overflowing));
                overflowing
            }
        };
        let text = biography.text.clone();

        let toggle = (overflowing || expanded).then(|| {
            let label = t(if expanded {
                "artist.readLess"
            } else {
                "artist.readMore"
            });
            let button = text_button("read-more", label, window, cx)
                .hover(|style| style.underline())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.whole_biography = !this.whole_biography;
                    cx.notify();
                }));
            div().flex().child(button)
        });

        let paragraph = div()
            .w_full()
            .type_px(14., 21.)
            .text_color(theme::subdued())
            .when(!expanded, |this| this.line_clamp(BIO_LINES).text_ellipsis())
            .child(text);

        Some(
            div().px(u(24.)).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(12.))
                    .p(u(24.))
                    .rounded(u(8.))
                    .bg(theme::elevated())
                    .child(heading("artist.about"))
                    .child(paragraph)
                    .children(toggle),
            ),
        )
    }
}

/// "Fans also like"; nothing without similar artists, so that no empty gap is left.
fn similar_artists(info: &ArtistInfo, width: f32) -> Option<Div> {
    let similar = &info.similar_artists;
    let cards = shelf(
        "similar",
        t("artist.fansAlsoLike"),
        None,
        width - 24.,
        similar.len(),
        |i, width| {
            let artist = &similar[i];
            MediaCard::new(
                SharedString::from(format!("artist-{}", artist.id)),
                Route::Artist(artist.id.clone()),
                artist.name.clone(),
                width,
            )
            .cover(artist.cover.as_deref())
            .fallback(Fallback::Artist)
            .round()
            .subtitle(t("artist.kind"))
            .into_any_element()
        },
    )?;
    Some(div().px(u(12.)).child(cards))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_the_discography() {
        let album = |release_type, play_count| Album {
            release_type,
            play_count,
            ..Album::default()
        };
        let albums = [
            album(None, None),
            album(Some(ReleaseType::Single), Some(3)),
            album(Some(ReleaseType::Album), Some(9)),
            album(Some(ReleaseType::Ep), Some(3)),
            album(Some(ReleaseType::Live), None),
        ];
        assert_eq!(shown_releases(&albums, Filter::Popular), [2, 1, 3, 0, 4]);
        assert_eq!(shown_releases(&albums, Filter::Albums), [0, 2]);
        assert_eq!(shown_releases(&albums, Filter::Singles), [1, 3]);
    }

    #[test]
    fn keeps_line_breaks_and_collapses_spaces() {
        assert_eq!(pre_line("a   b \n\n  c\td"), "a b\n\nc d");
    }

    #[test]
    fn the_name_grows_with_the_hero() {
        assert_eq!(hero_title_size(300.), 40.);
        assert!((hero_title_size(556.) - 44.48).abs() < 0.001);
        assert_eq!(hero_title_size(2000.), 96.);
    }
}
