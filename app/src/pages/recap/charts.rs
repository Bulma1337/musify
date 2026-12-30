//! The charts of the slides: genre bars, the hours of a day and the months of the year.

use gpui::prelude::*;
use gpui::{Bounds, Div, Hsla, PathBuilder, Pixels, Window, canvas, div, fill, point, px, size};
use musify_core::i18n::format::month_narrow;
use musify_core::i18n::t;
use musify_core::recap::GenreShare;
use musify_core::recap::chart::{DEFAULT_TOP, PathCmd, path_commands, series_points, smooth_path};
use musify_core::recap::insights::{MonthTime, TimeOfDay};
use musify_ui::*;

use super::slides::Colors;
use super::timing::{Steps, eased, rise, spring, stagger};

/// The drawing area of the months chart, and the box around it that holds marker and labels.
const PLOT: (f32, f32) = (300., 120.);
const VIEW: (f32, f32) = (316., 160.);
const PAD: (f32, f32) = (8., 14.);

/// Width of a genre's bar next to the largest one, 0…1.
fn bar_share(share: f64, shares: impl Iterator<Item = f64>) -> f32 {
    let max = shares.fold(0.01_f64, f64::max);
    (share / max) as f32
}

/// The top genres with their shares. `start` is the delay of the list on the slide.
pub(super) fn genre_bars(
    genres: &[GenreShare],
    colors: Colors,
    width: f32,
    start: f32,
    t: f32,
) -> Div {
    let grown = eased(t, 0.3, 0.9);
    let mut list = div().mt(u(4.)).flex().flex_col().gap(u(16.));
    for (index, genre) in genres.iter().enumerate() {
        let bar = bar_share(genre.share, genres.iter().map(|g| g.share));
        let percent = (genre.share * 100.).round() as u32;
        let head = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(u(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .type_lg()
                    .bold()
                    .text_color(colors.ink)
                    .child(genre.row.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .type_sm()
                    .tabular()
                    .text_color(colors.soft)
                    .child(format!("{percent} %")),
            );
        let track = div()
            .h(u(12.))
            .w_full()
            .overflow_hidden()
            .rounded_full()
            .bg(colors.panel)
            .child(
                div()
                    .h_full()
                    .w(u(width * bar * grown))
                    .rounded_full()
                    .bg(colors.accent),
            );
        let item = div().flex().flex_col().gap(u(6.)).child(head).child(track);
        list = list.child(rise(t, start + stagger(index), item));
    }
    list
}

/// Height of an hour's bar as a part of the chart, never quite nothing.
fn hour_height(ms: u64, max: u64) -> f32 {
    (ms as f32 / max.max(1) as f32).max(0.04)
}

/// 24 bars, the busiest hour in the accent color, and the hours below.
pub(super) fn hour_chart(time: &TimeOfDay, colors: Colors, steps: &mut Steps) -> Div {
    const HEIGHT: f32 = 112.;
    let t = steps.t;
    let max = time.hourly.iter().copied().max().unwrap_or(0);
    let bars = time.hourly.iter().enumerate().map(|(hour, &ms)| {
        let grown = eased(t, 0.3 + hour as f32 * 0.02, 0.6);
        let peak = hour == time.peak_hour;
        div()
            .flex_1()
            .min_w_0()
            .h(u(HEIGHT * hour_height(ms, max) * grown))
            .rounded_t(u(3.))
            .bg(if peak {
                colors.accent
            } else {
                colors.soft.opacity(0.55)
            })
    });
    let axis = div()
        .mt(u(4.))
        .flex()
        .justify_between()
        .type_xs()
        .tabular()
        .text_color(colors.soft)
        .children(["0", "6", "12", "18", "24"]);
    steps.rise(
        div()
            .mt(u(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .h(u(HEIGHT))
                    .flex()
                    .items_end()
                    .gap(u(3.))
                    .children(bars),
            )
            .child(axis),
    )
}

/// The path as straight pieces, fine enough to look round.
fn flatten(commands: &[PathCmd]) -> Vec<(f32, f32)> {
    const PIECES: usize = 24;
    let mut points: Vec<(f32, f32)> = Vec::new();
    let mut last = (0.0_f64, 0.0_f64);
    for command in commands {
        match *command {
            PathCmd::MoveTo(to) | PathCmd::LineTo(to) => {
                last = (to.x, to.y);
                points.push((to.x as f32, to.y as f32));
            }
            PathCmd::CubicTo { c1, c2, to } => {
                for step in 1..=PIECES {
                    let s = step as f64 / PIECES as f64;
                    let r = 1. - s;
                    let (a, b, c, d) = (r * r * r, 3. * r * r * s, 3. * r * s * s, s * s * s);
                    let x = a * last.0 + b * c1.x + c * c2.x + d * to.x;
                    let y = a * last.1 + b * c1.y + c * c2.y + d * to.y;
                    points.push((x as f32, y as f32));
                }
                last = (to.x, to.y);
            }
            _ => {}
        }
    }
    points
}

/// The first `part` (0…1) of the length of a line.
fn drawn(points: &[(f32, f32)], part: f32) -> Vec<(f32, f32)> {
    if part >= 1. {
        return points.to_vec();
    }
    let length = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f32 = points.windows(2).map(|w| length(w[0], w[1])).sum();
    let mut left = total * part.max(0.);
    let mut out: Vec<(f32, f32)> = points.first().copied().into_iter().collect();
    for pair in points.windows(2) {
        if left <= 0. {
            break;
        }
        let piece = length(pair[0], pair[1]);
        if piece <= left {
            out.push(pair[1]);
        } else {
            let s = left / piece;
            let (a, b) = (pair[0], pair[1]);
            out.push((a.0 + (b.0 - a.0) * s, a.1 + (b.1 - a.1) * s));
        }
        left -= piece;
    }
    out
}

/// A filled circle of radius `radius` around a point, in window pixels.
fn dot(center: gpui::Point<Pixels>, radius: f32, color: Hsla, window: &mut Window) {
    let bounds = Bounds::new(
        point(center.x - px(radius), center.y - px(radius)),
        size(px(radius * 2.), px(radius * 2.)),
    );
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
}

struct Plot {
    line: Vec<(f32, f32)>,
    peak: Option<(f32, f32)>,
    colors: Colors,
    t: f32,
}

impl Plot {
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let scale = bounds.size.width / px(VIEW.0);
        let at = |(x, y): (f32, f32)| {
            point(
                bounds.origin.x + px((x + PAD.0) * scale),
                bounds.origin.y + px((y + PAD.1) * scale),
            )
        };
        let t = self.t;

        // The area below the line.
        let shade = ((t - 0.9) / 0.8).clamp(0., 1.);
        if let Some(&first) = self.line.first().filter(|_| shade > 0.) {
            let mut area = PathBuilder::fill();
            area.move_to(at(first));
            for &p in self.line.iter().skip(1) {
                area.line_to(at(p));
            }
            area.line_to(at((PLOT.0, PLOT.1)));
            area.line_to(at((0., PLOT.1)));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, self.colors.accent.opacity(0.18 * shade));
            }
        }

        // The line draws itself; round ends are dots of its width.
        let line = drawn(&self.line, eased(t, 0.25, 1.4));
        if let (Some(&first), true) = (line.first(), line.len() > 1) {
            let width = 3. * scale;
            let mut stroke = PathBuilder::stroke(px(width));
            stroke.move_to(at(first));
            for &p in line.iter().skip(1) {
                stroke.line_to(at(p));
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, self.colors.accent);
            }
            dot(at(first), width / 2., self.colors.accent, window);
            if let Some(&last) = line.last() {
                dot(at(last), width / 2., self.colors.accent, window);
            }
        }

        if let Some(peak) = self.peak {
            let grown = spring(t - 1.4);
            if grown > 0. {
                dot(at(peak), 7.5 * scale * grown, self.colors.accent, window);
                dot(at(peak), 4.5 * scale * grown, self.colors.ink, window);
            }
        }
    }
}

