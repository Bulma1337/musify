//! Background art for the Recap. A pattern is a list of path shapes in a coordinate system 100
//! units wide and `100 * aspect` tall. The same list is drawn on screen and on the share images, so
//! both look alike. Shapes are faint on purpose: text sits on top.
//!
//! The art of a year is fixed by the seed, the generator and the order of the calls to it: changing
//! any of them changes what earlier years look like.

use std::f64::consts::PI;

use super::chart::{PathCmd, coordinate as f, path_commands};
use super::palette::PatternKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeMode {
    Fill,
    Stroke,
}

/// Which palette color a shape uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Ink,
    Accent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PatternShape {
    /// The outline in SVG path syntax.
    pub d: String,
    pub mode: ShapeMode,
    /// Stroke width in pattern units, with round caps.
    pub width: Option<f64>,
    pub opacity: f64,
    pub tone: Tone,
}

impl PatternShape {
    /// The outline as drawing steps.
    pub fn commands(&self) -> Vec<PathCmd> {
        path_commands(&self.d)
    }

    fn fill(d: String, opacity: f64, tone: Tone) -> Self {
        Self {
            d,
            mode: ShapeMode::Fill,
            width: None,
            opacity,
            tone,
        }
    }

    fn stroke(d: String, width: f64, opacity: f64, tone: Tone) -> Self {
        Self {
            d,
            mode: ShapeMode::Stroke,
            width: Some(width),
            opacity,
            tone,
        }
    }
}

/// A small seeded generator (mulberry32): the same seed always gives the same sequence in [0, 1).
struct Random(u32);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

fn tone(accent: bool) -> Tone {
    if accent { Tone::Accent } else { Tone::Ink }
}

fn circle(cx: f64, cy: f64, r: f64) -> String {
    let radius = f(r);
    format!(
        "M{} {}a{radius} {radius} 0 1 0 {} 0a{radius} {radius} 0 1 0 {} 0Z",
        f(cx - r),
        f(cy),
        f(2.0 * r),
        f(-2.0 * r),
    )
}

/// A closed smooth blob around (cx, cy).
fn blob(cx: f64, cy: f64, r: f64, random: &mut Random) -> String {
    const POINTS: usize = 7;
    let radii: [f64; POINTS] = std::array::from_fn(|_| r * (0.72 + random.next() * 0.5));
    let at = |i: usize| {
        let angle = (i as f64 / POINTS as f64) * PI * 2.0;
        (
            cx + angle.cos() * radii[i % POINTS],
            cy + angle.sin() * radii[i % POINTS],
        )
    };
    // Catmull-Rom to cubic Bezier through all points.
    let mut d = String::new();
    for i in 0..POINTS {
        let p0 = at(i + POINTS - 1);
        let p1 = at(i);
        let p2 = at(i + 1);
        let p3 = at(i + 2);
        if i == 0 {
            d.push_str(&format!("M{} {}", f(p1.0), f(p1.1)));
        }
        d.push_str(&format!(
            "C{} {} {} {} {} {}",
            f(p1.0 + (p2.0 - p0.0) / 6.0),
            f(p1.1 + (p2.1 - p0.1) / 6.0),
            f(p2.0 - (p3.0 - p1.0) / 6.0),
            f(p2.1 - (p3.1 - p1.1) / 6.0),
            f(p2.0),
            f(p2.1),
        ));
    }
    d.push('Z');
    d
}

fn waves(h: f64, random: &mut Random) -> Vec<PatternShape> {
    const ROWS: u32 = 14;
    (0..ROWS)
        .map(|i| {
            let y = (h / f64::from(ROWS - 1)) * f64::from(i);
            let amp = 2.5 + random.next() * 4.0;
            let phase = random.next() * 8.0;
            let mut d = format!("M{} {}", f(-12.0 + phase), f(y));
            let step = format!("q3 {} 6 0t6 0", f(-amp));
            for _ in (-12..112).step_by(12) {
                d.push_str(&step);
            }
            let strong = i % 4 == 0;
            let opacity = if strong { 0.16 } else { 0.09 };
            PatternShape::stroke(d, 0.7, opacity, tone(strong))
        })
        .collect()
}

fn rings(h: f64, random: &mut Random) -> Vec<PatternShape> {
    let first = (
        20.0 + random.next() * 20.0,
        h * (0.15 + random.next() * 0.2),
    );
    let second = (
        65.0 + random.next() * 25.0,
        h * (0.65 + random.next() * 0.25),
    );
    let mut shapes = Vec::new();
    for (k, (cx, cy)) in [first, second].into_iter().enumerate() {
        for i in 1..=9 {
            let strong = i % 3 == 0;
            shapes.push(PatternShape::stroke(
                circle(cx, cy, (i * 8 + k * 3) as f64),
                if strong { 1.1 } else { 0.6 },
                if strong { 0.16 } else { 0.09 },
                tone(strong && k == 0),
            ));
        }
    }
    shapes
}

fn dots(h: f64, random: &mut Random) -> Vec<PatternShape> {
    const STEP: f64 = 7.5;
    let angle = random.next() * PI;
    let mut shapes = Vec::new();
    let mut y = 0.0;
    while y <= h + STEP {
        let mut x = 0.0;
        while x <= 100.0 + STEP {
            // Radius grows along a diagonal so the field looks like a halftone gradient.
            let t = (x * angle.cos() + y * angle.sin()) / (100.0 + h);
            let r = 0.4 + (t * PI * 2.0 + 1.0).sin().abs() * 2.2;
            let odd_row = f64::from(((y / STEP + 0.5).floor() as u32) % 2);
            shapes.push(PatternShape::fill(
                circle(x + odd_row * (STEP / 2.0), y, r),
                0.12,
                Tone::Ink,
            ));
            x += STEP;
        }
        y += STEP;
    }
    shapes
}

