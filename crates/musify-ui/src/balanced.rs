//! Headings whose lines are about equally long, as with `text-wrap: balance`.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, SharedString, Style, TextAlign, Window, WrappedLine, px, size,
};

/// A text in the inherited style.
pub struct Balanced(SharedString);

pub fn balanced(text: impl Into<SharedString>) -> Balanced {
    Balanced(text.into())
}

type Lines = Rc<RefCell<Vec<WrappedLine>>>;

fn count(lines: &[WrappedLine]) -> usize {
    lines
        .iter()
        .map(|line| 1 + line.wrap_boundaries().len())
        .sum()
}

/// The smallest width (in steps of a pixel) that `fits`; `full` is known to.
fn narrowest(full: f32, fits: impl Fn(f32) -> bool) -> f32 {
    let (mut low, mut high) = (0., full);
    while high - low > 1. {
        let middle = f32::midpoint(low, high);
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

impl Element for Balanced {
    type RequestLayoutState = Lines;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Lines) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let text = self.0.clone();
        let run = style.to_run(text.len());
        let lines = Lines::default();
        let made = lines.clone();
        let layout =
            window.request_measured_layout(Style::default(), move |known, space, window, _| {
                let shape = |wrap: Option<Pixels>| {
                    window
                        .text_system()
                        .shape_text(
                            text.clone(),
                            font_size,
                            std::slice::from_ref(&run),
                            wrap,
                            None,
                        )
                        .map(|lines| lines.into_vec())
                        .unwrap_or_default()
                };
                let width = known.width.or(match space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
                });
                let mut shaped = shape(width);
                let rows = count(&shaped);
                if let Some(width) = width
                    && rows > 1
                {
                    let best = narrowest(width / px(1.), |width| {
                        count(&shape(Some(px(width)))) <= rows
                    });
                    shaped = shape(Some(px(best)));
                }
                let widest = shaped
                    .iter()
                    .map(|line| line.size(line_height).width)
                    .fold(px(0.), Pixels::max);
                made.replace(shaped);
                size(known.width.unwrap_or(widest), line_height * rows as f32)
            });
        (layout, lines)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Lines,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        lines: &mut Lines,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let line_height = window.text_style().line_height_in_pixels(window.rem_size());
        let mut origin = bounds.origin;
        for line in lines.borrow().iter() {
            if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
                log::warn!("cannot draw a heading: {error:#}");
            }
            origin.y += line.size(line_height).height;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_narrowest_width() {
        let width = narrowest(500., |width| width >= 312.4);
        assert!((312.4..=313.4).contains(&width));
        assert_eq!(narrowest(0.5, |_| true), 0.5);
    }
}
