//! The buttons of the closing slide: save the year as a picture, play its top songs, keep them as
//! a playlist, start over.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{AnyElement, App, ClickEvent, Context, Role, SharedString, Window, div};
use musify_core::auto_playlists::{
    AutoRef, auto_context_id, load_auto_playlist, save_auto_playlist,
};
use musify_core::history::History;
use musify_core::i18n::{t, t_with};
use musify_core::model::Tracks;
use musify_core::player::{ContextKind, PlayContext};
use musify_core::provider::{self, ErrorKind, MusicProvider, ProviderError};
use musify_core::recap::palette::RecapPalette;
use musify_core::recap::{RecapData, save_png};
use musify_ui::button::scaled_layer;
use musify_ui::*;

use super::RecapPage;
use super::share::{self, Format};
use super::slides::Colors;
use crate::state::actions::play_or_toggle;
use crate::state::data::error_text;
use crate::state::{self, AppState as _, picture_source};

/// Edge length the cover of the share picture is loaded with.
const COVER_PX: u32 = 320;
/// How long the picture waits for its cover (in steps of [`COVER_STEP`]).
const COVER_STEPS: u32 = 150;
const COVER_STEP: Duration = Duration::from_millis(100);

/// What is being made at the moment.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Busy {
    Picture(Format),
    Playlist,
}

/// A button on the year's colors.
pub(super) struct Pill {
    pub id: &'static str,
    pub label: String,
    pub icon: Option<IconElement>,
    /// Filled with the text color; else on the panel color.
    pub primary: bool,
    pub busy: bool,
    pub disabled: bool,
}

pub(super) fn pill(
    pill: Pill,
    c: Colors,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = Interaction::new(pill.id, window, cx);
    let off = pill.disabled;
    let layer = scaled_layer(state.scale(1.03, 0.95)).rounded_full();
    let (layer, color) = match pill.primary {
        true => (layer.bg(c.ink), c.bg),
        false => (
            layer
                .bg(c.panel)
                .border_1()
                .border_color(c.soft.opacity(0.5)),
            c.ink,
        ),
    };
    let base = div().id(pill.id);
    let base = if off { base } else { state.track(base) };
    let label: SharedString = pill.label.into();
    let sign = match pill.busy {
        true => Some(controls::Spinner::new(16.).into_any_element()),
        false => pill.icon.map(|icon| icon.size(16.).into_any_element()),
    };
    base.role(Role::Button)
        .aria_label(label.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(8.))
        .h(u(40.))
        .px(u(16.))
        .rounded_full()
        .type_sm()
        .bold()
        .whitespace_nowrap()
        .text_color(color)
        .when(off, |this| this.opacity(0.5))
        .when(!off, |this| this.cursor_pointer().on_click(on_click))
        .child(layer)
        .children(state.ring(999., cx))
        .children(sign.map(|sign| div().relative().child(sign)))
        .child(div().relative().child(label))
        .into_any_element()
}

/// The top songs of the year, from the history and the server. Blocks.
fn top_songs(server: &dyn MusicProvider, history: &History, year: i32) -> provider::Result<Tracks> {
    let now = chrono::Local::now().timestamp_millis();
    load_auto_playlist(server, history, AutoRef::TopYear(year), now)
        .map(|playlist| playlist.tracks)
        .map_err(|error| ProviderError::new(ErrorKind::InvalidResponse, error.to_string()))
}

fn playlist_title(year: i32) -> String {
    t_with(
        "autoPlaylists.title.topYear",
        &[("year", year.to_string().into())],
    )
}

fn play(year: i32, cx: &mut App) {
    let id = auto_context_id(AutoRef::TopYear(year));
    let context = PlayContext::new(ContextKind::Mix, Some(&id), &playlist_title(year));
    let history = cx.services().history.clone();
    play_or_toggle(context, move |server| top_songs(server, &history, year), cx);
}

/// Where the save dialog starts.
fn pictures_folder() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|home| PathBuf::from(home).join("Pictures"))
        .unwrap_or_default()
}

/// The path with ".png", which the writer insists on.
fn with_png(path: PathBuf) -> PathBuf {
    let png = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if png {
        return path;
    }
    let mut name = path.into_os_string();
    name.push(".png");
    name.into()
}

impl RecapPage {
    fn save_playlist(&mut self, year: i32, cx: &mut Context<Self>) {
        let Some(server) = cx.provider() else {
            return;
        };
        let history = cx.services().history.clone();
        let title = playlist_title(year);
        let name = title.clone();
        let page = cx.weak_entity();
        self.busy = Some(Busy::Playlist);
        cx.notify();
        state::background(
            cx,
            move || {
                let tracks = top_songs(&*server, &history, year)?;
                if tracks.is_empty() {
                    return Ok(false);
                }
                save_auto_playlist(&*server, &title, &tracks)?;
                Ok::<bool, ProviderError>(true)
            },
            move |result, cx| {
                match result {
                    Ok(true) => {
                        cx.invalidate("playlists");
                        let message = t_with("autoPlaylists.saved", &[("name", name.into())]);
                        toast(message, cx);
                    }
                    Ok(false) => toast_error(t("recap.playlist.empty"), cx),
                    Err(error) => toast_error(error_text(&error), cx),
                }
                let _ = page.update(cx, |page, cx| {
                    page.busy = None;
                    cx.notify();
                });
            },
        );
    }

