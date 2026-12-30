//! An album: its tracks by disc, and other albums of the artist.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Window, div};
use musify_core::downloads::{CollectionKind, album_spec};
use musify_core::i18n::format::format_long_duration;
use musify_core::i18n::{t, t_with};
use musify_core::model::{Album, AlbumDetail, ReleaseType, StarrableKind};
use musify_core::player::{ContextKind, PlayContext};
use musify_core::quality::{is_lossless, quality_label};
use musify_ui::*;

use crate::media::*;
use crate::state::actions::{is_starred, play_or_toggle_tracks, set_starred};
use crate::state::{self, AppState as _, Route, data};

pub struct AlbumPage {
    id: String,
    scroll: Scroll,
}

impl AlbumPage {
    pub fn new(id: String, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            id,
            scroll: Scroll::new(),
        }
    }
}

impl Render for AlbumPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = data::album(&self.id, cx);
        let content = match (&query.data, query.failed()) {
            (Some(album), _) => self.album(album, window, cx),
            (None, Some(error)) => page_error(error, "album.notFound"),
            (None, None) => page_spinner(),
        };
        scroll_area("album", &self.scroll).child(content)
    }
}

/// The text of the quality badge if every track has the same lossless format.
fn shared_quality(album: &AlbumDetail) -> Option<String> {
    let mut labels = album.tracks.iter().map(|track| {
        let format = &track.format;
        is_lossless(format).then(|| quality_label(format)).flatten()
    });
    let first = labels.next()??;
    labels
        .all(|label| label.as_ref() == Some(&first))
        .then_some(first)
}

fn kind(album: &Album) -> String {
    t(match album.release_type {
        Some(ReleaseType::Single) => "album.kindSingle",
        Some(ReleaseType::Ep) => "album.kindEp",
        Some(ReleaseType::Compilation) => "album.kindCompilation",
        Some(ReleaseType::Live) => "album.kindLive",
        _ => "album.kindAlbum",
    })
}

fn toggle_saved(id: &str, saved: bool, cx: &mut App) {
    set_starred(StarrableKind::Album, vec![id.to_owned()], !saved, cx);
    toast(
        t(if saved {
            "album.unsaved"
        } else {
            "album.saved"
        }),
        cx,
    );
}

/// The "…" menu.
fn more_menu(detail: &Arc<AlbumDetail>, saved: bool, cx: &App) -> Menu {
    let id = detail.album.id.clone();
    let (queued, next) = (detail.clone(), detail.clone());
    let artist = detail.album.artists.first().and_then(|a| a.id.clone());
    let (label, sign) = if saved {
        let sign = icon(Icon::CircleCheck).color(cx.accent().base);
        ("album.removeFromLibrary", sign)
    } else {
        ("album.addToLibrary", icon(Icon::CirclePlus))
    };
    Menu::new()
        .item(
            MenuItem::new(t(label))
                .icon(sign.size(18.))
                .disabled(cx.is_offline())
                .on_select(move |_, cx| toggle_saved(&id, saved, cx)),
        )
        .separator()
        .item(
            MenuItem::new(t("album.addToQueue"))
                .icon(icon(Icon::ListEnd).size(18.))
                .on_select(move |_, cx| {
                    cx.update_player(|player| player.add_to_queue(queued.tracks.clone()));
                    toast(t("album.addedToQueue"), cx);
                }),
        )
        .item(
            MenuItem::new(t("album.playNext"))
                .icon(icon(Icon::ListStart).size(18.))
                .on_select(move |_, cx| {
                    cx.update_player(|player| player.play_next(next.tracks.clone()));
                    toast(t("album.playingNext"), cx);
                }),
        )
        .items(artist.map(|id| {
            MenuItem::new(t("album.goToArtist"))
                .icon(icon(Icon::Mic2).size(18.))
                .on_select(move |_, cx| cx.navigate(Route::Artist(id.clone())))
        }))
}

impl AlbumPage {
    fn album(
        &self,
        detail: &Arc<AlbumDetail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let album = &detail.album;
        let width = page_width(&self.scroll, window, cx);
        let context = PlayContext::new(ContextKind::Album, Some(&album.id), &album.name);
        let main_artist = album.artists.first();
        let artist = main_artist
            .and_then(|artist| artist.id.as_deref())
            .and_then(|id| data::artist(id, cx).data);

        div()
            .flex()
            .flex_col()
            .pb(u(40.))
            .child(self.header(detail, &context, artist.as_deref(), width, window, cx))
            .child(self.tracks(detail, context, width))
            .children(artist.and_then(|artist| {
                let name = main_artist?.name.clone();
                let others: Vec<&Album> = artist
                    .albums
                    .iter()
                    .filter(|other| other.id != album.id)
                    .collect();
                let more = main_artist?.id.clone().map(Route::Artist);
                let title = t_with("album.moreFrom", &[("artist", name.into())]);
                let cards = shelf(
                    "more",
                    title,
                    more,
                    width - 24.,
                    others.len(),
                    |i, width| {
                        let album = others[i];
                        MediaCard::new(
                            album.id.clone(),
                            Route::Album(album.id.clone()),
                            album.name.clone(),
                            width,
                        )
                        .cover(album.cover.as_deref())
                        .when_some(album.year, |card, year| card.subtitle(year.to_string()))
                        .into_any_element()
                    },
                )?;
                Some(div().mt(u(32.)).px(u(12.)).child(cards))
            }))
            .into_any_element()
    }

