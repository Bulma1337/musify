//! A playlist: its tracks can be filtered, reordered and removed.

mod edit;

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, PathPromptOptions, Stateful, Window, div};
use musify_core::downloads::{CollectionKind, playlist_spec};
use musify_core::i18n::format::format_long_duration;
use musify_core::i18n::{t, t_with};
use musify_core::model::{Playlist, PlaylistDetail, Track, Tracks};
use musify_core::player::{ContextKind, PlayContext};
use musify_core::provider::PlaylistChanges;
use musify_ui::*;

use crate::media::*;
use crate::state::actions::{
    add_to_queue, play_playlist, remove_from_playlist, remove_playlist_image, reorder_playlist,
    set_playlist_image, update_playlist,
};
use crate::state::data::{self, error_text};
use crate::state::{self, AppState as _};

/// Space at both sides of the header's button row, the play button and the gap beside it.
const ROW_TAKEN: f32 = 2. * 24. + 56. + 24.;

pub struct PlaylistPage {
    id: String,
    scroll: Scroll,
    filter: Entity<InputState>,
    /// The placeholder the field has; the language can change while the page is kept.
    placeholder: String,
    /// The rows that match the filter, kept so that they are not searched on every frame.
    filtered: Option<Filtered>,
}

struct Filtered {
    of: Arc<PlaylistDetail>,
    needle: String,
    tracks: Arc<Tracks>,
    /// The place of each shown row in the whole playlist.
    positions: Rc<[usize]>,
}

/// Positions of the tracks whose title, artists or album contain `needle` (in lower case).
fn matching(tracks: &[Arc<Track>], needle: &str) -> Vec<usize> {
    let has = |text: &str| text.to_lowercase().contains(needle);
    tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| {
            has(&track.title)
                || has(&track.artist_line)
                || track.album.as_ref().is_some_and(|album| has(&album.name))
        })
        .map(|(position, _)| position)
        .collect()
}

/// The places in the whole playlist of shown rows; `positions` is `None` without a filter.
fn whole_positions(positions: Option<&[usize]>, rows: &[usize]) -> Vec<usize> {
    match positions {
        Some(positions) => rows
            .iter()
            .filter_map(|&row| positions.get(row).copied())
            .collect(),
        None => rows.to_vec(),
    }
}

/// Whether the file has the ending of a picture that can be read. The file dialog can't filter.
fn is_image(file: &Path) -> bool {
    let endings = ["png", "jpg", "jpeg", "jfif", "webp", "gif", "bmp"];
    file.extension()
        .and_then(|ending| ending.to_str())
        .is_some_and(|ending| endings.iter().any(|e| ending.eq_ignore_ascii_case(e)))
}

fn choose_image(playlist: &Playlist, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let playlist = playlist.clone();
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let Some(file) = paths.into_iter().next() else {
            return;
        };
        cx.update(|cx| {
            if is_image(&file) {
                set_playlist_image(&playlist, file, cx);
            } else {
                toast_error(t("playlist.imageFailed"), cx);
            }
        });
    })
    .detach();
}

fn toggle_public(playlist: &Playlist, cx: &mut App) {
    let changes = PlaylistChanges {
        public: Some(!playlist.public),
        ..PlaylistChanges::default()
    };
    let message = t(if playlist.public {
        "playlist.nowPrivate"
    } else {
        "playlist.nowPublic"
    });
    update_playlist(&playlist.id, changes, message, cx, |_, _| {});
}

