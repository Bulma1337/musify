//! One line of the lyrics, filled word by word where the lyrics know when words begin, and what the
//! page and the card share to move lines: their measured places and an eased movement.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    App, Bounds, ContentMask, Div, Pixels, Role, SharedString, TextAlign, Window, canvas, div,
    point, px, size,
};
use musify_core::lyrics::clock::LineState;
use musify_core::model::LyricWord;
use musify_ui::*;

/// Duration of the color change of a line.
const TONE_MS: u64 = 300;
/// Line height of synced lines, relative to the font size.
pub const LINE_HEIGHT: f32 = 1.25;

/// Top and height of each line in window pixels, from the top of the first one.
pub type Measured = Rc<RefCell<Vec<(f32, f32)>>>;

/// For `on_children_prepainted`: keeps the places of the lines, and draws another frame when they
/// have changed (other text, width or zoom), so that the movement uses the new ones.
pub fn measure(into: &Measured) -> impl Fn(Vec<Bounds<Pixels>>, &mut Window, &mut App) + 'static {
    let into = into.clone();
    move |bounds, window, _| {
        let first = bounds.first().map_or(px(0.), |line| line.origin.y);
        let places: Vec<(f32, f32)> = bounds
            .iter()
            .map(|line| ((line.origin.y - first) / px(1.), line.size.height / px(1.)))
            .collect();
        if moved(&into.borrow(), &places) {
            *into.borrow_mut() = places;
            window.request_animation_frame();
        }
    }
}

/// Rounding to screen pixels while scrolling is not a change.
fn moved(old: &[(f32, f32)], new: &[(f32, f32)]) -> bool {
    old.len() != new.len()
        || old
            .iter()
            .zip(new)
            .any(|(a, b)| (a.0 - b.0).abs() > 1.5 || (a.1 - b.1).abs() > 1.5)
}

/// A value on its way from one place to another.
#[derive(Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    ms: f32,
}

impl Tween {
    pub fn new(from: f32, to: f32, ms: f32) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
            ms,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    /// The value now, and whether it is still moving.
    pub fn now(&self, curve: fn(f32) -> f32) -> (f32, bool) {
        let t = self.start.elapsed().as_secs_f32() * 1000. / self.ms;
        if t >= 1. {
            (self.to, false)
        } else {
            (self.from + (self.to - self.from) * curve(t), true)
        }
    }
}

/// The words of a line as one text, with the bytes each word takes in it. Spaces are collapsed like
/// the browser did it, so the text reads like the line without word timing.
pub fn words_text(words: &[LyricWord]) -> (String, Vec<Range<usize>>) {
    let mut text = String::new();
    let mut ranges = Vec::with_capacity(words.len());
    for word in words {
        let start = text.len();
        for c in word.text.chars() {
            if !c.is_whitespace() {
                text.push(c);
            } else if !text.is_empty() && !text.ends_with(' ') {
                text.push(' ');
            }
        }
        ranges.push(start..text.len());
    }
    let end = text.trim_end().len();
    text.truncate(end);
    for range in &mut ranges {
        range.start = range.start.min(end);
        range.end = range.end.min(end);
    }
    (text, ranges)
}

/// The filled parts as (visual row, from x, to x). `rows` are the bytes of each row, `x` the
/// position of a byte on the unwrapped line. A word broken across rows fills one row after another.
fn lit_spans(
    rows: &[Range<usize>],
    words: &[Range<usize>],
    fills: &[f32],
    x: impl Fn(usize) -> f32,
) -> Vec<(usize, f32, f32)> {
    let mut lit: Vec<(usize, f32, f32)> = Vec::new();
    for (word, fill) in words.iter().zip(fills) {
        let parts: Vec<(usize, f32, f32)> = rows
            .iter()
            .enumerate()
            .filter_map(|(row, bytes)| {
                let (from, to) = (word.start.max(bytes.start), word.end.min(bytes.end));
                let origin = x(bytes.start);
                (from < to).then(|| (row, x(from) - origin, x(to) - origin))
            })
            .collect();
        let mut left = parts.iter().map(|p| p.2 - p.1).sum::<f32>() * fill;
        for (row, from, to) in parts {
            if left <= 0. {
                break;
            }
            let end = from + (to - from).min(left);
            left -= to - from;
            match lit.last_mut() {
                Some(last) if last.0 == row && from <= last.2 + 0.5 => last.2 = last.2.max(end),
                _ => lit.push((row, from, end)),
            }
        }
    }
    lit
}

/// The active line with word timing.
pub struct Karaoke {
    pub text: SharedString,
    /// Bytes of each word in `text`.
    pub words: Vec<Range<usize>>,
    /// How far each word is filled, 0…1.
    pub fills: Vec<f32>,
}

