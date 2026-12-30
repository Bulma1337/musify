//! Playlist images chosen in Musify.
//!
//! Subsonic servers cannot store playlist images, so they live on this computer (as small JPEG data
//! URLs in `covers.json`) and replace the server's cover everywhere in the app.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder as _, ImageReader, Rgb, RgbImage};
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};

use crate::model::{CoverRef, Playlist};
use crate::persist::Persist;
use crate::provider::MusicProvider;

const FILE: &str = "covers.json";
const KEY: &str = "musify.customCovers";
/// Cover refs with this prefix point to a custom image instead of the server's cover art.
const LOCAL_PREFIX: &str = "local:";
/// Edge length of stored images.
const IMAGE_SIZE: u32 = 600;
const JPEG_QUALITY: u8 = 88;

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    /// `serverId:playlistId` → data URL.
    #[serde(default)]
    images: BTreeMap<String, String>,
}

fn key_of(server_id: &str, playlist_id: &str) -> String {
    format!("{server_id}:{playlist_id}")
}

/// Shared by its clones.
#[derive(Clone)]
pub struct CustomCovers(Arc<Inner>);

struct Inner {
    persist: Persist,
    images: RwLock<BTreeMap<String, String>>,
    /// One save at a time, so that an older state never overwrites a newer one.
    saving: Mutex<()>,
}

impl CustomCovers {
    /// Reads the saved images (file access: not on the UI thread).
    pub fn load(persist: Persist) -> Self {
        let saved = persist
            .read_state(FILE, KEY)
            .and_then(|(state, _)| {
                serde_json::from_value::<Saved>(state)
                    .map_err(|e| log::warn!("unreadable {KEY} in {FILE}: {e}"))
                    .ok()
            })
            .unwrap_or_default();
        Self(Arc::new(Inner {
            persist,
            images: RwLock::new(saved.images),
            saving: Mutex::new(()),
        }))
    }

    /// Whether the playlist has an image of its own.
    pub fn has(&self, server_id: &str, playlist_id: &str) -> bool {
        self.0
            .images
            .read()
            .contains_key(&key_of(server_id, playlist_id))
    }

    /// Stores what `image_file_to_cover` made. Saves to disk: not on the UI thread.
    pub fn set(&self, server_id: &str, playlist_id: &str, data_url: String) {
        self.0
            .images
            .write()
            .insert(key_of(server_id, playlist_id), data_url);
        self.save();
    }

    pub fn remove(&self, server_id: &str, playlist_id: &str) {
        let removed = self
            .0
            .images
            .write()
            .remove(&key_of(server_id, playlist_id));
        if removed.is_some() {
            self.save();
        }
    }

    fn save(&self) {
        let _saving = self.0.saving.lock();
        let saved = Saved {
            images: self.0.images.read().clone(),
        };
        self.0.persist.write_state(FILE, KEY, &saved, 0);
    }

    /// The playlist with its custom image as cover, if one was chosen.
    pub fn with_custom_cover(&self, mut playlist: Playlist) -> Playlist {
        if self.has(&playlist.server_id, &playlist.id) {
            let key = key_of(&playlist.server_id, &playlist.id);
            playlist.cover = Some(format!("{LOCAL_PREFIX}{key}"));
        }
        playlist
    }

