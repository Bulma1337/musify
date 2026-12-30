//! Colors: the header color taken from a cover, WCAG contrast, and the small helpers around them.
//!
//! A color is `0xRRGGBB`; `[f64; 3]` holds channels of 0..255 where fractions matter.

use std::collections::HashMap;

use image::RgbaImage;
use image::imageops::{self, FilterType};
use parking_lot::Mutex;

use crate::settings::accents::accent_preset;

/// The neutral slate shown while a cover color loads, or without a cover.
pub const FALLBACK_HEADER_COLOR: u32 = 0x484a58;
/// Retries of a failed color extraction, and the pause before each.
pub const COLOR_RETRIES: u32 = 2;
pub const COLOR_RETRY_MS: u64 = 3000;

/// Covers are scaled to this edge length before their color is picked.
const SAMPLE_SIZE: u32 = 32;
/// Request sizes for covers, so that caches hit.
const COVER_SIZES: [u32; 5] = [64, 128, 300, 600, 1000];

pub fn hex_to_rgb(hex: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((hex >> shift) & 0xff))
}

/// Rounds and clamps each channel.
pub fn rgb_to_hex(rgb: [f64; 3]) -> u32 {
    rgb.into_iter().fold(0u32, |hex, c| {
        (hex << 8) | c.clamp(0.0, 255.0).round() as u32
    })
}

