//! The now playing panel: cover, lyrics, artists and credits.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, ElementId, Entity, Role, SharedString, Window, div};
use musify_core::html_text::strip_html;
use musify_core::i18n::format::{format_date, format_duration, format_number};
use musify_core::i18n::t;
use musify_core::model::{ArtistInfo, ArtistRef, Track};
use musify_core::quality::{is_lossless, quality_label};
use musify_ui::*;

use super::panel_header;
use crate::media::{Cover, Fallback, track_artists};
use crate::pages::LyricsPreview;
use crate::player::like_button;
use crate::state::{self, AppState as _, Route, artist_image, data};

/// Artist profiles shown at most (features and collaborations).
const MAX_ARTISTS: usize = 4;
/// The size pictures are loaded for. Fixed, so that resizing the panel does not load them again.
const PICTURE: f32 = 340.;
/// Far more than the clamped lines can show; keeps the layout of very long biographies cheap.
const MAX_BIOGRAPHY: usize = 600;

/// The biography of an artist as shown, and the data it was made from.
struct Biography {
    from: Arc<Option<ArtistInfo>>,
    text: Option<SharedString>,
}

pub struct NowPlayingPanel {
    scroll: Scroll,
    lyrics: Entity<LyricsPreview>,
    /// By artist id. Stripping the HTML is not something to do on every frame.
    biographies: HashMap<String, Biography>,
}

impl NowPlayingPanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            lyrics: cx.new(LyricsPreview::new),
            biographies: HashMap::new(),
        }
    }
}

impl Render for NowPlayingPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = div().flex().flex_col().size_full().min_h_0();
        let Some(track) = cx.player().track().cloned() else {
            return panel
                .child(panel_header(t("nowPlaying.title"), None))
                .child(
                    div()
                        .px(u(16.))
                        .type_sm()
                        .text_color(theme::subdued())
                        .child(t("nowPlaying.nothing")),
                );
        };
        let queue = cx.player().queue();
        let title = match &queue.context {
            Some(context) => context.name.clone(),
            None => t("nowPlaying.title"),
        };
        let next = queue
            .manual()
            .first()
            .or_else(|| queue.upcoming(0))
            .map(|item| item.track.clone());

        let bar = if self.scroll.overflows() {
            musify_ui::scroll::SCROLLBAR
        } else {
            0.
        };
        let width = cx.layout().right_width as f32 - 32. - bar;

        let cover = div().flex_none().size(u(width)).child(
            Cover::new(track.cover.as_deref(), PICTURE)
                .fallback(Fallback::Track)
                .radius(8.)
                .fill(),
        );
        let heading = heading(&track, window, cx);
        let artists = self.artist_cards(&track, width - 32., window, cx);
        let credits = credits_card(&track, cx);
        let next = next.map(|track| {
            card(t("nowPlaying.nextInQueue"))
                .child(div().px(u(8.)).pb(u(8.)).child(queue_row(&track)))
        });

        // No common gap: the lyrics card brings its own margin, so that without lyrics nothing
        // is left of it.
        let content = div()
            .flex()
            .flex_col()
            .px(u(16.))
            .pb(u(16.))
            .child(cover)
            .child(heading)
            .child(self.lyrics.clone())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(16.))
                    .children(artists)
                    .child(credits)
                    .children(next),
            );

        panel.child(panel_header(title, None)).child(
            div()
                .flex_1()
                .min_h_0()
                .child(scroll_area("now-playing", &self.scroll).child(content)),
        )
    }
}

/// Title, artists and the heart.
fn heading(track: &Track, window: &mut Window, cx: &mut App) -> Div {
    let id: ElementId = "now-playing-title".into();
    let state = Interaction::new(id.clone(), window, cx);
    let album = track.album.as_ref().map(|album| album.id.clone());
    let linked = album.is_some();
    // A key per track, so that the movement starts over with the next one.
    let marquee = SharedString::from(format!("now-playing-marquee-{}", track.id));
    let title = state
        .track(div().id(id))
        .relative()
        .type_2xl()
        .bold()
        .tip(track.title.clone())
        .when(linked && state.hovered, |this| this.underline())
        .child(Marquee::new(
            marquee,
            theme::surface(),
            div().child(track.title.clone()),
        ))
        .when_some(album, |this, album| {
            this.role(Role::Link)
                .aria_label(track.title.clone())
                .cursor_pointer()
                .on_click(move |_, _, cx| cx.navigate(Route::Album(album.clone())))
        })
        .children(state.ring(4., cx));

    div()
        .flex()
        .items_start()
        .gap(u(12.))
        .mt(u(16.))
        .mb(u(16.))
        .child(
            div().flex_1().min_w_0().child(title).child(
                div()
                    .truncate()
                    .type_px(14., 21.)
                    .text_color(theme::subdued())
                    .child(track_artists("now-playing-artists", track)),
            ),
        )
        .child(like_button("now-playing-like", track, 20., cx))
}

/// A box of the panel with its heading.
fn card(title: String) -> Div {
    div().rounded(u(8.)).bg(theme::elevated()).child(
        div()
            .px(u(16.))
            .pt(u(16.))
            .pb(u(8.))
            .type_px(14., 21.)
            .bold()
            .child(title),
    )
}