/// The "…" menu.
fn more_menu(detail: &Arc<PlaylistDetail>, cx: &App) -> Menu {
    let playlist = &detail.playlist;
    let editable = !playlist.read_only;
    let mut menu = Menu::new();

    if editable {
        let (edited, pictured) = (playlist.clone(), playlist.clone());
        menu = menu
            .item(
                MenuItem::new(t("playlist.editDetails"))
                    .icon(icon(Icon::Pencil))
                    .on_select(move |window, cx| edit::open_edit(&edited, window, cx)),
            )
            .item(
                MenuItem::new(t("playlist.changeImage"))
                    .icon(icon(Icon::ImagePlus))
                    .on_select(move |_, cx| choose_image(&pictured, cx)),
            );
        let covers = &cx.services().custom_covers;
        if covers.has(&playlist.server_id, &playlist.id) {
            let own = playlist.clone();
            menu = menu.item(
                MenuItem::new(t("playlist.removeImage"))
                    .icon(icon(Icon::ImageOff))
                    .on_select(move |_, cx| {
                        remove_playlist_image(&own, cx);
                        toast(t("playlist.imageRemoved"), cx);
                    }),
            );
        }
        let can_publish = cx
            .provider()
            .is_some_and(|server| server.capabilities().public_playlists);
        if can_publish {
            let toggled = playlist.clone();
            let (label, sign) = if playlist.public {
                ("playlist.makePrivate", Icon::Lock)
            } else {
                ("playlist.makePublic", Icon::Globe)
            };
            menu = menu.item(
                MenuItem::new(t(label))
                    .icon(icon(sign))
                    .on_select(move |_, cx| toggle_public(&toggled, cx)),
            );
        }
    }

    let queued = detail.clone();
    menu = menu.item(
        MenuItem::new(t("playlist.addToQueue"))
            .icon(icon(Icon::ListEnd))
            .disabled(detail.tracks.is_empty())
            .on_select(move |_, cx| add_to_queue(queued.tracks.clone(), cx)),
    );

    if editable {
        let deleted = playlist.clone();
        menu = menu.separator().item(
            MenuItem::new(t("playlist.delete"))
                .icon(icon(Icon::Trash2))
                .on_select(move |window, cx| edit::open_delete(&deleted, window, cx)),
        );
    }
    menu
}