/// Parses "#rgb" / "#rrggbb" (the "#" is optional); `None` for anything else.
pub fn parse_hex(value: &str) -> Option<u32> {
    let value = value.trim();
    let hex = value.strip_prefix('#').unwrap_or(value);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => {
            let full: String = hex.chars().flat_map(|c| [c, c]).collect();
            u32::from_str_radix(&full, 16).ok()
        }
        6 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

/// `color` scaled towards black by `factor` (1 = unchanged).
pub fn darken(color: u32, factor: f64) -> u32 {
    rgb_to_hex(hex_to_rgb(color).map(|c| c * factor))
}

/// The header color of a page in the accent color (Favorites, the automatic playlists).
pub fn accent_header_color(accent_id: &str) -> u32 {
    accent_preset(accent_id).s500
}

/// Hue (0..1), saturation and lightness of channels of 0..255.
pub fn rgb_to_hsl([r, g, b]: [f64; 3]) -> (f64, f64, f64) {
    let (rn, gn, bn) = (r / 255.0, g / 255.0, b / 255.0);
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let l = (max + min) / 2.0;
    if max == min {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == rn {
        (gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }
    } else if max == gn {
        (bn - rn) / d + 2.0
    } else {
        (rn - gn) / d + 4.0
    };
    (h / 6.0, s, l)
}

/// `h`, `s` and `l` in 0..1.
pub fn hsl_to_rgb(h: f64, s: f64, l: f64) -> u32 {
    if s == 0.0 {
        return rgb_to_hex([l * 255.0; 3]);
    }
    let hue = |p: f64, q: f64, t: f64| {
        let mut t = t;
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    rgb_to_hex([
        hue(p, q, h + 1.0 / 3.0) * 255.0,
        hue(p, q, h) * 255.0,
        hue(p, q, h - 1.0 / 3.0) * 255.0,
    ])
}

/// `h` in degrees (any value), `s` and `l` in 0..1. Kept apart from `hsl_to_rgb`: the two round
/// differently in the last bit, and each has to give the colors it always gave.
pub fn hsl_to_hex(h: f64, s: f64, l: f64) -> u32 {
    let hue = (((h % 360.0) + 360.0) % 360.0) / 360.0;
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let channel = |t0: f64| {
        let t = (t0 + 1.0) % 1.0;
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 1.0 / 2.0 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    rgb_to_hex([
        channel(hue + 1.0 / 3.0) * 255.0,
        channel(hue) * 255.0,
        channel(hue - 1.0 / 3.0) * 255.0,
    ])
}

#[derive(Default)]
struct Bucket {
    count: u32,
    sum: [f64; 3],
    score: f64,
}

/// Picks a representative, reasonably saturated color from pixel data (RGBA), then tones it down to
/// a header-friendly lightness like the colored headers in streaming apps. `None` when every pixel
/// is (mostly) transparent.
pub fn pick_header_color(pixels: &[u8]) -> Option<u32> {
    // Buckets stay in the order they first appear: on equal scores the earlier one wins.
    let mut buckets: Vec<Bucket> = Vec::new();
    let mut index_of: HashMap<u16, usize> = HashMap::new();
    for &[r, g, b, a] in pixels.as_chunks::<4>().0 {
        if a < 128 {
            continue;
        }
        let key = (u16::from(r >> 4) << 8) | (u16::from(g >> 4) << 4) | u16::from(b >> 4);
        let rgb = [r, g, b].map(f64::from);
        let (_, s, l) = rgb_to_hsl(rgb);
        // Prefer colorful mid-tones over near-black/near-white pixels.
        let weight = 0.2 + s * (1.0 - (l - 0.5).abs() * 1.6);
        let index = *index_of.entry(key).or_insert_with(|| {
            buckets.push(Bucket::default());
            buckets.len() - 1
        });
        let bucket = &mut buckets[index];
        bucket.count += 1;
        for (sum, channel) in bucket.sum.iter_mut().zip(rgb) {
            *sum += channel;
        }
        bucket.score += weight.max(0.05);
    }
    let best = buckets
        .iter()
        .reduce(|best, b| if b.score > best.score { b } else { best })?;
    let average = best.sum.map(|sum| sum / f64::from(best.count));
    let (h, s, l) = rgb_to_hsl(average);
    Some(hsl_to_rgb(h, s.min(0.75), l.clamp(0.28, 0.42)))
}

/// The header color of a decoded cover of any size.
pub fn dominant_color(cover: &RgbaImage) -> Option<u32> {
    if cover.width() == 0 || cover.height() == 0 {
        return None;
    }
    if cover.dimensions() == (SAMPLE_SIZE, SAMPLE_SIZE) {
        return pick_header_color(cover.as_raw());
    }
    let small = imageops::resize(cover, SAMPLE_SIZE, SAMPLE_SIZE, FilterType::Triangle);
    pick_header_color(small.as_raw())
}

/// Header colors by cover. The key must not contain credentials (server id + cover id, never the
/// cover's URL).
#[derive(Default)]
pub struct ColorCache {
    colors: Mutex<HashMap<String, u32>>,
}

impl ColorCache {
    pub fn get(&self, key: &str) -> Option<u32> {
        self.colors.lock().get(key).copied()
    }

    /// The cached color, or what `extract` finds. A failure (slow server, network hiccup) is not
    /// remembered: the next call tries again. `extract` runs without the lock.
    pub fn get_or_extract(&self, key: &str, extract: impl FnOnce() -> Option<u32>) -> Option<u32> {
        if let Some(color) = self.get(key) {
            return Some(color);
        }
        let color = extract()?;
        self.colors.lock().insert(key.to_owned(), color);
        Some(color)
    }
}

/// What is known about the album of the playing track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlbumCoverLookup<'a> {
    /// The track has no album, or there is no server to ask.
    NoAlbum,
    Loading,
    Failed,
    /// The album's cover, if it has one.
    Loaded(Option<&'a str>),
}

/// The cover whose color the player views use for a track: the album's, the same image the album
/// page uses, so both show the same color. A server can store a separate picture per track, and even
/// an identical-looking one can tip the color choice elsewhere. Falls back to the track's cover.
pub fn track_color_cover<'a>(
    track_cover: Option<&'a str>,
    album: AlbumCoverLookup<'a>,
) -> Option<&'a str> {
    match album {
        AlbumCoverLookup::NoAlbum | AlbumCoverLookup::Failed => track_cover,
        AlbumCoverLookup::Loading => None,
        AlbumCoverLookup::Loaded(cover) => cover.or(track_cover),
    }
}

/// Requested pixel size for a displayed size (up to 2× for HiDPI, bucketed so caches hit).
pub fn cover_request_size(display_size: f64, scale_factor: f64) -> u32 {
    let scale = if scale_factor > 0.0 {
        scale_factor.min(2.0)
    } else {
        1.0
    };
    let wanted = display_size * scale;
    COVER_SIZES
        .into_iter()
        .find(|&size| f64::from(size) >= wanted)
        .unwrap_or(1000)
}

/// WCAG 2.x relative luminance.
pub fn luminance(color: u32) -> f64 {
    let [r, g, b] = hex_to_rgb(color).map(|v| {
        let c = v / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio, 1 (none) to 21 (black on white). AA needs 4.5 for body text, 3 for large
/// text.
pub fn contrast_ratio(a: u32, b: u32) -> f64 {
    let x = luminance(a);
    let y = luminance(b);
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Linear blend of two colors; `amount` 0 gives `a`, 1 gives `b`.
pub fn mix_hex(a: u32, b: u32, amount: f64) -> u32 {
    let a = hex_to_rgb(a);
    let b = hex_to_rgb(b);
    rgb_to_hex(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount))
}

/// Moves `fg` towards black or white (whichever helps) until it reaches `min` contrast against every
/// background. Returns `fg` unchanged when it already passes.
pub fn ensure_contrast(fg: u32, backgrounds: &[u32], min: f64) -> u32 {
    let worst = |color: u32| {
        backgrounds
            .iter()
            .map(|&bg| contrast_ratio(color, bg))
            .fold(f64::INFINITY, f64::min)
    };
    if worst(fg) >= min {
        return fg;
    }
    let average: f64 =
        backgrounds.iter().map(|&bg| luminance(bg)).sum::<f64>() / backgrounds.len() as f64;
    let towards = if average > 0.4 { 0x000000 } else { 0xffffff };
    (1..=20)
        .map(|step| mix_hex(fg, towards, f64::from(step) / 20.0))
        .find(|&candidate| worst(candidate) >= min)
        .unwrap_or(towards)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(r: u8, g: u8, b: u8, count: usize) -> Vec<u8> {
        [r, g, b, 255].repeat(count)
    }

    #[test]
    fn keeps_the_hue_of_a_colorful_image_and_darkens_it() {
        let color = pick_header_color(&solid(220, 40, 40, 64)).unwrap();
        let [r, g, _] = hex_to_rgb(color);
        assert!(r > g * 2.0);
        assert!(r < 220.0);
    }

    #[test]
    fn prefers_colorful_pixels_over_large_black_areas() {
        let mut data = solid(0, 0, 0, 60);
        data.extend(solid(40, 90, 220, 20));
        let [r, _, b] = hex_to_rgb(pick_header_color(&data).unwrap());
        assert!(b > r);
    }

    #[test]
    fn returns_none_for_fully_transparent_images() {
        assert_eq!(pick_header_color(&[0; 16]), None);
        assert_eq!(pick_header_color(&[]), None);
    }

    #[test]
    fn gives_the_same_numbers_as_the_web_app() {
        // Saturation capped at 0.75, lightness lifted or lowered into 0.28..0.42.
        assert_eq!(pick_header_color(&solid(255, 0, 0, 4)), Some(0xbb1b1b));
        assert_eq!(pick_header_color(&solid(0, 0, 0, 4)), Some(0x474747));
        assert_eq!(pick_header_color(&solid(255, 255, 255, 4)), Some(0x6b6b6b));
        // Equal scores: the color seen first wins.
        let mut data = solid(255, 0, 0, 2);
        data.extend(solid(0, 0, 255, 2));
        assert_eq!(pick_header_color(&data), Some(0xbb1b1b));
    }

    #[test]
    fn scales_large_covers_down() {
        let cover = RgbaImage::from_pixel(300, 300, image::Rgba([220, 40, 40, 255]));
        assert_eq!(
            dominant_color(&cover),
            pick_header_color(&solid(220, 40, 40, 64))
        );
        assert_eq!(dominant_color(&RgbaImage::new(0, 0)), None);
    }

    #[test]
    fn a_failed_extraction_is_tried_again() {
        let cache = ColorCache::default();
        assert_eq!(cache.get_or_extract("srv:1", || None), None);
        assert_eq!(
            cache.get_or_extract("srv:1", || Some(0x123456)),
            Some(0x123456)
        );
        assert_eq!(cache.get_or_extract("srv:1", || None), Some(0x123456));
    }

    #[test]
    fn takes_the_color_from_the_album_cover() {
        let track = Some("track");
        let of = |album| track_color_cover(track, album);
        assert_eq!(of(AlbumCoverLookup::Loaded(Some("album"))), Some("album"));
        assert_eq!(of(AlbumCoverLookup::Loaded(None)), track);
        assert_eq!(of(AlbumCoverLookup::Loading), None);
        assert_eq!(of(AlbumCoverLookup::Failed), track);
        assert_eq!(of(AlbumCoverLookup::NoAlbum), track);
    }

    #[test]
    fn requests_covers_in_fixed_sizes() {
        assert_eq!(cover_request_size(64.0, 1.0), 64);
        assert_eq!(cover_request_size(64.0, 1.25), 128);
        assert_eq!(cover_request_size(180.0, 3.0), 600);
        assert_eq!(cover_request_size(900.0, 2.0), 1000);
        assert_eq!(cover_request_size(64.0, 0.0), 64);
    }

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_hex(" #8b5cf6"), Some(0x8b5cf6));
        assert_eq!(parse_hex("#fff"), Some(0xffffff));
        assert_eq!(parse_hex("color-mix(red)"), None);
        assert_eq!(parse_hex("#+12345"), None);
        assert_eq!(parse_hex(""), None);
    }

    #[test]
    fn darkens_each_channel() {
        assert_eq!(darken(0xc86432, 0.5), 0x643219);
        assert_eq!(darken(0xc86432, 1.0), 0xc86432);
    }

    #[test]
    fn computes_known_contrast_ratios() {
        assert!((contrast_ratio(0x000000, 0xffffff) - 21.0).abs() < 0.5);
        assert!((contrast_ratio(0x777777, 0xffffff) - 4.48).abs() < 0.05);
    }

    #[test]
    fn ensure_contrast_pushes_a_color_until_it_passes() {
        let fixed = ensure_contrast(0x888888, &[0xffffff], 7.0);
        assert!(contrast_ratio(fixed, 0xffffff) >= 7.0);
        assert_eq!(ensure_contrast(0x000000, &[0xffffff], 7.0), 0x000000);
        assert_eq!(ensure_contrast(0x888888, &[0x000000], 25.0), 0xffffff);
    }

    #[test]
    fn converts_hsl_to_hex() {
        assert_eq!(hsl_to_hex(0.0, 1.0, 0.5), 0xff0000);
        assert_eq!(hsl_to_hex(120.0, 1.0, 0.25), 0x008000);
        assert_eq!(hsl_to_hex(-240.0, 1.0, 0.25), 0x008000);
    }
}