/// The text twice on top of itself: dim, and lit where the words have been sung. Both are shaped
/// here from the same input, so they cannot differ; the invisible child only gives the box its size.
fn karaoke(line: Karaoke) -> Div {
    let text = line.text.clone();
    let paint = canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_height = window.pixel_snap(
                style
                    .line_height
                    .to_pixels(font_size.into(), window.rem_size()),
            );
            let shape = |color, window: &mut Window| {
                let mut run = style.to_run(line.text.len());
                run.color = color;
                // Half a pixel more than the box, which was rounded to screen pixels.
                let width = bounds.size.width + px(0.5);
                window
                    .text_system()
                    .shape_text(line.text.clone(), font_size, &[run], Some(width), None)
                    .ok()
            };
            let (Some(dim), Some(lit)) = (
                shape(theme::white(0.55), window),
                shape(theme::text(), window),
            ) else {
                return;
            };
            for shaped in &dim {
                let _ = shaped.paint(
                    bounds.origin,
                    line_height,
                    TextAlign::Left,
                    Some(bounds),
                    window,
                    cx,
                );
            }
            // The text of a line has no line breaks, so it is one shaped line.
            let Some(shaped) = lit.first() else {
                return;
            };
            let layout = &shaped.unwrapped_layout;
            let mut rows = Vec::new();
            let mut start = 0;
            for boundary in shaped.wrap_boundaries.iter() {
                let end = layout.runs[boundary.run_ix].glyphs[boundary.glyph_ix].index;
                rows.push(start..end);
                start = end;
            }
            rows.push(start..line.text.len());
            let spans = lit_spans(&rows, &line.words, &line.fills, |index| {
                layout.x_for_index(index) / px(1.)
            });
            for (row, from, to) in spans {
                let origin = point(
                    bounds.origin.x + px(from),
                    bounds.origin.y + line_height * row as f32,
                );
                let mask = ContentMask {
                    bounds: Bounds::new(origin, size(px(to - from), line_height)),
                };
                window.with_content_mask(Some(mask), |window| {
                    let _ = shaped.paint(
                        bounds.origin,
                        line_height,
                        TextAlign::Left,
                        Some(bounds),
                        window,
                        cx,
                    );
                });
            }
        },
    );
    div()
        .relative()
        .w_full()
        .child(div().text_color(theme::white(0.)).child(text))
        .child(paint.absolute().top_0().left_0().size_full())
}

/// What a line shows.
pub enum Content {
    /// A pause in the singing.
    Spacer,
    Text(SharedString),
    Words(Karaoke),
}

/// One synced line. `key` must differ between the lines of all tracks shown by the view, `font` is
/// the font size in design pixels, `seek` runs on a click.
pub fn synced_line(
    key: usize,
    content: Content,
    state: LineState,
    font: f32,
    seek: impl Fn(&mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let interaction = Interaction::new(("lyric-line", key), window, cx);
    let alpha = match state {
        LineState::Active => 1.,
        LineState::Past => 0.35,
        LineState::Upcoming if interaction.hovered => 0.8,
        LineState::Upcoming => 0.6,
    };
    let alpha = transition_to(("lyric-tone", key), alpha, TONE_MS, window, cx);
    let active = state == LineState::Active;
    let row = div().py(u(font * 0.3));
    let (label, body) = match content {
        Content::Spacer => {
            return row.child(
                div()
                    .h(u(font * LINE_HEIGHT))
                    .text_color(theme::white(alpha))
                    .when(active, |this| this.child("♪")),
            );
        }
        Content::Text(text) => (text.clone(), text.into_any_element()),
        Content::Words(line) => (line.text.clone(), karaoke(line).into_any_element()),
    };
    row.child(
        interaction
            .track(div().id(("lyric-line", key)))
            .role(Role::Button)
            .aria_label(label)
            .relative()
            .w_full()
            .text_color(theme::white(alpha))
            .when(!active, |this| this.cursor_pointer())
            .on_click(move |_, _, cx| seek(cx))
            .child(body)
            .children(interaction.ring(4., cx)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str) -> LyricWord {
        LyricWord {
            start_ms: 0,
            end_ms: None,
            text: text.to_owned(),
        }
    }

    #[test]
    fn words_join_into_one_text() {
        let (text, words) = words_text(&[word(" I  "), word("miss "), word("you ")]);
        assert_eq!(text, "I miss you");
        assert_eq!(words, [0..2, 2..7, 7..10]);
    }

    #[test]
    fn the_fill_follows_wrapped_rows() {
        let x = |index: usize| index as f32 * 10.;
        let rows = [0..5, 5..10];
        // One word per row, the first full, the second half.
        assert_eq!(
            lit_spans(&rows, &[0..5, 5..10], &[1., 0.5], x),
            [(0, 0., 50.), (1, 0., 25.)]
        );
        // A word across both rows fills the first one first.
        let long = std::slice::from_ref(&(3..7));
        assert_eq!(lit_spans(&rows, long, &[0.25], x), [(0, 30., 40.)]);
        assert_eq!(
            lit_spans(&rows, long, &[0.75], x),
            [(0, 30., 50.), (1, 0., 10.)]
        );
        // Neighbours become one part.
        assert_eq!(
            lit_spans(&rows, &[0..2, 2..4], &[1., 1.], x),
            [(0, 0., 40.)]
        );
        assert!(lit_spans(&rows, std::slice::from_ref(&(0..5)), &[0.], x).is_empty());
    }

    #[test]
    fn small_differences_are_no_new_layout() {
        assert!(!moved(&[(0., 40.)], &[(0.5, 40.5)]));
        assert!(moved(&[(0., 40.)], &[(0., 80.)]));
        assert!(moved(&[], &[(0., 40.)]));
    }
}
