//! Which public cover looks most like the user's own: every image is shrunk to 16 × 16 pixels and
//! compared pixel by pixel. Enough to tell editions, remasters and deluxe covers apart.

use std::time::Duration;

use image::DynamicImage;

use crate::http;
use crate::provider::Result;

/// 16 × 16 RGB values (0 … 1), row by row.
pub type Signature = Vec<f32>;

const SIZE: u32 = 16;
const IMAGE_TIMEOUT: Duration = Duration::from_millis(8_000);

/// The body at a public address. Never for the music server's addresses: errors name them.
pub(crate) fn fetch(url: &str, timeout: Duration) -> Result<Vec<u8>> {
    let request = http::Request {
        timeout: Some(timeout),
        ..Default::default()
    };
    http::bytes(http::send_ok(url, request)?, url)
}

/// The signature of a decoded image.
pub fn signature_of(image: &DynamicImage) -> Signature {
    let small = image.thumbnail_exact(SIZE, SIZE).to_rgba8();
    small
        .pixels()
        .flat_map(|pixel| {
            let [r, g, b, alpha] = pixel.0;
            // A fully transparent pixel has no color of its own.
            [r, g, b].map(|v| {
                if alpha == 0 {
                    0.0
                } else {
                    f32::from(v) / 255.0
                }
            })
        })
        .collect()
}

/// The signature of an encoded image; `None` when it cannot be decoded.
pub fn signature_from_bytes(bytes: &[u8]) -> Option<Signature> {
    image::load_from_memory(bytes)
        .ok()
        .map(|image| signature_of(&image))
}

/// Downloads a public image and returns its signature (blocking).
pub fn image_signature(url: &str) -> Option<Signature> {
    signature_from_bytes(&fetch(url, IMAGE_TIMEOUT).ok()?)
}

/// Mean absolute difference (0 = identical, 1 = opposite).
pub fn signature_distance(a: &[f32], b: &[f32]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 1.0;
    }
    let sum: f64 = a.iter().zip(b).map(|(x, y)| f64::from((x - y).abs())).sum();
    sum / n as f64
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverCandidate {
    /// Small image for comparing.
    pub compare_url: String,
    /// Large image for showing.
    pub display_url: String,
}

/// The candidate closest to `own`. Without an own signature, or when no candidate image loads, the
/// first candidate (the search's best match) wins. `load` runs for all candidates at once.
pub fn pick_closest<'a>(
    own: Option<&[f32]>,
    candidates: &'a [CoverCandidate],
    load: impl Fn(&str) -> Option<Signature> + Sync,
) -> Option<&'a CoverCandidate> {
    let first = candidates.first()?;
    let Some(own) = own else {
        return Some(first);
    };
    if candidates.len() == 1 {
        return Some(first);
    }
    let load = &load;
    let distances: Vec<f64> = std::thread::scope(|scope| {
        let jobs: Vec<_> = candidates
            .iter()
            .map(|candidate| {
                scope.spawn(move || {
                    load(&candidate.compare_url)
                        .map_or(f64::INFINITY, |found| signature_distance(own, &found))
                })
            })
            .collect();
        jobs.into_iter()
            .map(|job| job.join().unwrap_or(f64::INFINITY))
            .collect()
    });
    let mut best = (first, f64::INFINITY);
    for (candidate, distance) in candidates.iter().zip(distances) {
        if distance < best.1 {
            best = (candidate, distance);
        }
    }
    Some(best.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(value: f32) -> Signature {
        vec![value; 768]
    }

    fn candidate(compare: &str, display: &str) -> CoverCandidate {
        CoverCandidate {
            compare_url: compare.into(),
            display_url: display.into(),
        }
    }

    #[test]
    fn measures_how_different_two_images_are() {
        assert_eq!(signature_distance(&solid(0.5), &solid(0.5)), 0.0);
        assert_eq!(signature_distance(&solid(0.0), &solid(1.0)), 1.0);
        assert!((signature_distance(&solid(0.2), &solid(0.4)) - 0.2).abs() < 1e-6);
        assert_eq!(signature_distance(&[], &solid(0.4)), 1.0);
    }

    #[test]
    fn a_signature_has_three_values_per_pixel() {
        let red = image::RgbImage::from_pixel(64, 40, image::Rgb([255, 0, 0]));
        let signature = signature_of(&DynamicImage::ImageRgb8(red));
        assert_eq!(signature.len(), 768);
        assert_eq!(signature[..6], [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(signature_from_bytes(b"no image"), None);
    }

    #[test]
    fn keeps_the_search_order_when_there_is_nothing_to_compare_or_nothing_loads() {
        let candidates = [candidate("a", "A"), candidate("b", "B")];
        let own = solid(0.5);
        assert_eq!(
            pick_closest(None, &candidates, |_| None),
            Some(&candidates[0])
        );
        assert_eq!(
            pick_closest(Some(&own), &candidates, |_| None),
            Some(&candidates[0])
        );
        assert_eq!(pick_closest(Some(&own), &[], |_| None), None);
    }

    #[test]
    fn picks_the_closest_image() {
        let candidates = [candidate("dark", "DARK"), candidate("light", "LIGHT")];
        let own = solid(0.75);
        let best = pick_closest(Some(&own), &candidates, |url| {
            Some(solid(if url == "dark" { 0.1 } else { 0.8 }))
        });
        assert_eq!(best.map(|c| c.display_url.as_str()), Some("LIGHT"));
    }
}
