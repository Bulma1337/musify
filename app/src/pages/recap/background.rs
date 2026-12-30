//! The moving patterns behind the Recap.
//!
//! GPUI clips to rectangles only, so the gradient gets round corners of its own and the pattern is
//! cut to the same rounded rectangle point by point. For that the shapes are turned into polygons
//! (strokes into their outlines) once per year; a frame only moves, scales and cuts them.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Bounds, FillOptions, FillRule, PathBuilder, PathStyle, Pixels, SharedString, Window,
    canvas, fill, linear_color_stop, linear_gradient, point, px,
};
use musify_core::recap::chart::{PathCmd, Point};
use musify_core::recap::palette::{
    GRADIENT_ANGLE, PatternKind, RecapPalette, palette_for_year, pattern_for_year,
};
use musify_core::recap::patterns::{ShapeMode, Tone, pattern_shapes};
use musify_ui::motion::bezier;
use musify_ui::*;

/// A tall pattern, cropped to whatever shape the area has (height / width).
const ASPECT: f64 = 1.8;
/// Stroke width in pattern units of a shape that names none.
const STROKE: f64 = 0.6;
/// Seconds of one way there and back of the drift.
const DRIFT_SECONDS: f32 = 28.;
const DRIFT: (f32, f32) = (-2.5, 1.5);
/// About 30 frames per second.
const FRAME: Duration = Duration::from_millis(33);
/// Straight pieces of one round corner.
const CORNER_STEPS: usize = 8;

type Vertex = (f32, f32);

/// Contours of one color, filled together (non-zero winding).
struct Layer {
    contours: Vec<Vec<Vertex>>,
    tone: Tone,
    opacity: f32,
}

struct Art {
    layers: Vec<Layer>,
    since: Instant,
}

/// The pattern of a year, `width` × `height` design pixels; without movement when `still`. Fills
/// its (`relative`) parent.
pub fn pattern_background(
    year: i32,
    _width: f32,
    _height: f32,
    still: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    // The real size is the one the canvas gets, which also follows the zoom.
    rounded_pattern_background(year, 0., (0., 0.), still, window, cx)
}

/// [`pattern_background`] with round corners of `radius`, reaching `grow` design pixels beyond the
/// parent on each side (horizontal, vertical) for the hover of a tile.
pub(super) fn rounded_pattern_background(
    year: i32,
    radius: f32,
    grow: (f32, f32),
    still: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let key = SharedString::from(format!("recap-pattern-{year}"));
    let art = window
        .use_keyed_state(key, cx, |_, _| {
            Rc::new(Art {
                layers: layers(year),
                since: Instant::now(),
            })
        })
        .read(cx)
        .clone();
    let palette = palette_for_year(year);
    let moving = !still && !cx.reduce_motion();
    if moving {
        redraw_in("recap-drift", FRAME, window, cx);
    }

    canvas(
        move |_, _, _| {},
        move |bounds, _, window, _| {
            let shift = if moving {
                drift(art.since.elapsed().as_secs_f32())
            } else {
                (0., 0.)
            };
            let radius = upx(radius, window) / px(1.);
            paint(&art.layers, &palette, bounds, radius, shift, window);
        },
    )
    .absolute()
    .top(u(-grow.1))
    .bottom(u(-grow.1))
    .left(u(-grow.0))
    .right(u(-grow.0))
}