    fn header(
        &self,
        detail: &Arc<AlbumDetail>,
        context: &PlayContext,
        artist: Option<&musify_core::model::ArtistDetail>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PageHeader {
        let album = &detail.album;
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Album, Some(&album.id));
        let saved = is_starred(StarrableKind::Album, &album.id, album.starred, cx);

        let last = album.artists.len().saturating_sub(1);
        let names = album.artists.iter().enumerate().map(|(i, credit)| {
            let picture = (i == 0).then(|| {
                let cover = artist.and_then(|artist| artist.artist.cover.as_deref());
                Cover::new(cover, 24.)
                    .round(true)
                    .fallback(Fallback::Artist)
                    .flat()
            });
            let name = match &credit.id {
                Some(id) => page_link(
                    ("artist", i),
                    credit.name.clone(),
                    Route::Artist(id.clone()),
                )
                .into_any_element(),
                None => credit.name.clone().into_any_element(),
            };
            div()
                .flex()
                .items_center()
                .gap(u(6.))
                .bold()
                .children(picture)
                .child(name)
                .when(i < last, |this| this.child(",\u{a0}"))
        });
        let count = t_with("album.tracks", &[("count", detail.tracks.len().into())]);
        let duration = format_long_duration(album.duration_ms);

        let play = {
            let (context, detail) = (context.clone(), detail.clone());
            move |_: &mut Window, cx: &mut App| {
                play_or_toggle_tracks(context.clone(), detail.tracks.clone(), cx);
            }
        };
        let shuffled = detail.clone();
        let spec = detail.clone();
        let (id, heart) = (album.id.clone(), format!("heart-{}", album.id));
        let save = IconButton::new(
            "save",
            Icon::Heart,
            t(if saved { "album.unsave" } else { "album.save" }),
        )
        .size(40.)
        .active(saved)
        .disabled(cx.is_offline())
        .content(move |scale| {
            HeartIcon::new(gpui::SharedString::from(heart), saved, 28.).scale(scale)
        })
        .on_click(move |_, _, cx| toggle_saved(&id, saved, cx));

        let place = Probe::new("more", window, cx);
        let (below, shown) = (place.clone(), detail.clone());
        let more = div().relative().child(place.element()).child(
            IconButton::new("more", Icon::Ellipsis, t("album.more"))
                .size(40.)
                .icon_size(28.)
                .on_click(move |_, window, cx| {
                    let menu = more_menu(&shown, saved, cx);
                    open_menu(menu, Anchor::below(below.bounds()), window, cx);
                }),
        );

        let mut header = PageHeader::new(
            &self.scroll,
            width,
            kind(album),
            album.name.clone(),
            playing,
            play,
        )
        .cover(album.cover.as_deref());
        for name in names {
            header = header.meta(name);
        }
        if let Some(year) = album.year {
            header = header.meta(format!("\u{a0}• {year}"));
        }
        header = header
            .meta(format!("\u{a0}• {count}"))
            .meta(format!("\u{a0}• {duration}"));
        if let Some(quality) = shared_quality(detail) {
            header = header.meta(quality_badge(&quality, true, cx).ml(u(8.)));
        }
        header
            .action(shuffle_toggle(
                "shuffle",
                context.clone(),
                move || shuffled.tracks.clone(),
                t("album.shuffle"),
                cx,
            ))
            .action(save)
            .action(download_button(
                CollectionKind::Album,
                &album.id,
                move || album_spec((*spec).clone()),
                cx,
            ))
            .action(more)
    }

    fn tracks(&self, detail: &Arc<AlbumDetail>, context: PlayContext, width: f32) -> gpui::Div {
        let list = if detail.tracks.is_empty() {
            div()
                .py(u(24.))
                .text_color(theme::subdued())
                .child(t("album.empty"))
                .into_any_element()
        } else {
            let played = detail.clone();
            TrackList::new(
                "tracks",
                detail.clone(),
                &self.scroll,
                width - 48.,
                move |index, _, cx| {
                    let tracks = played.tracks.clone();
                    cx.update_player(|player| player.play_tracks(tracks, index, context.clone()));
                },
            )
            .no_cover()
            .no_album()
            .discs(detail.disc_titles.clone())
            .track_numbers()
            .origin(format!("album:{}", detail.album.id))
            .into_any_element()
        };
        div()
            .px(u(24.))
            .child(list)
            .children(detail.album.year.map(|year| {
                let date = year.to_string().into();
                div()
                    .mt(u(24.))
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(t_with("album.released", &[("date", date)]))
            }))
    }
}

#[cfg(test)]
mod tests {
    use musify_core::model::{AudioFormat, Track};

    use super::*;

    #[test]
    fn the_quality_is_shown_if_all_tracks_share_it() {
        let album = |formats: &[(&str, u32)]| AlbumDetail {
            tracks: formats
                .iter()
                .map(|(codec, bits)| {
                    Arc::new(Track {
                        format: AudioFormat {
                            codec: Some((*codec).to_owned()),
                            bit_depth: Some(*bits),
                            sample_rate: Some(96_000),
                            ..AudioFormat::default()
                        },
                        ..Track::default()
                    })
                })
                .collect(),
            ..AlbumDetail::default()
        };
        assert_eq!(shared_quality(&album(&[])), None);
        assert_eq!(
            shared_quality(&album(&[("flac", 24), ("flac", 24)])).as_deref(),
            Some("FLAC 24/96")
        );
        assert_eq!(shared_quality(&album(&[("flac", 24), ("flac", 16)])), None);
        assert_eq!(shared_quality(&album(&[("mp3", 0), ("mp3", 0)])), None);
    }
}