    /// Where the image of a cover ref comes from: the custom image (a data URL) for `local:` refs,
    /// else the server's cover art. The latter may carry credentials: never log it.
    pub fn cover_source(
        &self,
        provider: &dyn MusicProvider,
        cover: &CoverRef,
        size: u32,
    ) -> Option<String> {
        if let Some(key) = cover.strip_prefix(LOCAL_PREFIX) {
            return self.0.images.read().get(key).cloned();
        }
        if cover.starts_with("data:") {
            return Some(cover.clone());
        }
        Some(provider.cover_url(cover, Some(size)))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CoverError {
    #[error("cannot read the image file: {0}")]
    Io(#[from] std::io::Error),
    #[error("cannot convert the image: {0}")]
    Image(#[from] image::ImageError),
}

/// Square, centered crop of an image file as a JPEG data URL. Takes a moment for large photos.
pub fn image_file_to_cover(file: &[u8]) -> Result<String, CoverError> {
    let mut decoder = ImageReader::new(Cursor::new(file))
        .with_guessed_format()?
        .into_decoder()?;
    // Photos are often stored sideways, with a note on how to turn them.
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(orientation);

    let (width, height) = image::GenericImageView::dimensions(&picture);
    let side = width.min(height);
    let square = picture
        .crop_imm((width - side) / 2, (height - side) / 2, side, side)
        .to_rgba8();
    // JPEG has no transparency: see-through parts become black.
    let flat = RgbImage::from_fn(side, side, |x, y| {
        let [r, g, b, a] = square.get_pixel(x, y).0;
        let over_black = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        Rgb([over_black(r), over_black(g), over_black(b)])
    });
    let scaled = DynamicImage::ImageRgb8(flat)
        .resize_exact(IMAGE_SIZE, IMAGE_SIZE, FilterType::Lanczos3)
        .to_rgb8();

    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY).encode_image(&scaled)?;
    Ok(format!("data:image/jpeg;base64,{}", STANDARD.encode(&jpeg)))
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgba, RgbaImage};

    use super::*;
    use crate::session::fake::{FakeProvider, test_server};

    fn playlist(id: &str) -> Playlist {
        Playlist {
            id: id.into(),
            server_id: "srv1".into(),
            cover: Some("server-cover".into()),
            ..Playlist::default()
        }
    }

    #[test]
    fn a_chosen_image_replaces_the_cover_of_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let covers = CustomCovers::load(Persist::new(dir.path().into()));
        let provider = FakeProvider::new(test_server("srv1"));
        assert_eq!(
            covers.with_custom_cover(playlist("p1")).cover.as_deref(),
            Some("server-cover")
        );

        covers.set("srv1", "p1", "data:image/jpeg;base64,AA==".into());
        assert!(covers.has("srv1", "p1"));
        assert!(!covers.has("srv2", "p1"));
        let cover = covers.with_custom_cover(playlist("p1")).cover.unwrap();
        assert_eq!(cover, "local:srv1:p1");
        assert_eq!(
            covers
                .cover_source(provider.as_ref(), &cover, 64)
                .as_deref(),
            Some("data:image/jpeg;base64,AA==")
        );
        assert_eq!(
            covers
                .cover_source(provider.as_ref(), &"al1".to_owned(), 64)
                .as_deref(),
            Some("http://test.local/cover/al1?size=64")
        );

        covers.remove("srv1", "p1");
        assert!(!covers.has("srv1", "p1"));
        assert_eq!(covers.cover_source(provider.as_ref(), &cover, 64), None);
    }

    #[test]
    fn the_file_is_the_one_of_musify_1() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        let saved = r#"{"state":{"images":{"srv1:p1":"data:x"}},"version":0}"#;
        persist.write(FILE, KEY, &saved);
        let covers = CustomCovers::load(persist.clone());
        assert!(covers.has("srv1", "p1"));

        covers.set("srv1", "p2", "data:y".into());
        let (state, version) = persist.read_state(FILE, KEY).unwrap();
        assert_eq!(version, 0);
        assert_eq!(
            state,
            serde_json::json!({"images": {"srv1:p1": "data:x", "srv1:p2": "data:y"}})
        );
    }

    fn png(picture: DynamicImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn decode(data_url: &str) -> RgbImage {
        let encoded = data_url.strip_prefix("data:image/jpeg;base64,").unwrap();
        let jpeg = STANDARD.decode(encoded).unwrap();
        image::load_from_memory(&jpeg).unwrap().to_rgb8()
    }

    #[test]
    fn images_are_cropped_to_their_middle_square() {
        // Red at both sides, green in the middle square.
        let picture = RgbImage::from_fn(300, 200, |x, _| {
            if (50..250).contains(&x) {
                Rgb([0, 255, 0])
            } else {
                Rgb([255, 0, 0])
            }
        });
        let file = png(DynamicImage::ImageRgb8(picture));
        let cover = decode(&image_file_to_cover(&file).unwrap());
        assert_eq!(cover.dimensions(), (600, 600));
        for (x, y) in [(8, 8), (300, 300), (591, 591)] {
            let [r, g, b] = cover.get_pixel(x, y).0;
            assert!(r < 40 && g > 215 && b < 40, "{r} {g} {b} at {x},{y}");
        }
    }

    #[test]
    fn transparency_becomes_black_and_other_files_are_refused() {
        let picture = RgbaImage::from_pixel(20, 20, Rgba([255, 255, 255, 0]));
        let file = png(DynamicImage::ImageRgba8(picture));
        let cover = decode(&image_file_to_cover(&file).unwrap());
        assert!(cover.get_pixel(300, 300).0.iter().all(|&c| c < 8));
        assert!(image_file_to_cover(b"not an image").is_err());
    }
}