fn paint(
    layers: &[Layer],
    palette: &RecapPalette,
    bounds: Bounds<Pixels>,
    radius: f32,
    shift: Vertex,
    window: &mut Window,
) {
    let (width, height) = (bounds.size.width / px(1.), bounds.size.height / px(1.));
    if width <= 0. || height <= 0. {
        return;
    }
    let gradient = linear_gradient(
        GRADIENT_ANGLE as f32,
        linear_color_stop(theme::hex(palette.bg_from), 0.),
        linear_color_stop(theme::hex(palette.bg_to), 1.),
    );
    window.paint_quad(fill(bounds, gradient).corner_radii(px(radius)));

    // `preserveAspectRatio="xMidYMid slice"` of a view box of 100 × 100 * ASPECT.
    let tall = 100. * ASPECT as f32;
    let scale = (width / 100.).max(height / tall);
    let offset = (
        (width - 100. * scale) / 2. + shift.0 * scale,
        (height - tall * scale) / 2. + shift.1 * scale,
    );
    let area = rounded_rect(width, height, radius);
    let (left, top) = (bounds.origin.x / px(1.), bounds.origin.y / px(1.));
    let mut moved = Vec::new();

    for layer in layers {
        let mut builder = PathBuilder::fill().with_style(PathStyle::Fill(FillOptions {
            fill_rule: FillRule::NonZero,
        }));
        let mut empty = true;
        for contour in &layer.contours {
            moved.clear();
            moved.extend(
                contour
                    .iter()
                    .map(|&(x, y)| (offset.0 + x * scale, offset.1 + y * scale)),
            );
            let Some(inside) = clip(&moved, &area, (width, height), radius) else {
                continue;
            };
            let points: Vec<_> = inside
                .iter()
                .map(|&(x, y)| point(px(left + x), px(top + y)))
                .collect();
            builder.add_polygon(&points, true);
            empty = false;
        }
        if empty {
            continue;
        }
        let color = theme::hex(match layer.tone {
            Tone::Ink => palette.ink,
            Tone::Accent => palette.accent,
        });
        if let Ok(path) = builder.build() {
            window.paint_path(path, color.opacity(layer.opacity));
        }
    }
}

/// Where the pattern is after `seconds`, in pattern units: there in half of the time and back.
fn drift(seconds: f32) -> Vertex {
    let t = (seconds / DRIFT_SECONDS).fract();
    let ease = |t: f32| bezier(0.42, 0., 0.58, 1., t);
    let way = if t < 0.5 {
        ease(t * 2.)
    } else {
        1. - ease(t * 2. - 1.)
    };
    (DRIFT.0 * way, DRIFT.1 * way)
}

/// The shapes of a year as contours in pattern units.
fn layers(year: i32) -> Vec<Layer> {
    let kind = pattern_for_year(year);
    let mut layers: Vec<Layer> = Vec::new();
    for shape in pattern_shapes(kind, year, ASPECT) {
        let half = (shape.width.unwrap_or(STROKE) / 2.) as f32;
        let mut contours = Vec::new();
        for (points, closed) in flatten(&shape.commands()) {
            match shape.mode {
                ShapeMode::Fill => contours.push(points),
                ShapeMode::Stroke => contours.extend(outline(&points, closed, half)),
            }
        }
        let opacity = shape.opacity as f32;
        // Hundreds of dots that never touch: one path for all of them is enough.
        match layers.last_mut() {
            Some(last) if kind == PatternKind::Dots => last.contours.append(&mut contours),
            _ => layers.push(Layer {
                contours,
                tone: shape.tone,
                opacity,
            }),
        }
    }
    layers
}