impl PlaylistPage {
    pub fn new(id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let placeholder = t("playlist.filterPlaceholder");
        let filter = text_input("", placeholder.clone(), window, cx);
        cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            id,
            scroll: Scroll::new(),
            filter,
            placeholder,
            filtered: None,
        }
    }

    /// Brings `filtered` up to date with what is typed and with the loaded playlist.
    fn apply_filter(&mut self, detail: &Arc<PlaylistDetail>, cx: &App) {
        let needle = self.filter.read(cx).value().trim().to_lowercase();
        if needle.is_empty() {
            self.filtered = None;
            return;
        }
        let current = self
            .filtered
            .as_ref()
            .is_some_and(|kept| Arc::ptr_eq(&kept.of, detail) && kept.needle == needle);
        if current {
            return;
        }
        let positions = matching(&detail.tracks, &needle);
        let tracks = positions
            .iter()
            .filter_map(|&position| detail.tracks.get(position).cloned())
            .collect();
        self.filtered = Some(Filtered {
            of: detail.clone(),
            needle,
            tracks: Arc::new(tracks),
            positions: positions.into(),
        });
    }

    fn playlist(
        &mut self,
        detail: &Arc<PlaylistDetail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placeholder = t("playlist.filterPlaceholder");
        if placeholder != self.placeholder {
            self.placeholder.clone_from(&placeholder);
            self.filter.update(cx, |filter, cx| {
                filter.set_placeholder(placeholder, window, cx);
            });
        }
        self.apply_filter(detail, cx);
        let width = page_width(&self.scroll, window, cx);
        let header = self.header(detail, width, window, cx);
        div()
            .flex()
            .flex_col()
            .child(header)
            .child(self.tracks(detail, width, cx))
            .into_any_element()
    }

    fn header(
        &self,
        detail: &Arc<PlaylistDetail>,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PageHeader {
        let playlist = &detail.playlist;
        let editable = !playlist.read_only;
        let context = PlayContext::new(ContextKind::Playlist, Some(&playlist.id), &playlist.name);
        let playing = cx
            .player()
            .is_context_playing(ContextKind::Playlist, Some(&playlist.id));
        let (id, name) = (playlist.id.clone(), playlist.name.clone());
        let kind = t(if playlist.public {
            "playlist.kindPublic"
        } else {
            "playlist.kindPrivate"
        });

        let mut header = PageHeader::new(
            &self.scroll,
            width,
            kind,
            playlist.name.clone(),
            playing,
            move |_, cx| play_playlist(&id, &name, cx),
        )
        .cover(playlist.cover.as_deref())
        .fallback(Fallback::Playlist);

        if editable {
            let (edited, pictured) = (playlist.clone(), playlist.clone());
            header = header
                .title_action(
                    IconButton::new("edit-details", Icon::Pencil, t("playlist.editDetails"))
                        .size(36.)
                        .icon_size(20.)
                        .on_click(move |_, window, cx| edit::open_edit(&edited, window, cx)),
                )
                .cover_action(t("playlist.changeImage"), Icon::ImagePlus, move |_, cx| {
                    choose_image(&pictured, cx)
                });
        }
        if let Some(comment) = playlist.comment.clone().filter(|text| !text.is_empty()) {
            header = header.description(comment);
        }

        // Owner, number of tracks and duration, with bullets between them.
        let owner = playlist.owner.clone().filter(|owner| !owner.is_empty());
        let count = match playlist.track_count {
            0 => detail.tracks.len(),
            count => count as usize,
        };
        let numbers = [
            t_with("playlist.trackCount", &[("count", count.into())]),
            format_long_duration(playlist.duration_ms),
        ];
        let mut first = owner.is_none();
        if let Some(owner) = owner {
            header = header.meta(div().bold().child(owner));
        }
        for part in numbers.into_iter().filter(|part| !part.is_empty()) {
            let bullet = (!first).then(|| div().mx(u(4.)).child("•"));
            first = false;
            header = header.meta(div().flex().children(bullet).child(part));
        }

        // One element for the whole row, as wide as the row, so that the filter can sit at the
        // right end.
        let shuffled = detail.clone();
        let spec = detail.clone();
        let place = Probe::new("more", window, cx);
        let (below, shown) = (place.clone(), detail.clone());
        let more = div().relative().child(place.element()).child(
            IconButton::new("more", Icon::Ellipsis, t("playlist.actions"))
                .size(40.)
                .icon_size(28.)
                .on_click(move |_, window, cx| {
                    let menu = more_menu(&shown, cx);
                    open_menu(menu, Anchor::below(below.bounds()).touching(), window, cx);
                }),
        );
        let row = div()
            .flex()
            .items_center()
            .gap(u(16.))
            .w(u((width - ROW_TAKEN).max(0.)))
            .child(shuffle_toggle(
                "shuffle",
                context,
                move || shuffled.tracks.clone(),
                t("playlist.shuffle"),
                cx,
            ))
            .child(download_button(
                CollectionKind::Playlist,
                &playlist.id,
                move || playlist_spec((*spec).clone()),
                cx,
            ))
            .child(more)
            .child(self.filter_box(window, cx));
        header.action(row)
    }

    fn filter_box(&self, window: &mut Window, cx: &App) -> Stateful<Div> {
        let focused = self
            .filter
            .read(cx)
            .presentation()
            .focus_handle()
            .is_focused(window);
        let filter = self.filter.clone();
        div()
            .id("filter")
            .aria_label(t("playlist.filterLabel"))
            .ml_auto()
            .flex()
            .items_center()
            .gap(u(8.))
            .h(u(32.))
            .min_w_0()
            .px(u(10.))
            .rounded(u(6.))
            .bg(theme::white(0.1))
            .text_color(if focused {
                theme::text()
            } else {
                theme::subdued()
            })
            .cursor_text()
            .on_click(move |_, window, cx| {
                filter.update(cx, |filter, cx| filter.focus(window, cx));
            })
            .child(icon(Icon::Search).size(16.))
            .child(
                div()
                    .w(u(160.))
                    .min_w_0()
                    .type_sm()
                    .text_color(theme::text())
                    .child(TextInput::new(&self.filter)),
            )
    }

    fn tracks(&self, detail: &Arc<PlaylistDetail>, width: f32, cx: &App) -> Div {
        let content = if detail.tracks.is_empty() {
            empty()
        } else if self
            .filtered
            .as_ref()
            .is_some_and(|filtered| filtered.tracks.is_empty())
        {
            let typed = self.filter.read(cx).value().trim().to_owned();
            div()
                .py(u(48.))
                .text_center()
                .text_color(theme::subdued())
                .child(t_with("playlist.noMatches", &[("query", typed.into())]))
                .into_any_element()
        } else {
            self.list(detail, width)
        };
        div().px(u(24.)).pb(u(32.)).child(content)
    }

    fn list(&self, detail: &Arc<PlaylistDetail>, width: f32) -> AnyElement {
        let playlist = &detail.playlist;
        let context = PlayContext::new(ContextKind::Playlist, Some(&playlist.id), &playlist.name);
        let positions = self
            .filtered
            .as_ref()
            .map(|filtered| filtered.positions.clone());
        let mut list = match &self.filtered {
            // With a filter, what is shown is what plays.
            Some(filtered) => {
                let shown = filtered.tracks.clone();
                let played = shown.clone();
                TrackList::new(
                    "tracks",
                    shown,
                    &self.scroll,
                    width - 48.,
                    move |index, _, cx| {
                        let tracks = (*played).clone();
                        cx.update_player(|player| {
                            player.play_tracks(tracks, index, context.clone())
                        });
                    },
                )
            }
            None => {
                let played = detail.clone();
                TrackList::new(
                    "tracks",
                    detail.clone(),
                    &self.scroll,
                    width - 48.,
                    move |index, _, cx| {
                        let tracks = played.tracks.clone();
                        cx.update_player(|player| {
                            player.play_tracks(tracks, index, context.clone())
                        });
                    },
                )
            }
        }
        .origin(format!("playlist:{}", playlist.id));

        if !playlist.read_only {
            // Moving rows only makes sense in the whole list.
            if positions.is_none() {
                let moved = detail.clone();
                list = list.on_reorder(move |from, to, _, cx| {
                    reorder_playlist(&moved, from, to, cx);
                });
            }
            let edited = detail.clone();
            list = list.menu_extra(move |menu, rows| {
                let picked = whole_positions(positions.as_deref(), rows);
                let edited = edited.clone();
                menu.separator().item(
                    MenuItem::new(t("playlist.removeFromPlaylist"))
                        .icon(icon(Icon::ListX))
                        .on_select(move |_, cx| {
                            remove_from_playlist(&edited, picked.clone(), cx);
                        }),
                )
            });
        }
        list.into_any_element()
    }
}

