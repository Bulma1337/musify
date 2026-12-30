//! Long lists and grids inside a scrolling page: only the visible rows exist.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Style, Window, point, px, relative, size,
};

use crate::theme::upx;

/// Number of rows and the height of each, for a given width.
type Measure = Rc<dyn Fn(Pixels, &Window) -> (usize, Pixels)>;

#[derive(Clone)]
enum Heights {
    Same(Measure),
    /// In design pixels.
    Each(Rc<[f32]>),
}
type RenderRow = Box<dyn FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement>;

/// Rows of one height each. `measure` gives their number and height for a width; `render` makes one
/// row, which gets exactly that width and height. Lay it anywhere inside a scrolling area.
pub fn virtual_rows(
    id: impl Into<ElementId>,
    measure: impl Fn(Pixels, &Window) -> (usize, Pixels) + 'static,
    render: impl FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement + 'static,
) -> VirtualRows {
    VirtualRows::new(id.into(), Heights::Same(Rc::new(measure)), render)
}

/// Rows with a height of their own each, in design pixels.
pub fn virtual_list(
    id: impl Into<ElementId>,
    heights: Rc<[f32]>,
    render: impl FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement + 'static,
) -> VirtualRows {
    VirtualRows::new(id.into(), Heights::Each(heights), render)
}

pub struct VirtualRows {
    id: ElementId,
    heights: Heights,
    render: RenderRow,
    overscan: usize,
    rows: Vec<AnyElement>,
}

impl VirtualRows {
    fn new(
        id: ElementId,
        heights: Heights,
        render: impl FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id,
            heights,
            render: Box::new(render),
            overscan: 4,
            rows: Vec::new(),
        }
    }

    /// Rows made beyond both edges of the visible part (default 4).
    pub fn overscan(mut self, rows: usize) -> Self {
        self.overscan = rows;
        self
    }
}

/// The rows that touch the visible part.
fn visible(
    count: usize,
    height: Pixels,
    top: Pixels,
    mask: Range<Pixels>,
    overscan: usize,
) -> Range<usize> {
    if height <= px(0.) || mask.end <= mask.start {
        return 0..0;
    }
    let first = ((mask.start - top) / height).floor().max(0.) as usize;
    let last = ((mask.end - top) / height).ceil().max(0.) as usize;
    let first = first.saturating_sub(overscan).min(count);
    first..(last + overscan).min(count)
}

/// The rows that touch the visible part, with their distance from the top.
fn visible_each(
    heights: &[f32],
    mask: Range<f32>,
    overscan: usize,
) -> impl Iterator<Item = (usize, f32)> + use<> {
    let mut rows = Vec::new();
    let mut top = 0.;
    // The last rows above the visible part.
    let mut before = std::collections::VecDeque::with_capacity(overscan + 1);
    let mut after = 0;
    if mask.end > mask.start {
        for (row, height) in heights.iter().enumerate() {
            if top + height <= mask.start {
                before.push_back((row, top));
                if before.len() > overscan {
                    before.pop_front();
                }
            } else if top < mask.end {
                rows.extend(before.drain(..));
                rows.push((row, top));
            } else if after < overscan {
                after += 1;
                rows.extend(before.drain(..));
                rows.push((row, top));
            } else {
                break;
            }
            top += height;
        }
    }
    rows.into_iter()
}

impl Element for VirtualRows {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(relative(1.).into(), gpui::Length::Auto),
            flex_shrink: 0.,
            ..Style::default()
        };
        let heights = self.heights.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                _ => px(0.),
            });
            let height = match &heights {
                Heights::Same(measure) => {
                    let (count, height) = measure(width, window);
                    height * count as f32
                }
                Heights::Each(heights) => upx(heights.iter().sum(), window),
            };
            size(width, height)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let width = bounds.size.width;
        let mask = window.content_mask().bounds;
        let mask = mask.top()..mask.bottom();
        // Row, distance from the top, height.
        let shown: Vec<(usize, Pixels, Pixels)> = match &self.heights {
            Heights::Same(measure) => {
                let (count, height) = measure(width, window);
                visible(count, height, bounds.top(), mask, self.overscan)
                    .map(|row| (row, height * row as f32, height))
                    .collect()
            }
            Heights::Each(heights) => {
                let unit = upx(1., window) / px(1.);
                let from = (mask.start - bounds.top()) / px(1.) / unit;
                let to = (mask.end - bounds.top()) / px(1.) / unit;
                visible_each(heights, from..to, self.overscan)
                    .map(|(row, top)| (row, px(top * unit), px(heights[row] * unit)))
                    .collect()
            }
        };
        for (row, top, height) in shown {
            let mut element = (self.render)(row, width, window, cx);
            let space = size(
                AvailableSpace::Definite(width),
                AvailableSpace::Definite(height),
            );
            element.prepaint_as_root(bounds.origin + point(px(0.), top), space, window, cx);
            self.rows.push(element);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        for row in &mut self.rows {
            row.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_visible_rows_of_different_heights() {
        let heights = [48., 56., 56., 48., 56., 56.];
        let rows = |from: f32, to: f32, overscan: usize| {
            visible_each(&heights, from..to, overscan).collect::<Vec<_>>()
        };
        assert_eq!(rows(0., 50., 0), [(0, 0.), (1, 48.)]);
        assert_eq!(rows(170., 200., 0), [(3, 160.)]);
        assert_eq!(rows(170., 200., 1), [(2, 104.), (3, 160.), (4, 208.)]);
        assert_eq!(rows(170., 170., 1), []);
        assert_eq!(rows(9000., 9100., 2), []);
        assert_eq!(rows(-500., 9000., 2).len(), 6);
    }

    #[test]
    fn only_the_visible_rows() {
        let rows =
            |top: f32, from: f32, to: f32| visible(1000, px(56.), px(top), px(from)..px(to), 2);
        assert_eq!(rows(0., 0., 560.), 0..12);
        // Scrolled down by 100 rows.
        assert_eq!(rows(-5600., 0., 560.), 98..112);
        // The list begins far below, and ends far above.
        assert_eq!(rows(5000., 0., 560.), 0..2);
        assert_eq!(rows(-90000., 0., 560.).len(), 0);
        assert_eq!(visible(5, px(56.), px(0.), px(0.)..px(9999.), 2), 0..5);
        assert_eq!(visible(5, px(56.), px(0.), px(10.)..px(10.), 2), 0..0);
    }
}
