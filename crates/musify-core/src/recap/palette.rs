//! Colors and pattern kind of one Recap year. These are deliberate art colors, independent of the
//! app theme. Text always keeps WCAG AA against every surface it can sit on: `ink` 7:1, `ink_soft`
//! and `accent` 4.5:1. Colors are `0xRRGGBB`.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub rgb: u32,
    pub alpha: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecapPalette {
    pub id: Cow<'static, str>,
    /// Light text on dark gradients, dark text on light ones.
    pub dark: bool,
    pub bg_from: u32,
    pub bg_to: u32,
    /// Main text and big numbers.
    pub ink: u32,
    /// Secondary text.
    pub ink_soft: u32,
    /// Highlights: bars, ranks, the active progress segment.
    pub accent: u32,
    /// Translucent surface for cards, chosen to raise text contrast.
    pub panel: Panel,
}

/// Angle of the background gradient from `bg_from` to `bg_to`, in CSS degrees (180 = downwards).
pub const GRADIENT_ANGLE: f64 = 160.0;

const PANEL_DARK: Panel = Panel {
    rgb: 0x000000,
    alpha: 0.28,
};
const PANEL_LIGHT: Panel = Panel {
    rgb: 0xffffff,
    alpha: 0.45,
};

const fn panel_for(dark: bool) -> Panel {
    if dark { PANEL_DARK } else { PANEL_LIGHT }
}

const fn curated(
    id: &'static str,
    dark: bool,
    bg_from: u32,
    bg_to: u32,
    ink: u32,
    ink_soft: u32,
    accent: u32,
) -> RecapPalette {
    RecapPalette {
        id: Cow::Borrowed(id),
        dark,
        bg_from,
        bg_to,
        ink,
        ink_soft,
        accent,
        panel: panel_for(dark),
    }
}

/// Curated palettes. The order is chosen so that the pick for a year (stride 5 through the list) is
/// clearly different from the neighbouring years: dark and light, warm and cool alternate.
pub const CURATED: [RecapPalette; 12] = [
    curated(
        "dusk", true, 0x1b1035, 0x3a1c71, 0xfdf6ff, 0xd9c8f2, 0xffb86b,
    ),
    curated(
        "sand", false, 0xf6e8d0, 0xf2c9a0, 0x2b1708, 0x5a3a1f, 0x9a3412,
    ),
    curated(
        "deep", true, 0x04202c, 0x0b4f6c, 0xeffcff, 0xb6e3ef, 0x5eead4,
    ),
    curated(
        "citrus", false, 0xffe066, 0xffb703, 0x231a00, 0x4a3600, 0x7a1f00,
    ),
    curated(
        "plum", true, 0x2b0a2e, 0x6a1b5a, 0xfff2fa, 0xf1c7e3, 0xff9ecb,
    ),
    curated(
        "lagoon", false, 0xd8f3ee, 0xa9e2dc, 0x0a2c2a, 0x1f5450, 0x085959,
    ),
    curated(
        "ember", true, 0x2a0a0a, 0x7a1e1e, 0xfff4ec, 0xf6cdb8, 0xffd166,
    ),
    curated(
        "lilac", false, 0xece4ff, 0xcdbdf7, 0x1f1240, 0x483a78, 0x5b21b6,
    ),
    curated(
        "forest", true, 0x0d2418, 0x1f5d3b, 0xf6fff4, 0xc4e8cf, 0xf4d35e,
    ),
    curated(
        "coral", false, 0xff8a7a, 0xffb199, 0x2a0a05, 0x5a1f12, 0x7a0f24,
    ),
    curated(
        "aurora", true, 0x071a2f, 0x1b3a6b, 0xf2f7ff, 0xbcd0f2, 0x7cf2c4,
    ),
    curated(
        "paper", false, 0xf4f1ea, 0xe3dccf, 0x1c1c1c, 0x4d473d, 0xb3261e,
    ),
];

/// First year of the curated cycle; each of the next 12 years gets its own palette.
pub const CURATED_BASE_YEAR: i32 = 2024;
/// Coprime with 12, so a cycle of 12 consecutive years never repeats a palette.
const STRIDE: usize = 5;