/// The artists with a page of their own, each once.
fn profiled_artists(artists: &[ArtistRef]) -> Vec<(&str, &str)> {
    let mut seen = HashSet::new();
    artists
        .iter()
        .filter_map(|artist| Some((artist.id.as_deref()?, artist.name.as_str())))
        .filter(|(id, _)| !id.is_empty() && seen.insert(*id))
        .take(MAX_ARTISTS)
        .collect()
}

/// A server biography as plain text, without the "Read more" link of Last.fm.
fn plain_biography(html: &str) -> String {
    // The line breaks of the source mean nothing, like in the browser.
    let words: Vec<String> = strip_html(html)
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let mut text = words.join(" ");
    let body = text.strip_suffix('.').unwrap_or(&text);
    // ASCII lowercasing keeps the byte positions.
    if body.to_ascii_lowercase().ends_with("read more on last.fm") {
        let keep = body.len() - "read more on last.fm".len();
        text.truncate(keep);
        text.truncate(text.trim_end().len());
    }
    if let Some((end, _)) = text.char_indices().nth(MAX_BIOGRAPHY) {
        text.truncate(end);
        text.push('…');
    }
    text
}

impl NowPlayingPanel {
    /// A profile for every artist of the track, not only the first. `width` is that of a profile.
    fn artist_cards(
        &mut self,
        track: &Track,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let artists = profiled_artists(&track.artists);
        self.biographies
            .retain(|id, _| artists.iter().any(|(artist, _)| artist == id));
        if artists.is_empty() {
            return None;
        }
        let compact = artists.len() > 1;
        let heading = t(if compact {
            "nowPlaying.aboutArtists"
        } else {
            "nowPlaying.aboutArtist"
        });
        let profiles: Vec<AnyElement> = artists
            .into_iter()
            .map(|(id, name)| self.profile(id, name, compact, width, window, cx))
            .collect();
        Some(
            card(heading).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(12.))
                    .px(u(16.))
                    .pb(u(16.))
                    .children(profiles),
            ),
        )
    }

    fn biography(&mut self, id: &str, info: &Arc<Option<ArtistInfo>>) -> Option<SharedString> {
        if let Some(known) = self.biographies.get(id)
            && Arc::ptr_eq(&known.from, info)
        {
            return known.text.clone();
        }
        let text = info
            .as_ref()
            .as_ref()
            .and_then(|info| info.biography.as_deref())
            .map(plain_biography)
            .filter(|text| !text.is_empty())
            .map(SharedString::from);
        let made = Biography {
            from: info.clone(),
            text: text.clone(),
        };
        self.biographies.insert(id.to_owned(), made);
        text
    }

    fn profile(
        &mut self,
        id: &str,
        name: &str,
        compact: bool,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let info = data::artist_info(id, cx).data;
        let bio = info.as_ref().and_then(|info| self.biography(id, info));
        let url = info
            .as_deref()
            .and_then(Option::as_ref)
            .and_then(|info| info.image_url.as_deref())
            .filter(|url| !url.is_empty());
        let picture_state = match url {
            Some(url) => {
                let source = artist_image(id, url, cx);
                let px = picture_px(PICTURE, window);
                Images::get(&ImageKey { source, px }, cx)
            }
            None => ImageState::Missing,
        };
        let height = width * if compact { 9. / 16. } else { 3. / 4. };
        let top = div().flex_none().w_full().h(u(height)).rounded_t(u(6.));
        let top = match picture_state {
            // Absolute, or the picture keeps its own shape and reaches below the box.
            ImageState::Ready(image) => top.relative().child(
                picture(image)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .rounded_t(u(6.)),
            ),
            ImageState::Loading => top,
            // Corner to corner. The accent is mixed into the card first: between a see-through and a
            // solid color the gradient would light up in the middle.
            ImageState::Missing => top.bg(theme::slanted(
                // Tailwind's "to bottom right": the middle line runs through the other corners.
                90. + (width / height).atan().to_degrees(),
                width,
                height,
                (
                    mix(theme::elevated(), cx.accent().base, cx.accent().soft().a),
                    0.,
                ),
                (theme::highlight(), 1.),
            )),
        };

        let element: ElementId = SharedString::from(format!("now-playing-artist-{id}")).into();
        let state = Interaction::new(element.clone(), window, cx);
        let name = SharedString::from(name.to_owned());
        let route = Route::Artist(id.to_owned());
        state
            .track(div().id(element))
            .role(Role::Link)
            .aria_label(name.clone())
            .relative()
            .flex()
            .flex_col()
            .rounded(u(6.))
            .bg(mix(
                theme::highlight().opacity(0.5),
                theme::highlight(),
                state.hover,
            ))
            .cursor_pointer()
            .child(top)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(u(6.))
                    .p(u(12.))
                    .child(
                        div()
                            .type_px(14., 21.)
                            .bold()
                            .when(state.hovered, |this| this.underline())
                            .child(name),
                    )
                    .children(bio.map(|bio| {
                        div()
                            .line_clamp(if compact { 3 } else { 4 })
                            .text_ellipsis()
                            .type_sm()
                            .text_color(theme::subdued())
                            .child(bio)
                    })),
            )
            .children(state.ring(6., cx))
            .on_click(move |_, _, cx| cx.navigate(route.clone()))
            .into_any_element()
    }
}