/// The line over the twelve months with the month names below, `width` design pixels wide.
pub(super) fn month_chart(
    months: &[MonthTime],
    peak: Option<usize>,
    colors: Colors,
    width: f32,
    steps: &mut Steps,
) -> Div {
    let values: Vec<f64> = months.iter().map(|month| month.ms as f64).collect();
    let (w, h) = (f64::from(PLOT.0), f64::from(PLOT.1));
    let points = series_points(&values, w, h, DEFAULT_TOP);
    let plot = Plot {
        line: flatten(&path_commands(&smooth_path(&points, 0., h))),
        peak: peak
            .and_then(|i| points.get(i))
            .map(|p| (p.x as f32, p.y as f32)),
        colors,
        t: steps.t,
    };
    let scale = width / VIEW.0;
    let font = 11. * scale;
    let labels = points.iter().enumerate().map(|(i, p)| {
        let strong = peak == Some(i);
        // The baseline sits 22 units below the plot.
        let baseline = (PLOT.1 + 22. + PAD.1) * scale;
        div()
            .absolute()
            .left(u((p.x as f32 + PAD.0 - 12.) * scale))
            .top(u(baseline - 0.95 * font))
            .w(u(24. * scale))
            .flex()
            .justify_center()
            .type_px(font, 1.2 * font)
            .map(|this| match strong {
                true => this.extrabold().text_color(colors.ink),
                false => this.medium().text_color(colors.soft),
            })
            .child(month_narrow(i as u32 + 1))
    });
    let chart = div()
        .id("recap-months")
        .role(gpui::Role::Image)
        .aria_label(t("recap.slides.months.chart"))
        .relative()
        .w(u(width))
        .h(u(VIEW.1 * scale))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| plot.paint(bounds, window),
            )
            .size_full(),
        )
        .children(labels);
    steps.rise(div().child(chart))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_relative_to_the_largest() {
        let shares = [0.5, 0.25];
        assert_eq!(bar_share(0.25, shares.into_iter()), 0.5);
        assert_eq!(bar_share(0., [0.].into_iter()), 0.);
        assert_eq!(hour_height(0, 100), 0.04);
        assert_eq!(hour_height(50, 100), 0.5);
        assert_eq!(hour_height(0, 0), 0.04);
    }

    #[test]
    fn a_line_is_drawn_by_its_length() {
        let line = [(0., 0.), (10., 0.), (10., 30.)];
        assert_eq!(drawn(&line, 0.5), [(0., 0.), (10., 0.), (10., 10.)]);
        assert_eq!(drawn(&line, 1.), line);
        assert_eq!(drawn(&line, 0.), [(0., 0.)]);
    }
}