/// Path steps as polylines, each with whether it is closed. Curves get about one piece per unit.
fn flatten(commands: &[PathCmd]) -> Vec<(Vec<Vertex>, bool)> {
    fn vertex(p: Point) -> Vertex {
        (p.x as f32, p.y as f32)
    }
    fn distance(a: Vertex, b: Vertex) -> f32 {
        (b.0 - a.0).hypot(b.1 - a.1)
    }
    fn push(line: &mut Vec<Vertex>, p: Vertex) {
        if line.last().is_none_or(|&last| distance(last, p) > 1e-3) {
            line.push(p);
        }
    }
    fn finish(lines: &mut Vec<(Vec<Vertex>, bool)>, line: &mut Vec<Vertex>, closed: bool) {
        let mut points = std::mem::take(line);
        // The last point of a closed shape often repeats the first.
        if closed && points.len() > 1 && distance(points[0], points[points.len() - 1]) <= 0.02 {
            points.pop();
        }
        if points.len() > 1 {
            lines.push((points, closed));
        }
    }
    let steps = |length: f32| (length.ceil() as usize).clamp(4, 48);

    let mut lines = Vec::new();
    let mut line: Vec<Vertex> = Vec::new();
    for &command in commands {
        let from = line.last().copied().unwrap_or_default();
        match command {
            PathCmd::MoveTo(to) => {
                finish(&mut lines, &mut line, false);
                line.push(vertex(to));
            }
            PathCmd::LineTo(to) => push(&mut line, vertex(to)),
            PathCmd::QuadTo { control, to } => {
                let (c, to) = (vertex(control), vertex(to));
                let count = steps(distance(from, c) + distance(c, to));
                for i in 1..=count {
                    let t = i as f32 / count as f32;
                    let u = 1. - t;
                    let at = |a: f32, b: f32, d: f32| u * u * a + 2. * u * t * b + t * t * d;
                    push(&mut line, (at(from.0, c.0, to.0), at(from.1, c.1, to.1)));
                }
            }
            PathCmd::CubicTo { c1, c2, to } => {
                let (a, b, to) = (vertex(c1), vertex(c2), vertex(to));
                let count = steps(distance(from, a) + distance(a, b) + distance(b, to));
                for i in 1..=count {
                    let t = i as f32 / count as f32;
                    let u = 1. - t;
                    let at = |p: f32, q: f32, r: f32, s: f32| {
                        u * u * u * p + 3. * u * u * t * q + 3. * u * t * t * r + t * t * t * s
                    };
                    push(
                        &mut line,
                        (at(from.0, a.0, b.0, to.0), at(from.1, a.1, b.1, to.1)),
                    );
                }
            }
            PathCmd::Close => {
                let start = line.first().copied();
                finish(&mut lines, &mut line, true);
                // What follows without a move starts where the closed shape did.
                line.extend(start);
            }
        }
    }
    finish(&mut lines, &mut line, false);
    lines
}

/// The area a line of twice `half` width covers, with mitered corners: two contours of opposite
/// direction for a closed line, one for an open line.
fn outline(points: &[Vertex], closed: bool, half: f32) -> Vec<Vec<Vertex>> {
    let count = points.len();
    if count < 2 {
        return Vec::new();
    }
    let normal = |a: Vertex, b: Vertex| {
        let (x, y) = (b.0 - a.0, b.1 - a.1);
        let length = x.hypot(y).max(f32::EPSILON);
        (-y / length, x / length)
    };
    let mut left = Vec::with_capacity(count * 2);
    let mut right = Vec::with_capacity(count);
    for (i, &p) in points.iter().enumerate() {
        let before = (closed || i > 0).then(|| normal(points[(i + count - 1) % count], p));
        let after = (closed || i + 1 < count).then(|| normal(p, points[(i + 1) % count]));
        let first = before.or(after).unwrap_or_default();
        let second = after.unwrap_or(first);
        let (x, y) = (first.0 + second.0, first.1 + second.1);
        let length = x.hypot(y);
        let offset = if length < 1e-3 {
            (first.0 * half, first.1 * half)
        } else {
            let miter = (x / length, y / length);
            let cos = miter.0 * first.0 + miter.1 * first.1;
            // Very sharp corners would reach far out.
            let reach = if cos > 0.25 { half / cos } else { half };
            (miter.0 * reach, miter.1 * reach)
        };
        left.push((p.0 + offset.0, p.1 + offset.1));
        right.push((p.0 - offset.0, p.1 - offset.1));
    }
    right.reverse();
    if closed {
        vec![left, right]
    } else {
        left.append(&mut right);
        vec![left]
    }
}

/// A rounded rectangle from (0, 0), clockwise on the screen.
fn rounded_rect(width: f32, height: f32, radius: f32) -> Vec<Vertex> {
    let r = radius.min(width / 2.).min(height / 2.).max(0.);
    if r == 0. {
        return vec![(0., 0.), (width, 0.), (width, height), (0., height)];
    }
    let corners = [
        (width - r, r, -90.0_f32),
        (width - r, height - r, 0.),
        (r, height - r, 90.),
        (r, r, 180.),
    ];
    corners
        .iter()
        .flat_map(|&(x, y, start)| {
            (0..=CORNER_STEPS).map(move |i| {
                let angle = (start + 90. * i as f32 / CORNER_STEPS as f32).to_radians();
                (x + r * angle.cos(), y + r * angle.sin())
            })
        })
        .collect()
}

