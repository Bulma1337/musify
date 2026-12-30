//! Geometry of the Recap charts, and the paths the charts and background patterns are made of.
//!
//! Paths are written in SVG syntax, as Musify 1.x did; [`path_commands`] turns them into absolute
//! move/line/curve steps that a painter can follow.

use std::f64::consts::{FRAC_PI_2, TAU};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// One drawing step, in absolute coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCmd {
    MoveTo(Point),
    LineTo(Point),
    QuadTo { control: Point, to: Point },
    CubicTo { c1: Point, c2: Point, to: Point },
    Close,
}

/// Default distance of the maximum from the top of a chart.
pub const DEFAULT_TOP: f64 = 8.0;

/// A coordinate with at most two decimals, rounded and written like JavaScript does it.
pub(crate) fn coordinate(n: f64) -> String {
    let rounded = (n * 100.0 + 0.5).floor() / 100.0;
    // Never "-0".
    if rounded == 0.0 {
        "0".into()
    } else {
        rounded.to_string()
    }
}

/// A smooth path through all points (Catmull-Rom converted to cubic Beziers). The control points
/// are clamped between `min_y` and `max_y` so overshoot never leaves the chart.
pub fn smooth_path(points: &[Point], min_y: f64, max_y: f64) -> String {
    let Some(first) = points.first() else {
        return String::new();
    };
    let clamp = |y: f64| max_y.min(min_y.max(y));
    let r = coordinate;
    let mut d = format!("M{} {}", r(first.x), r(first.y));
    for (i, pair) in points.windows(2).enumerate() {
        let p0 = points[i.saturating_sub(1)];
        let (p1, p2) = (pair[0], pair[1]);
        let p3 = points[(i + 2).min(points.len() - 1)];
        d.push_str(&format!(
            "C{} {} {} {} {} {}",
            r(p1.x + (p2.x - p0.x) / 6.0),
            r(clamp(p1.y + (p2.y - p0.y) / 6.0)),
            r(p2.x - (p3.x - p1.x) / 6.0),
            r(clamp(p2.y - (p3.y - p1.y) / 6.0)),
            r(p2.x),
            r(p2.y),
        ));
    }
    d
}

/// Chart points for a series: x spread evenly over `width`, y scaled so the maximum sits at `top`.
pub fn series_points(values: &[f64], width: f64, height: f64, top: f64) -> Vec<Point> {
    let max = values.iter().copied().fold(1.0_f64, f64::max);
    values
        .iter()
        .enumerate()
        .map(|(i, &value)| Point {
            x: if values.len() == 1 {
                width / 2.0
            } else {
                (i as f64 / (values.len() - 1) as f64) * width
            },
            y: height - (value / max) * (height - top),
        })
        .collect()
}

enum Token {
    Command(char),
    Number(f64),
}

fn tokens(d: &str) -> Vec<Token> {
    let mut result = Vec::new();
    let mut chars = d.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_alphabetic() {
            result.push(Token::Command(c));
        } else if c.is_ascii_digit() || c == '-' || c == '.' {
            let mut number = String::from(c);
            while let Some(&next) = chars.peek() {
                if !next.is_ascii_digit() && next != '.' {
                    break;
                }
                number.push(next);
                chars.next();
            }
            if let Ok(value) = number.parse() {
                result.push(Token::Number(value));
            }
        }
    }
    result
}

