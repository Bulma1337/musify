//! Covers and artist pictures: where they come from, and the colors taken from them.
//!
//! Pictures are named by server and cover id. The addresses they are loaded from can carry the login,
//! so those stay inside this module, on the loading threads.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use gpui::{App, Context, SharedString, Window};
use image::RgbaImage;
use musify_core::color::{AlbumCoverLookup, cover_request_size, dominant_color, track_color_cover};
use musify_core::http;
use musify_core::io;
use musify_core::model::Track;
use musify_core::paths::from_file_url;
use musify_core::provider::MusicProvider;
use musify_ui::{ImageKey, Images, picture_px};
use parking_lot::RwLock;

use super::{AppState as _, Models, Services, data};

/// Edge length covers are loaded with for taking their color, in pixels of the design.
const COLOR_SIZE: f64 = 64.;
/// A failed color is tried again this many times, with this pause.
const COLOR_RETRIES: u32 = 2;
const COLOR_RETRY: Duration = Duration::from_secs(3);

/// Artist pictures from outside the server's cover art: name → address.
static OUTSIDE: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(RwLock::default);

/// A color as `0xRRGGBB`.
pub type CoverColor = u32;

pub(super) fn start(services: &Services, cx: &mut App) {
    let services = services.clone();
    let load = move |key: &ImageKey| load(&key.source, key.px, &services);
    Images::init(Arc::new(load), cx);
}

/// The name of a cover, for `musify_ui::Images`.
pub fn picture_source(cover: &str, cx: &App) -> SharedString {
    format!("cover/{}/{cover}", cx.server_id()).into()
}

/// The picture of a cover drawn `size` design pixels wide.
pub fn cover_key(cover: &str, size: f32, window: &Window, cx: &App) -> ImageKey {
    ImageKey {
        source: picture_source(cover, cx),
        px: picture_px(size, window),
    }
}

/// The name of an artist picture the server gave an address for (`ArtistInfo::image_url`).
pub fn artist_image(artist_id: &str, url: &str, cx: &App) -> SharedString {
    let name = format!("outside/{}/{artist_id}", cx.server_id());
    if OUTSIDE.read().get(&name).is_none_or(|known| known != url) {
        OUTSIDE.write().insert(name.clone(), url.to_owned());
    }
    name.into()
}

/// Loads a cover again (the user chose another image for a playlist).
pub fn forget_cover(cover: &str, cx: &mut App) {
    let source = picture_source(cover, cx);
    Images::forget(&source, cx);
    let colors = cx.global::<Models>().colors.clone();
    colors.update(cx, |colors, cx| {
        colors.0.remove(source.as_ref());
        cx.notify();
    });
}

fn load(source: &str, px: u32, services: &Services) -> Option<RgbaImage> {
    let size = cover_request_size(f64::from(px), 1.);
    let bytes = if source.starts_with("outside/") {
        let url = OUTSIDE.read().get(source).cloned()?;
        services.covers.load(source, || fetch(&url))?
    } else {
        let (server, cover) = source.strip_prefix("cover/")?.split_once('/')?;
        let provider = services.session.state().provider.clone()?;
        if provider.server().id != server {
            return None;
        }
        cover_bytes(&*provider, cover, size, services)?
    };
    image::load_from_memory(&bytes)
        .map_err(|e| log::info!("a picture can't be read: {e}"))
        .ok()
        .map(|image| image.to_rgba8())
}

/// A cover as the server sends it, or the image the user chose. Blocks.
pub(super) fn cover_bytes(
    provider: &dyn MusicProvider,
    cover: &str,
    size: u32,
    services: &Services,
) -> Option<Vec<u8>> {
    let address = services
        .custom_covers
        .cover_source(provider, &cover.to_owned(), size)?;
    if let Some(data) = address.strip_prefix("data:") {
        return STANDARD.decode(data.split_once("base64,")?.1).ok();
    }
    if address.starts_with("file:") {
        return std::fs::read(from_file_url(&address)?).ok();
    }
    let key = format!("{}/{cover}/{size}", provider.server().id);
    // Offline and not saved with a download: maybe it was shown before.
    let ask = !address.is_empty();
    services
        .covers
        .load(&key, || ask.then(|| fetch(&address)).flatten())
}

fn fetch(url: &str) -> Option<Vec<u8>> {
    let response = http::send_ok(url, http::Request::default()).and_then(|r| http::bytes(r, url));
    response
        .map_err(|e| log::info!("a picture could not be loaded: {}", e.message))
        .ok()
}

enum Slot {
    Loading,
    Ready(CoverColor),
    Failed,
}

/// Colors taken from covers.
#[derive(Default)]
pub struct Colors(HashMap<SharedString, Slot>);

impl Colors {
    fn start(&mut self, source: SharedString, services: Services, cx: &mut Context<Self>) {
        self.0.insert(source.clone(), Slot::Loading);
        cx.spawn(async move |this, cx| {
            let mut color = None;
            for attempt in 0..=COLOR_RETRIES {
                if attempt > 0 {
                    cx.background_executor().timer(COLOR_RETRY).await;
                }
                let (sender, result) = futures::channel::oneshot::channel();
                let (source, services) = (source.clone(), services.clone());
                io::run_cover(move || {
                    let px = cover_request_size(COLOR_SIZE, 1.);
                    let color = load(&source, px, &services).and_then(|i| dominant_color(&i));
                    let _ = sender.send(color);
                });
                color = result.await.ok().flatten();
                if color.is_some() {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                let slot = color.map_or(Slot::Failed, Slot::Ready);
                this.0.insert(source, slot);
                cx.notify();
            });
        })
        .detach();
    }
}

/// The header color of a cover; `None` while it is not known, or if there is none.
pub fn cover_color(cover: Option<&str>, cx: &mut App) -> Option<CoverColor> {
    let source = picture_source(cover?, cx);
    let models = cx.global::<Models>().clone();
    let known = match models.colors.read(cx).0.get(&source) {
        Some(Slot::Ready(color)) => Some(*color),
        Some(Slot::Loading | Slot::Failed) => return None,
        None => None,
    };
    if known.is_none() {
        models
            .colors
            .update(cx, |colors, cx| colors.start(source, models.services, cx));
    }
    known
}

/// Color of the playing track for the player views (side panel, lyrics, full screen, miniplayer):
/// that of its album's cover, the same image the album page uses, so both show the same color.
pub fn track_color(track: &Track, cx: &mut App) -> Option<CoverColor> {
    let album = match &track.album {
        Some(album) if track.server_id == cx.server_id() => Some(data::album(&album.id, cx)),
        _ => None,
    };
    let lookup = match &album {
        None => AlbumCoverLookup::NoAlbum,
        Some(query) => match (&query.data, &query.error) {
            (Some(detail), _) => AlbumCoverLookup::Loaded(detail.album.cover.as_deref()),
            (None, Some(_)) => AlbumCoverLookup::Failed,
            (None, None) => AlbumCoverLookup::Loading,
        },
    };
    cover_color(track_color_cover(track.cover.as_deref(), lookup), cx)
}