fn stripes(h: f64, random: &mut Random) -> Vec<PatternShape> {
    const GAP: f64 = 17.0;
    let slant = 25.0 + random.next() * 40.0;
    let mut shapes = Vec::new();
    let mut x = -slant - h;
    while x < 110.0 {
        let d = format!(
            "M{} {}L{} {}L{} 0L{} 0Z",
            f(x),
            f(h),
            f(x + slant + 6.0),
            f(h),
            f(x + slant + h + 6.0),
            f(x + h),
        );
        shapes.push(PatternShape::fill(d, 0.07, Tone::Ink));
        x += GAP;
    }
    shapes.push(PatternShape::stroke(
        format!("M-5 {}L105 {}", f(h * 0.55), f(h * 0.3)),
        1.4,
        0.18,
        Tone::Accent,
    ));
    shapes
}

fn grid(h: f64, random: &mut Random) -> Vec<PatternShape> {
    const STEP: f64 = 12.5;
    let mut shapes = Vec::new();
    let mut x = 0.0;
    while x <= 100.0 {
        let d = format!("M{x} 0V{}", f(h));
        shapes.push(PatternShape::stroke(d, 0.35, 0.12, Tone::Ink));
        x += STEP;
    }
    let mut y = 0.0;
    while y <= h {
        let d = format!("M0 {}H100", f(y));
        shapes.push(PatternShape::stroke(d, 0.35, 0.12, Tone::Ink));
        y += STEP;
    }
    let columns = (100.0 / STEP).floor();
    let rows = (h / STEP).floor();
    for i in 0..9 {
        let x = (random.next() * columns).floor() * STEP;
        let y = (random.next() * rows).floor() * STEP;
        let d = format!("M{x} {}h{STEP}v{STEP}h{}Z", f(y), -STEP);
        let strong = i % 3 == 0;
        let opacity = if strong { 0.14 } else { 0.06 };
        shapes.push(PatternShape::fill(d, opacity, tone(strong)));
    }
    shapes
}

fn blobs(h: f64, random: &mut Random) -> Vec<PatternShape> {
    (0..7)
        .map(|i| {
            let x = random.next() * 100.0;
            let y = random.next() * h;
            let radius = 14.0 + random.next() * 26.0;
            let d = blob(x, y, radius, random);
            let strong = i % 3 == 0;
            let opacity = if strong { 0.16 } else { 0.07 };
            PatternShape::fill(d, opacity, tone(strong))
        })
        .collect()
}

fn triangles(h: f64, random: &mut Random) -> Vec<PatternShape> {
    (0..26)
        .map(|i| {
            let x = random.next() * 100.0;
            let y = random.next() * h;
            let s = 5.0 + random.next() * 14.0;
            let rotate = random.next() * PI * 2.0;
            let points = [0.0, 1.0, 2.0].map(|k| {
                let a = rotate + (k * PI * 2.0) / 3.0;
                format!("{} {}", f(x + a.cos() * s), f(y + a.sin() * s))
            });
            let filled = i % 3 != 0;
            PatternShape {
                d: format!("M{}Z", points.join("L")),
                mode: if filled {
                    ShapeMode::Fill
                } else {
                    ShapeMode::Stroke
                },
                width: Some(0.6),
                opacity: if filled { 0.07 } else { 0.16 },
                tone: tone(i % 5 == 0),
            }
        })
        .collect()
}

/// Shapes of a pattern for a surface of `aspect` (height / width) and a year-specific variation.
pub fn pattern_shapes(kind: PatternKind, year: i32, aspect: f64) -> Vec<PatternShape> {
    // The seed uses the length of the name, as Musify 1.x did, so each year keeps its art.
    let seed = i64::from(year) * 7919 + kind.name().len() as i64;
    // Truncation to 32 bits is what JavaScript's `>>> 0` does.
    let mut random = Random(seed as u32);
    let h = 100.0 * aspect;
    match kind {
        PatternKind::Waves => waves(h, &mut random),
        PatternKind::Rings => rings(h, &mut random),
        PatternKind::Dots => dots(h, &mut random),
        PatternKind::Stripes => stripes(h, &mut random),
        PatternKind::Grid => grid(h, &mut random),
        PatternKind::Blobs => blobs(h, &mut random),
        PatternKind::Triangles => triangles(h, &mut random),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recap::palette::PATTERN_KINDS;

    #[test]
    fn draws_different_shapes_for_the_same_pattern_in_different_years() {
        let a = pattern_shapes(PatternKind::Blobs, 2024, 1.8);
        let b = pattern_shapes(PatternKind::Blobs, 2025, 1.8);
        assert_ne!(a, b);
        assert_eq!(pattern_shapes(PatternKind::Blobs, 2024, 1.8), a);
    }

    #[test]
    fn every_pattern_produces_faint_drawable_shapes_only() {
        for kind in PATTERN_KINDS {
            let shapes = pattern_shapes(kind, 2026, 1.8);
            assert!(shapes.len() > 5, "{kind:?}");
            for shape in &shapes {
                assert!(shape.opacity <= 0.2, "{kind:?}");
                assert!(shape.d.starts_with('M'), "{kind:?}");
                let commands = shape.commands();
                assert!(matches!(commands[0], PathCmd::MoveTo(_)), "{kind:?}");
                assert!(commands.len() > 1, "{kind:?}: {}", shape.d);
            }
        }
    }

    #[test]
    fn the_generator_stays_in_range() {
        let mut random = Random(7);
        for _ in 0..1000 {
            assert!((0.0..1.0).contains(&random.next()));
        }
    }
}