/// The steps of a path in SVG syntax. Understands the commands Musify writes (move, line,
/// horizontal, vertical, cubic, quadratic, smooth quadratic, arc, close), absolute and relative;
/// stops at anything else.
pub fn path_commands(d: &str) -> Vec<PathCmd> {
    let tokens = tokens(d);
    let mut tokens = tokens.iter().peekable();
    let mut out = Vec::new();
    let mut current = Point::default();
    let mut start = Point::default();
    // The control point a following `t` mirrors.
    let mut quad: Option<Point> = None;
    while let Some(Token::Command(command)) = tokens.next() {
        let command = *command;
        let kind = command.to_ascii_uppercase();
        if kind == 'Z' {
            out.push(PathCmd::Close);
            current = start;
            quad = None;
            continue;
        }
        let count = match kind {
            'H' | 'V' => 1,
            'M' | 'L' | 'T' => 2,
            'Q' => 4,
            'C' => 6,
            'A' => 7,
            _ => break,
        };
        let mut repeated = false;
        // A command may be followed by several groups of numbers.
        while matches!(tokens.peek(), Some(Token::Number(_))) {
            let mut args = [0.0; 7];
            for arg in args.iter_mut().take(count) {
                let Some(Token::Number(value)) = tokens.next() else {
                    return out;
                };
                *arg = *value;
            }
            let base = if command.is_ascii_lowercase() {
                current
            } else {
                Point::default()
            };
            let at = |i: usize| Point {
                x: base.x + args[i],
                y: base.y + args[i + 1],
            };
            let mut next_quad = None;
            match kind {
                'M' if !repeated => {
                    current = at(0);
                    start = current;
                    out.push(PathCmd::MoveTo(current));
                }
                'M' | 'L' => {
                    current = at(0);
                    out.push(PathCmd::LineTo(current));
                }
                'H' => {
                    current.x = base.x + args[0];
                    out.push(PathCmd::LineTo(current));
                }
                'V' => {
                    current.y = base.y + args[0];
                    out.push(PathCmd::LineTo(current));
                }
                'C' => {
                    let to = at(4);
                    out.push(PathCmd::CubicTo {
                        c1: at(0),
                        c2: at(2),
                        to,
                    });
                    current = to;
                }
                'Q' | 'T' => {
                    let (control, to) = if kind == 'Q' {
                        (at(0), at(2))
                    } else {
                        let mirrored = quad.map_or(current, |c| Point {
                            x: 2.0 * current.x - c.x,
                            y: 2.0 * current.y - c.y,
                        });
                        (mirrored, at(0))
                    };
                    out.push(PathCmd::QuadTo { control, to });
                    next_quad = Some(control);
                    current = to;
                }
                _ => {
                    let to = at(5);
                    let large = args[3] != 0.0;
                    let sweep = args[4] != 0.0;
                    arc_to_cubics(&mut out, current, to, args[0].abs(), large, sweep);
                    current = to;
                }
            }
            quad = next_quad;
            repeated = true;
        }
    }
    out
}

