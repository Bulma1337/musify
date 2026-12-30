//! Long lists and grids inside a scrolling page: only the visible rows exist.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, Style, Window, point, px, relative, size,
};

/// Number of rows and the height of each, for a given width.
type Measure = Rc<dyn Fn(Pixels, &Window) -> (usize, Pixels)>;
type RenderRow = Box<dyn FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement>;

/// Rows of one height each. `measure` gives their number and height for a width; `render` makes one
/// row, which gets exactly that width and height. Lay it anywhere inside a scrolling area.
pub fn virtual_rows(
    id: impl Into<ElementId>,
    measure: impl Fn(Pixels, &Window) -> (usize, Pixels) + 'static,
    render: impl FnMut(usize, Pixels, &mut Window, &mut App) -> AnyElement + 'static,
) -> VirtualRows {
    VirtualRows {
        id: id.into(),
        measure: Rc::new(measure),
        render: Box::new(render),
        overscan: 4,
        rows: Vec::new(),
    }
}

pub struct VirtualRows {
    id: ElementId,
    measure: Measure,
    render: RenderRow,
    overscan: usize,
    rows: Vec<AnyElement>,
}

impl VirtualRows {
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
        let measure = self.measure.clone();
        let layout = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                _ => px(0.),
            });
            let (count, height) = measure(width, window);
            size(width, height * count as f32)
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
        let (count, height) = (self.measure)(width, window);
        let mask = window.content_mask().bounds;
        let range = visible(
            count,
            height,
            bounds.top(),
            mask.top()..mask.bottom(),
            self.overscan,
        );
        let space = size(
            AvailableSpace::Definite(width),
            AvailableSpace::Definite(height),
        );
        for row in range {
            let mut element = (self.render)(row, width, window, cx);
            let origin = bounds.origin + point(px(0.), height * row as f32);
            element.prepaint_as_root(origin, space, window, cx);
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
