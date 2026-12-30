//! Pictures in memory: loaded on background threads, kept up to a fixed size, least recently used
//! first out. The app says how a picture is loaded.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::prelude::*;
use gpui::{
    App, Context, Entity, Global, Img, ObjectFit, RenderImage, SharedString, Window, img, px,
};
use image::{Frame, RgbaImage, imageops};
use musify_core::io;

use crate::theme::upx;

/// Memory for pictures that are not visible at the moment.
const CAPACITY: usize = 64 << 20;
/// A request nobody has asked for again for this long has scrolled out of view.
const STALE_MS: u64 = 400;

/// Names a picture. `source` must not contain a login: use server id and cover id, never an address.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey {
    pub source: SharedString,
    /// Edge length it is drawn with, in screen pixels.
    pub px: u32,
}

/// Loads the picture on a background thread; `None` if there is none.
pub type LoadImage = Arc<dyn Fn(&ImageKey) -> Option<RgbaImage> + Send + Sync>;

pub enum ImageState {
    Ready(Arc<RenderImage>),
    Loading,
    /// There is no such picture, or it could not be loaded.
    Missing,
}

enum Slot {
    Ready {
        image: Arc<RenderImage>,
        bytes: usize,
        used: u64,
    },
    Loading(Arc<AtomicU64>),
    Missing(Instant),
}

enum Loaded {
    Image(Arc<RenderImage>, usize),
    Missing,
    /// Scrolled out of view before its turn.
    Skipped,
}

pub struct Images {
    slots: HashMap<ImageKey, Slot>,
    bytes: usize,
    tick: u64,
    load: LoadImage,
    done: UnboundedSender<(ImageKey, Loaded)>,
}

struct Current(Entity<Images>);

impl Global for Current {}

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Turns a picture into what the renderer draws, scaled down to at most `side` pixels.
fn prepare(image: RgbaImage, side: u32) -> (Arc<RenderImage>, usize) {
    let short = image.width().min(image.height());
    let mut image = if side > 0 && short > side {
        let scale =
            |edge: u32| ((u64::from(edge) * u64::from(side) / u64::from(short)) as u32).max(1);
        let (width, height) = (scale(image.width()), scale(image.height()));
        imageops::resize(&image, width, height, imageops::FilterType::CatmullRom)
    } else {
        image
    };
    // The renderer expects BGRA.
    for pixel in image.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let bytes = image.len();
    (Arc::new(RenderImage::new(vec![Frame::new(image)])), bytes)
}