/// A circular arc as cubic Beziers of at most a quarter turn each (SVG's endpoint form).
fn arc_to_cubics(
    out: &mut Vec<PathCmd>,
    from: Point,
    to: Point,
    radius: f64,
    large: bool,
    sweep: bool,
) {
    let (hx, hy) = ((from.x - to.x) / 2.0, (from.y - to.y) / 2.0);
    let half = hx.hypot(hy);
    if radius == 0.0 || half == 0.0 {
        out.push(PathCmd::LineTo(to));
        return;
    }
    // Rounded coordinates can leave the radius a hair too small to span the chord.
    let r = radius.max(half);
    let sign = if large != sweep { 1.0 } else { -1.0 };
    let k = sign * ((r * r - half * half).max(0.0)).sqrt() / half;
    let center = Point {
        x: (from.x + to.x) / 2.0 + k * hy,
        y: (from.y + to.y) / 2.0 - k * hx,
    };
    let first = (from.y - center.y).atan2(from.x - center.x);
    let mut angle = (to.y - center.y).atan2(to.x - center.x) - first;
    if !sweep && angle > 0.0 {
        angle -= TAU;
    } else if sweep && angle < 0.0 {
        angle += TAU;
    }
    let segments = ((angle.abs() / FRAC_PI_2) - 1e-9).ceil().max(1.0) as usize;
    let step = angle / segments as f64;
    let handle = 4.0 / 3.0 * (step / 4.0).tan() * r;
    let point = |a: f64| Point {
        x: center.x + r * a.cos(),
        y: center.y + r * a.sin(),
    };
    for i in 0..segments {
        let a = first + step * i as f64;
        let b = a + step;
        let (p1, p2) = (point(a), point(b));
        out.push(PathCmd::CubicTo {
            c1: Point {
                x: p1.x - handle * a.sin(),
                y: p1.y + handle * a.cos(),
            },
            c2: Point {
                x: p2.x + handle * b.sin(),
                y: p2.y - handle * b.cos(),
            },
            to: if i + 1 == segments { to } else { p2 },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn puts_the_maximum_at_the_top_margin_and_zero_at_the_bottom() {
        let points = series_points(&[0.0, 5.0, 10.0], 200.0, 100.0, 10.0);
        assert_eq!(points[0], p(0.0, 100.0));
        assert_eq!(points[2], p(200.0, 10.0));
        assert_eq!(points[1].y, 55.0);
    }

    #[test]
    fn copes_with_a_single_value_and_all_zeros() {
        assert_eq!(series_points(&[3.0], 100.0, 50.0, DEFAULT_TOP)[0].x, 50.0);
        let zeros = series_points(&[0.0, 0.0], 100.0, 50.0, DEFAULT_TOP);
        assert!(zeros.iter().all(|point| point.y == 50.0));
    }

    #[test]
    fn a_smooth_path_starts_at_the_first_point_and_ends_at_the_last() {
        let points = [p(0.0, 10.0), p(10.0, 20.0), p(20.0, 5.0)];
        let d = smooth_path(&points, f64::NEG_INFINITY, f64::INFINITY);
        assert!(d.starts_with("M0 10C"));
        assert!(d.ends_with("20 5"));
        assert_eq!(d.matches('C').count(), 2);
    }

    #[test]
    fn keeps_control_points_inside_the_clamp() {
        let points = [p(0.0, 0.0), p(10.0, 100.0), p(20.0, 0.0)];
        for command in path_commands(&smooth_path(&points, 0.0, 100.0)) {
            if let PathCmd::CubicTo { c1, c2, .. } = command {
                assert!((0.0..=100.0).contains(&c1.y));
                assert!((0.0..=100.0).contains(&c2.y));
            }
        }
    }

    #[test]
    fn an_empty_series_has_an_empty_path() {
        assert_eq!(smooth_path(&[], 0.0, 1.0), "");
        assert!(path_commands("").is_empty());
    }

    #[test]
    fn writes_coordinates_like_javascript() {
        assert_eq!(coordinate(55.0), "55");
        assert_eq!(coordinate(-0.001), "0");
        assert_eq!(coordinate(1.005_1), "1.01");
        assert_eq!(coordinate(-2.5), "-2.5");
    }

    #[test]
    fn reads_relative_and_shorthand_commands() {
        let commands = path_commands("M1 2h3v4H0V0q3 -2 6 0t6 0Z");
        assert_eq!(
            commands,
            [
                PathCmd::MoveTo(p(1.0, 2.0)),
                PathCmd::LineTo(p(4.0, 2.0)),
                PathCmd::LineTo(p(4.0, 6.0)),
                PathCmd::LineTo(p(0.0, 6.0)),
                PathCmd::LineTo(p(0.0, 0.0)),
                PathCmd::QuadTo {
                    control: p(3.0, -2.0),
                    to: p(6.0, 0.0),
                },
                // Mirrored control point of the curve before.
                PathCmd::QuadTo {
                    control: p(9.0, 2.0),
                    to: p(12.0, 0.0),
                },
                PathCmd::Close,
            ]
        );
    }

    #[test]
    fn two_half_arcs_make_a_circle() {
        let commands = path_commands("M5 10a5 5 0 1 0 10 0a5 5 0 1 0 -10 0Z");
        let ends: Vec<Point> = commands
            .iter()
            .filter_map(|c| match c {
                PathCmd::CubicTo { to, .. } => Some(*to),
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 4);
        for (end, expected) in ends.iter().zip([(10.0, 15.0), (15.0, 10.0), (10.0, 5.0)]) {
            assert!((end.x - expected.0).abs() < 1e-9 && (end.y - expected.1).abs() < 1e-9);
        }
        assert_eq!(ends[3], p(5.0, 10.0));
    }
}