/// The part of a contour inside the convex `area` (Sutherland-Hodgman); `None` if there is none.
fn clip(
    contour: &[Vertex],
    area: &[Vertex],
    (width, height): Vertex,
    radius: f32,
) -> Option<Vec<Vertex>> {
    let mut min = (f32::MAX, f32::MAX);
    let mut max = (f32::MIN, f32::MIN);
    for &(x, y) in contour {
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    if max.0 <= 0. || max.1 <= 0. || min.0 >= width || min.1 >= height {
        return None;
    }
    // Most shapes are inside and nowhere near a corner: nothing to cut.
    let inside = min.0 >= 0. && min.1 >= 0. && max.0 <= width && max.1 <= height;
    let near_corner =
        (min.0 < radius || max.0 > width - radius) && (min.1 < radius || max.1 > height - radius);
    if inside && !near_corner {
        return Some(contour.to_vec());
    }

    let mut result = contour.to_vec();
    let mut input = Vec::new();
    for (i, &a) in area.iter().enumerate() {
        let b = area[(i + 1) % area.len()];
        let side = |p: Vertex| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        std::mem::swap(&mut input, &mut result);
        result.clear();
        let Some(&last) = input.last() else {
            break;
        };
        let mut previous = last;
        for &p in &input {
            let (from, to) = (side(previous), side(p));
            if (from >= 0.) != (to >= 0.) {
                let t = from / (from - to);
                result.push((
                    previous.0 + (p.0 - previous.0) * t,
                    previous.1 + (p.1 - previous.1) * t,
                ));
            }
            if to >= 0. {
                result.push(p);
            }
            previous = p;
        }
    }
    (result.len() > 2).then_some(result)
}

#[cfg(test)]
mod tests {
    use musify_core::recap::chart::path_commands;

    use super::*;

    #[test]
    fn drifts_there_and_back() {
        assert_eq!(drift(0.), (0., 0.));
        let (x, y) = drift(DRIFT_SECONDS / 2.);
        assert!((x - DRIFT.0).abs() < 0.01 && (y - DRIFT.1).abs() < 0.01);
        let (x, _) = drift(DRIFT_SECONDS * 0.999);
        assert!(x.abs() < 0.01);
    }

    #[test]
    fn closed_shapes_do_not_repeat_their_first_point() {
        let lines = flatten(&path_commands("M0 0L10 0L10 10L0 0Z"));
        assert_eq!(lines, [(vec![(0., 0.), (10., 0.), (10., 10.)], true)]);
    }

    #[test]
    fn a_line_gets_its_width() {
        let contours = outline(&[(0., 0.), (10., 0.)], false, 1.);
        assert_eq!(contours, [vec![(0., 1.), (10., 1.), (10., -1.), (0., -1.)]]);
        assert_eq!(outline(&[(0., 0.), (5., 0.), (5., 5.)], true, 1.).len(), 2);
    }

    #[test]
    fn cuts_to_the_rounded_area() {
        let area = rounded_rect(100., 50., 10.);
        let all = [(-20., -20.), (120., -20.), (120., 70.), (-20., 70.)];
        let inside = clip(&all, &area, (100., 50.), 10.).unwrap_or_default();
        assert!(!inside.is_empty());
        for (x, y) in inside {
            assert!((-0.01..=100.01).contains(&x) && (-0.01..=50.01).contains(&y));
            // Nothing is left in the very corner.
            assert!(x + y > 2.);
        }
        let outside = [(200., 0.), (210., 0.), (210., 10.)];
        assert_eq!(clip(&outside, &area, (100., 50.), 10.), None);
    }

    #[test]
    fn every_year_has_something_to_draw() {
        for year in 2024..2031 {
            let layers = layers(year);
            assert!(
                layers.iter().any(|layer| !layer.contours.is_empty()),
                "{year}"
            );
        }
    }
}