    /// Draws the picture, asks where to put it and writes it there.
    fn share(
        &mut self,
        format: Format,
        data: Arc<RecapData>,
        palette: RecapPalette,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(Busy::Picture(format));
        cx.notify();
        let content = share::content(&data);
        let name = share::file_name(data.year, format);
        let cover = data
            .top_songs
            .first()
            .and_then(|song| song.cover.as_deref())
            .map(|cover| ImageKey {
                source: picture_source(cover, cx),
                px: COVER_PX,
            });
        cx.spawn(async move |page, cx| {
            // Asking again and again keeps the request alive; without a cover the box stays.
            let mut picture = None;
            if let Some(key) = cover {
                for _ in 0..COVER_STEPS {
                    match cx.update(|cx| Images::get(&key, cx)) {
                        ImageState::Ready(image) => picture = Some(image),
                        ImageState::Loading => {
                            cx.background_executor().timer(COVER_STEP).await;
                            continue;
                        }
                        ImageState::Missing => {}
                    }
                    break;
                }
            }
            let png = cx
                .background_executor()
                .spawn(async move { share::render(format, &palette, &content, picture) })
                .await;
            let saved = match png {
                None => Err(()),
                Some(png) => {
                    let asked =
                        cx.update(|cx| cx.prompt_for_new_path(&pictures_folder(), Some(&name)));
                    match asked.await {
                        Ok(Ok(Some(path))) => cx
                            .background_executor()
                            .spawn(async move { save_png(&with_png(path), &png) })
                            .await
                            .map(|()| true)
                            .map_err(|error| log::warn!("cannot save the recap: {error}")),
                        // Cancelled: nothing to say.
                        Ok(Ok(None)) => Ok(false),
                        _ => Err(()),
                    }
                }
            };
            cx.update(|cx| match saved {
                Ok(true) => toast(t("recap.share.saved"), cx),
                Ok(false) => {}
                Err(()) => toast_error(t("recap.share.failed"), cx),
            });
            let _ = page.update(cx, |page, cx| {
                page.busy = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// The row of buttons of the closing slide.
    pub(super) fn buttons(
        &self,
        data: &Arc<RecapData>,
        palette: &RecapPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colors::of(palette);
        let year = data.year;
        let busy = self.busy;
        let mut row = div().flex().flex_wrap().gap(u(8.));
        for (format, id, key, sign) in [
            (
                Format::Story,
                "recap-story",
                "recap.share.story",
                Icon::ImageDown,
            ),
            (
                Format::Square,
                "recap-square",
                "recap.share.square",
                Icon::Square,
            ),
        ] {
            let (data, palette) = (data.clone(), palette.clone());
            let button = Pill {
                id,
                label: t(key),
                icon: Some(icon(sign)),
                primary: true,
                busy: busy == Some(Busy::Picture(format)),
                disabled: busy.is_some(),
            };
            let click = cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.share(format, data.clone(), palette.clone(), cx);
            });
            row = row.child(pill(button, c, click, window, cx));
        }
        let year_arg = |key: &str| t_with(key, &[("year", year.to_string().into())]);
        let button = Pill {
            id: "recap-play",
            label: year_arg("recap.playlist.play"),
            icon: Some(icon(Icon::Play).filled(true)),
            primary: false,
            busy: false,
            disabled: false,
        };
        row = row.child(pill(button, c, move |_, _, cx| play(year, cx), window, cx));
        let button = Pill {
            id: "recap-keep",
            label: year_arg("recap.playlist.save"),
            icon: Some(icon(Icon::ListPlus)),
            primary: false,
            busy: busy == Some(Busy::Playlist),
            disabled: busy.is_some() || cx.is_offline(),
        };
        let click = cx.listener(move |this, _: &ClickEvent, _, cx| this.save_playlist(year, cx));
        row = row.child(pill(button, c, click, window, cx));
        let button = Pill {
            id: "recap-restart",
            label: t("recap.restart"),
            icon: Some(icon(Icon::RotateCcw)),
            primary: false,
            busy: false,
            disabled: false,
        };
        let click = cx.listener(|this, _: &ClickEvent, _, cx| this.go_to(0, cx));
        row.child(pill(button, c, click, window, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_pictures_end_in_png() {
        assert_eq!(with_png("a/recap".into()), PathBuf::from("a/recap.png"));
        assert_eq!(with_png("a/recap.PNG".into()), PathBuf::from("a/recap.PNG"));
        assert_eq!(with_png("a/r.2026".into()), PathBuf::from("a/r.2026.png"));
    }
}