impl Images {
    /// Sets how pictures are loaded. Once, at the start.
    pub fn init(load: LoadImage, cx: &mut App) {
        let (done, mut results) = unbounded();
        let entity = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async move |this, cx| {
                while let Some(first) = results.next().await {
                    // Everything that has arrived meanwhile with one redraw.
                    let mut batch = vec![first];
                    while let Ok(next) = results.try_recv() {
                        batch.push(next);
                    }
                    let alive = this.update(cx, |this: &mut Self, cx| {
                        for (key, loaded) in batch {
                            this.insert(key, loaded);
                        }
                        this.trim(cx);
                        cx.notify();
                    });
                    if alive.is_err() {
                        break;
                    }
                }
            })
            .detach();
            Self {
                slots: HashMap::new(),
                bytes: 0,
                tick: 0,
                load,
                done,
            }
        });
        cx.set_global(Current(entity));
    }

    /// For cached views: they are only drawn again if they observe it.
    pub fn entity(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Current>().map(|current| current.0.clone())
    }

    /// The picture, or what is known about it; starts loading it if necessary. The view that asks is
    /// drawn again when it has arrived.
    pub fn get(key: &ImageKey, cx: &mut App) -> ImageState {
        let Some(entity) = cx.try_global::<Current>().map(|current| current.0.clone()) else {
            return ImageState::Missing;
        };
        // Reading it is what makes the current view follow its changes.
        let _ = entity.read(cx).bytes;
        entity.update(cx, |this, _| this.request(key))
    }

    /// Forgets the pictures of a source, for example after a cover has been replaced.
    pub fn forget(source: &str, cx: &mut App) {
        let Some(entity) = cx.try_global::<Current>().map(|current| current.0.clone()) else {
            return;
        };
        entity.update(cx, |this, cx| {
            let keys: Vec<_> = this
                .slots
                .keys()
                .filter(|key| key.source == source)
                .cloned()
                .collect();
            for key in keys {
                this.remove(&key, cx);
            }
            cx.notify();
        });
    }

    fn request(&mut self, key: &ImageKey) -> ImageState {
        self.tick += 1;
        let tick = self.tick;
        match self.slots.get_mut(key) {
            Some(Slot::Ready { image, used, .. }) => {
                *used = tick;
                return ImageState::Ready(image.clone());
            }
            Some(Slot::Loading(asked)) => {
                asked.store(now_ms(), Ordering::Relaxed);
                return ImageState::Loading;
            }
            // Tried again after a while, in case the server was away.
            Some(Slot::Missing(since)) if since.elapsed().as_secs() < 30 => {
                return ImageState::Missing;
            }
            _ => {}
        }
        let asked = Arc::new(AtomicU64::new(now_ms()));
        self.slots.insert(key.clone(), Slot::Loading(asked.clone()));
        let (key, load, done) = (key.clone(), self.load.clone(), self.done.clone());
        io::run_cover(move || {
            let loaded = if now_ms().saturating_sub(asked.load(Ordering::Relaxed)) > STALE_MS {
                Loaded::Skipped
            } else {
                match load(&key) {
                    Some(image) => {
                        let (image, bytes) = prepare(image, key.px);
                        Loaded::Image(image, bytes)
                    }
                    None => Loaded::Missing,
                }
            };
            let _ = done.unbounded_send((key, loaded));
        });
        ImageState::Loading
    }

    fn insert(&mut self, key: ImageKey, loaded: Loaded) {
        match loaded {
            Loaded::Image(image, bytes) => {
                self.bytes += bytes;
                let used = self.tick;
                self.slots.insert(key, Slot::Ready { image, bytes, used });
            }
            Loaded::Missing => {
                self.slots.insert(key, Slot::Missing(Instant::now()));
            }
            // Asked for again if it is still visible.
            Loaded::Skipped => {
                self.slots.remove(&key);
            }
        }
    }

    fn remove(&mut self, key: &ImageKey, cx: &mut Context<Self>) {
        if let Some(Slot::Ready { image, bytes, .. }) = self.slots.remove(key) {
            self.bytes -= bytes;
            // Frees its place in the graphics memory too.
            cx.drop_image(image, None);
        }
    }

    fn trim(&mut self, cx: &mut Context<Self>) {
        if self.bytes <= CAPACITY {
            return;
        }
        let mut ready: Vec<(u64, ImageKey)> = self
            .slots
            .iter()
            .filter_map(|(key, slot)| match slot {
                Slot::Ready { used, .. } => Some((*used, key.clone())),
                _ => None,
            })
            .collect();
        ready.sort_unstable_by_key(|(used, _)| *used);
        // Some room at once, so that not every new picture starts this again.
        for (_, key) in ready {
            if self.bytes <= CAPACITY / 4 * 3 {
                break;
            }
            self.remove(&key, cx);
        }
    }
}

/// Edge length to load a picture with that is drawn `size` design pixels wide. In steps, so that
/// resizing the window does not load everything again.
pub fn picture_px(size: f32, window: &Window) -> u32 {
    let pixels = upx(size, window) / px(1.) * window.scale_factor();
    (pixels.ceil() as u32).div_ceil(32) * 32
}

/// The picture filling its box, cut off where the shape differs.
pub fn picture(image: Arc<RenderImage>) -> Img {
    img(image).object_fit(ObjectFit::Cover)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_scaled_down_only() {
        let (image, bytes) = prepare(
            RgbaImage::from_pixel(600, 300, image::Rgba([1, 2, 3, 255])),
            100,
        );
        assert_eq!(bytes, 200 * 100 * 4);
        assert_eq!(&image.as_bytes(0).unwrap()[..4], [3, 2, 1, 255]);
        let (_, bytes) = prepare(RgbaImage::new(50, 50), 100);
        assert_eq!(bytes, 50 * 50 * 4);
    }
}