/// The known details of a track: the key of each label, and the value.
fn credit_rows(track: &Track) -> Vec<(&'static str, String)> {
    let format = &track.format;
    let rows = [
        (
            "nowPlaying.album",
            track.album.as_ref().map(|a| a.name.clone()),
        ),
        ("nowPlaying.year", track.year.map(|year| year.to_string())),
        ("nowPlaying.genre", Some(track.genres.join(", "))),
        ("nowPlaying.format", quality_label(format)),
        (
            "nowPlaying.sampleRate",
            format
                .sample_rate
                .filter(|rate| *rate > 0)
                .map(|rate| format!("{} kHz", format_number(f64::from(rate) / 1000.))),
        ),
        (
            "nowPlaying.bitDepth",
            format
                .bit_depth
                .filter(|bits| *bits > 0)
                .map(|bits| format!("{bits} Bit")),
        ),
        (
            "nowPlaying.bitRate",
            format
                .bit_rate
                .filter(|rate| *rate > 0.)
                .map(|rate| format!("{rate} kbit/s")),
        ),
        (
            "nowPlaying.replayGain",
            track
                .replay_gain
                .and_then(|gain| gain.track_gain)
                .map(|gain| format!("{gain:.2} dB")),
        ),
        (
            "nowPlaying.lastPlayed",
            track
                .last_played_at
                .as_deref()
                .map(|at| format_date(Some(at))),
        ),
    ];
    rows.into_iter()
        .filter_map(|(key, value)| Some((key, value.filter(|value| !value.is_empty())?)))
        .collect()
}

fn credits_card(track: &Track, cx: &App) -> Div {
    let lossless = is_lossless(&track.format);
    let accent = cx.accent().base;
    let rows = credit_rows(track).into_iter().map(|(key, value)| {
        let lit = lossless && key == "nowPlaying.format";
        div()
            .child(div().type_xs().text_color(theme::subdued()).child(t(key)))
            .child(
                div()
                    .type_sm()
                    .when(lit, |this| this.text_color(accent))
                    .child(value),
            )
    });
    card(t("nowPlaying.credits")).child(
        div()
            .flex()
            .flex_col()
            .gap(u(12.))
            .px(u(16.))
            .pb(u(16.))
            .children(rows),
    )
}

/// The track that comes next.
fn queue_row(track: &Track) -> impl IntoElement {
    div()
        .id("now-playing-next")
        .flex()
        .items_center()
        .gap(u(12.))
        .rounded(u(6.))
        .p(u(8.))
        .hover(|style| style.bg(theme::highlight()))
        .child(
            Cover::new(track.cover.as_deref(), 48.)
                .fallback(Fallback::Track)
                .flat(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .type_px(14., 21.)
                        .child(track.title.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .type_sm()
                        .text_color(theme::subdued())
                        .child(track.artist_line.clone()),
                ),
        )
        .child(
            div()
                .flex_none()
                .type_sm()
                .tabular()
                .text_color(theme::subdued())
                .child(format_duration(track.duration_ms)),
        )
}

#[cfg(test)]
mod tests {
    use musify_core::model::AudioFormat;

    use super::*;

    #[test]
    fn each_artist_with_a_page_has_one_profile() {
        let artist = |id: Option<&str>, name: &str| ArtistRef {
            id: id.map(str::to_owned),
            name: name.to_owned(),
        };
        let artists = [
            artist(Some("a"), "A"),
            artist(None, "B"),
            artist(Some("a"), "A again"),
            artist(Some("c"), "C"),
            artist(Some("d"), "D"),
            artist(Some("e"), "E"),
            artist(Some("f"), "F"),
        ];
        let ids: Vec<&str> = profiled_artists(&artists).iter().map(|a| a.0).collect();
        assert_eq!(ids, ["a", "c", "d", "e"]);
    }

    #[test]
    fn biographies_are_plain_text() {
        let html = "<p>A <b>band</b>.</p>\n <a href=\"x\">Read more on Last.fm</a>.";
        assert_eq!(plain_biography(html), "A band.");
        assert_eq!(plain_biography("Read More on Last.fm"), "");
        let long = plain_biography(&"ä".repeat(MAX_BIOGRAPHY + 5));
        assert_eq!(long.chars().count(), MAX_BIOGRAPHY + 1);
    }

    #[test]
    fn unknown_details_are_left_out() {
        assert!(credit_rows(&Track::default()).is_empty());
        let track = Track {
            genres: vec!["Pop".to_owned(), "Rock".to_owned()],
            format: AudioFormat {
                bit_rate: Some(320.),
                ..AudioFormat::default()
            },
            ..Track::default()
        };
        assert_eq!(
            credit_rows(&track),
            [
                ("nowPlaying.genre", "Pop, Rock".to_owned()),
                ("nowPlaying.bitRate", "320 kbit/s".to_owned()),
            ]
        );
    }
}