/// A playlist without tracks.
fn empty() -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(12.))
        .py(u(64.))
        .text_center()
        .child(
            icon(Icon::ListMusic)
                .size(48.)
                .stroke(1.5)
                .color(theme::subdued()),
        )
        .child(
            div()
                .type_2xl()
                .bold()
                .tight()
                .child(t("playlist.emptyTitle")),
        )
        .child(
            div()
                .max_w(u(384.))
                .text_color(theme::subdued())
                .child(t("playlist.emptyHint")),
        )
        .into_any_element()
}

impl Render for PlaylistPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = data::playlist(&self.id, cx);
        let content = match (&query.data, query.failed()) {
            (Some(detail), _) => self.playlist(detail, window, cx),
            (None, Some(error)) => div()
                .p(u(24.))
                .text_color(theme::subdued())
                .child(error_text(error))
                .into_any_element(),
            (None, None) => div()
                .h(u(256.))
                .center()
                .text_color(theme::subdued())
                .child(Spinner::new(24.))
                .into_any_element(),
        };
        scroll_area("playlist", &self.scroll).child(content)
    }
}

#[cfg(test)]
mod tests {
    use musify_core::model::AlbumRef;

    use super::*;

    #[test]
    fn the_filter_looks_at_title_artists_and_album() {
        let track = |title: &str, artists: &str, album: Option<&str>| {
            Arc::new(Track {
                title: title.into(),
                artist_line: artists.into(),
                album: album.map(|name| AlbumRef {
                    id: "a".into(),
                    name: name.into(),
                }),
                ..Track::default()
            })
        };
        let tracks = [
            track("Midnight Run", "Artist C", None),
            track("Outro", "Über uns", Some("Concrete Poetry")),
            track("Intro", "Artist D", Some("Blue Corners")),
        ];
        assert_eq!(matching(&tracks, "mid"), [0]);
        assert_eq!(matching(&tracks, "über"), [1]);
        assert_eq!(matching(&tracks, "corner"), [2]);
        assert_eq!(matching(&tracks, "tro"), [1, 2]);
        assert!(matching(&tracks, "nothing").is_empty());
    }

    #[test]
    fn rows_of_a_filtered_list_keep_their_places() {
        assert_eq!(whole_positions(Some(&[2, 5, 9]), &[0, 2]), [2, 9]);
        assert_eq!(whole_positions(Some(&[2]), &[4]), Vec::<usize>::new());
        assert_eq!(whole_positions(None, &[1, 3]), [1, 3]);
    }

    #[test]
    fn only_picture_files_are_taken() {
        assert!(is_image(Path::new("C:/a/cover.JPG")));
        assert!(is_image(Path::new("cover.webp")));
        assert!(!is_image(Path::new("song.flac")));
        assert!(!is_image(Path::new("cover")));
    }
}