pub const MIN_INK_CONTRAST: f64 = 7.0;
pub const MIN_SOFT_CONTRAST: f64 = 4.5;
pub const MIN_ACCENT_CONTRAST: f64 = 4.5;

// --- Color maths (WCAG 2.x). Generated years depend on it: they would change their colors ---------

fn channels(hex: u32) -> [f64; 3] {
    [16, 8, 0].map(|shift| f64::from((hex >> shift) & 0xff))
}

fn from_channels(rgb: [f64; 3]) -> u32 {
    rgb.iter()
        .fold(0, |hex, &c| (hex << 8) | c.clamp(0.0, 255.0).round() as u32)
}

/// h in degrees, s and l in 0..1.
fn hsl_to_hex(h: f64, s: f64, l: f64) -> u32 {
    let hue = ((h % 360.0 + 360.0) % 360.0) / 360.0;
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
    from_channels([
        channel(hue + 1.0 / 3.0) * 255.0,
        channel(hue) * 255.0,
        channel(hue - 1.0 / 3.0) * 255.0,
    ])
}

fn luminance(hex: u32) -> f64 {
    let [r, g, b] = channels(hex).map(|v| {
        let c = v / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast ratio, 1 (none) to 21 (black on white).
fn contrast_ratio(a: u32, b: u32) -> f64 {
    let x = luminance(a);
    let y = luminance(b);
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Linear blend; `amount` 0 gives `a`, 1 gives `b`.
fn mix_hex(a: u32, b: u32, amount: f64) -> u32 {
    let (a, b) = (channels(a), channels(b));
    from_channels(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * amount))
}

/// Moves `fg` towards black or white (whichever helps) until it reaches `min` contrast against every
/// background. Returns `fg` unchanged when it already passes.
fn ensure_contrast(fg: u32, backgrounds: &[u32], min: f64) -> u32 {
    let enough = |color| passes(color, backgrounds, min);
    if enough(fg) {
        return fg;
    }
    let mean = backgrounds.iter().map(|&bg| luminance(bg)).sum::<f64>() / backgrounds.len() as f64;
    let towards = if mean > 0.4 { 0x000000 } else { 0xffffff };
    (1..=20)
        .map(|step| mix_hex(fg, towards, f64::from(step) / 20.0))
        .find(|&candidate| enough(candidate))
        .unwrap_or(towards)
}

fn passes(fg: u32, surfaces: &[u32], min: f64) -> bool {
    surfaces.iter().all(|&bg| contrast_ratio(fg, bg) >= min)
}

/// Every background text can sit on: both gradient stops, their middle, and each of them under the
/// translucent card panel.
pub fn text_surfaces(dark: bool, bg_from: u32, bg_to: u32) -> [u32; 6] {
    let mid = mix_hex(bg_from, bg_to, 0.5);
    let panel = panel_for(dark);
    let under = |c| mix_hex(c, panel.rgb, panel.alpha);
    [
        bg_from,
        bg_to,
        mid,
        under(bg_from),
        under(bg_to),
        under(mid),
    ]
}

/// One generated palette: `step` > 0 darkens (dark) or lightens (light) the background.
fn generated_variant(year: i32, hue: f64, dark: bool, step: u32) -> RecapPalette {
    let step = f64::from(step);
    let bg_from = if dark {
        hsl_to_hex(hue, 0.55, (0.12 - 0.008 * step).max(0.03))
    } else {
        hsl_to_hex(hue, 0.7, (0.92 + 0.005 * step).min(0.98))
    };
    let bg_to = if dark {
        hsl_to_hex(hue + 35.0, 0.6, (0.25 - 0.015 * step).max(0.06))
    } else {
        hsl_to_hex(hue + 30.0, 0.7, (0.8 + 0.012 * step).min(0.95))
    };
    let surfaces = text_surfaces(dark, bg_from, bg_to);
    let ink = if dark {
        hsl_to_hex(hue, 0.4, 0.96)
    } else {
        hsl_to_hex(hue, 0.5, 0.1)
    };
    let ink_soft = if dark {
        hsl_to_hex(hue, 0.3, 0.82)
    } else {
        hsl_to_hex(hue, 0.35, 0.25)
    };
    let accent = if dark {
        hsl_to_hex(hue + 160.0, 0.9, 0.68)
    } else {
        hsl_to_hex(hue + 200.0, 0.8, 0.28)
    };
    RecapPalette {
        id: Cow::Owned(format!("generated-{year}")),
        dark,
        bg_from,
        bg_to,
        ink: ensure_contrast(ink, &surfaces, MIN_INK_CONTRAST),
        ink_soft: ensure_contrast(ink_soft, &surfaces, MIN_SOFT_CONTRAST + 0.5),
        accent: ensure_contrast(accent, &surfaces, MIN_ACCENT_CONTRAST + 0.5),
        panel: panel_for(dark),
    }
}

fn readable(p: &RecapPalette) -> bool {
    let surfaces = text_surfaces(p.dark, p.bg_from, p.bg_to);
    passes(p.ink, &surfaces, MIN_INK_CONTRAST)
        && passes(p.ink_soft, &surfaces, MIN_SOFT_CONTRAST)
        && passes(p.accent, &surfaces, MIN_ACCENT_CONTRAST)
}

/// Fallback for years outside the curated cycle: hue from the golden angle (neighbouring years are
/// 137 degrees apart), light or dark by year. Text colors are nudged until they pass AA on every
/// surface. Bright hues (yellow-green) can't carry light text on a dark gradient: such a year flips
/// to the light variant first, and only if that fails too the background is darkened or lightened
/// step by step.
pub fn generated_palette(year: i32, hue_shift: f64) -> RecapPalette {
    let hue = (f64::from(year) * 137.508 + hue_shift) % 360.0;
    let dark = year % 3 != 0;
    let mut last = generated_variant(year, hue, dark, 0);
    let others = std::iter::once((!dark, 0)).chain((1..=12).map(|step| (dark, step)));
    for (mode, step) in others {
        if readable(&last) {
            break;
        }
        last = generated_variant(year, hue, mode, step);
    }
    last
}

fn curated_for(year: i32) -> Option<RecapPalette> {
    let offset = usize::try_from(year.checked_sub(CURATED_BASE_YEAR)?).ok()?;
    (offset < CURATED.len()).then(|| CURATED[(offset * STRIDE) % CURATED.len()].clone())
}

fn rgb_distance(a: u32, b: u32) -> f64 {
    let (a, b) = (channels(a), channels(b));
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// Neighbouring years must not look alike (gradient stops and accent).
fn too_similar(a: &RecapPalette, b: &RecapPalette) -> bool {
    let gradient = rgb_distance(a.bg_from, b.bg_from) + rgb_distance(a.bg_to, b.bg_to);
    gradient <= 150.0 || rgb_distance(a.accent, b.accent) <= 40.0
}

/// The palette of a year: deterministic, curated for 2024 to 2035, generated otherwise.
pub fn palette_for_year(year: i32) -> RecapPalette {
    if let Some(found) = curated_for(year) {
        return found;
    }
    // The years right before and after the curated cycle are generated: turn their hue away from the
    // curated neighbour if they happen to look like it, without running into the other neighbour.
    let next = curated_for(year.saturating_add(1));
    let other_year = if next.is_some() {
        year.saturating_sub(1)
    } else {
        year.saturating_add(1)
    };
    let neighbour = next.or_else(|| curated_for(year.saturating_sub(1)));
    let generated = generated_palette(year, 0.0);
    let Some(neighbour) = neighbour else {
        return generated;
    };
    let other = generated_palette(other_year, 0.0);
    let fits = |p: &RecapPalette| !too_similar(p, &neighbour) && !too_similar(p, &other);
    if fits(&generated) {
        return generated;
    }
    [
        120.0, 240.0, 60.0, 180.0, 300.0, 30.0, 90.0, 150.0, 210.0, 270.0, 330.0,
    ]
    .into_iter()
    .map(|shift| generated_palette(year, shift))
    .find(fits)
    .unwrap_or(generated)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PatternKind {
    Waves,
    Rings,
    Dots,
    Stripes,
    Grid,
    Blobs,
    Triangles,
}

pub const PATTERN_KINDS: [PatternKind; 7] = [
    PatternKind::Waves,
    PatternKind::Rings,
    PatternKind::Dots,
    PatternKind::Stripes,
    PatternKind::Grid,
    PatternKind::Blobs,
    PatternKind::Triangles,
];

impl PatternKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Waves => "waves",
            Self::Rings => "rings",
            Self::Dots => "dots",
            Self::Stripes => "stripes",
            Self::Grid => "grid",
            Self::Blobs => "blobs",
            Self::Triangles => "triangles",
        }
    }
}

/// The background pattern of a year. Neighbouring years differ (step 3 through 7 kinds).
pub fn pattern_for_year(year: i32) -> PatternKind {
    let index = (i64::from(year) * 3 + 1).rem_euclid(PATTERN_KINDS.len() as i64);
    PATTERN_KINDS[index as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_text_contrast_in_every_year() {
        for year in 2000..=2100 {
            let p = palette_for_year(year);
            for bg in text_surfaces(p.dark, p.bg_from, p.bg_to) {
                assert!(contrast_ratio(p.ink, bg) >= MIN_INK_CONTRAST, "ink {year}");
                assert!(
                    contrast_ratio(p.ink_soft, bg) >= MIN_SOFT_CONTRAST,
                    "soft {year}"
                );
                assert!(
                    contrast_ratio(p.accent, bg) >= MIN_ACCENT_CONTRAST,
                    "accent {year}"
                );
            }
        }
    }

    #[test]
    fn is_deterministic() {
        assert_eq!(palette_for_year(2031), palette_for_year(2031));
        assert_eq!(generated_palette(2050, 0.0), generated_palette(2050, 0.0));
    }

    #[test]
    fn gives_every_year_of_the_curated_cycle_its_own_palette() {
        let ids: std::collections::HashSet<_> = (0..12)
            .map(|i| palette_for_year(CURATED_BASE_YEAR + i).id)
            .collect();
        assert_eq!(ids.len(), CURATED.len());
    }

    #[test]
    fn uses_the_generated_fallback_outside_the_curated_cycle() {
        assert_eq!(palette_for_year(2010).id, "generated-2010");
        assert!(
            palette_for_year(CURATED_BASE_YEAR + 12)
                .id
                .starts_with("generated-")
        );
    }

    #[test]
    fn looks_clearly_different_from_one_year_to_the_next() {
        for year in 2000..2100 {
            let a = palette_for_year(year);
            let b = palette_for_year(year + 1);
            let gradient = rgb_distance(a.bg_from, b.bg_from) + rgb_distance(a.bg_to, b.bg_to);
            // Generated years sometimes have to give up some color distance for readable text.
            let generated = a.id.starts_with("generated-") || b.id.starts_with("generated-");
            let floor = if generated { 120.0 } else { 150.0 };
            assert!(gradient > floor, "{year}: {gradient}");
            assert!(rgb_distance(a.accent, b.accent) > 40.0, "accent {year}");
        }
    }

    #[test]
    fn alternates_dark_and_light_across_the_curated_cycle() {
        for year in CURATED_BASE_YEAR..CURATED_BASE_YEAR + 11 {
            assert_ne!(palette_for_year(year).dark, palette_for_year(year + 1).dark);
        }
    }

    #[test]
    fn changes_the_pattern_from_year_to_year() {
        for year in 2000..2100 {
            assert_ne!(pattern_for_year(year), pattern_for_year(year + 1));
        }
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
    }

    #[test]
    fn converts_hsl_to_hex() {
        assert_eq!(hsl_to_hex(0.0, 1.0, 0.5), 0xff0000);
        assert_eq!(hsl_to_hex(120.0, 1.0, 0.25), 0x008000);
    }
}
