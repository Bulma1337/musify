//! An icon that takes its color from the text around it, also while an ancestor is hovered.

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, LayoutId, Pixels,
    SharedString, Style, TransformationMatrix, Window, radians, size,
};

use crate::icon_names::Icon;
use crate::theme::u;

/// An icon with an edge length of 16 design pixels.
pub fn icon(name: Icon) -> IconElement {
    IconElement {
        name,
        size: 16.,
        stroke: 2.,
        filled: false,
        color: None,
        scale: 1.,
        turn: 0.,
        alpha: 1.,
    }
}

#[derive(Clone, Copy)]
pub struct IconElement {
    name: Icon,
    size: f32,
    stroke: f32,
    filled: bool,
    color: Option<Hsla>,
    scale: f32,
    turn: f32,
    alpha: f32,
}

impl IconElement {
    /// Edge length in design pixels.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Line width in the icon's own 24-pixel grid (default 2).
    pub fn stroke(mut self, width: f32) -> Self {
        self.stroke = width;
        self
    }

    /// Drawn filled (`fill-current`).
    pub fn filled(mut self, filled: bool) -> Self {
        self.filled = filled;
        self
    }

    /// Another color than the text around it.
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// Scales the drawing around its center without changing the layout.
    pub fn scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Turns the drawing clockwise, in full turns.
    pub fn turn(mut self, turns: f32) -> Self {
        self.turn = turns;
        self
    }

    pub fn alpha(mut self, alpha: f32) -> Self {
        self.alpha = alpha;
        self
    }

    fn path(&self) -> SharedString {
        let file = self.name.file();
        match (self.filled, self.stroke == 2.) {
            (false, true) => format!("icons/{file}.svg"),
            (true, true) => format!("icons/{file}.svg?fill"),
            (false, false) => format!("icons/{file}.svg?stroke={}", self.stroke),
            (true, false) => format!("icons/{file}.svg?stroke={}&fill", self.stroke),
        }
        .into()
    }
}

impl Element for IconElement {
    type RequestLayoutState = ();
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
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let edge = u(self.size);
        let style = Style {
            size: size(edge.into(), edge.into()),
            flex_shrink: 0.,
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let color = self.color.unwrap_or_else(|| window.text_style().color);
        let matrix = transform(self.scale, self.turn, bounds, window);
        let painted = window.paint_svg(
            bounds,
            self.path(),
            None,
            matrix,
            color.opacity(self.alpha),
            cx,
        );
        if let Err(error) = painted {
            log::warn!("cannot draw the icon {:?}: {error:#}", self.name);
        }
    }
}

fn transform(
    scale: f32,
    turn: f32,
    bounds: Bounds<Pixels>,
    window: &Window,
) -> TransformationMatrix {
    if scale == 1. && turn == 0. {
        return TransformationMatrix::default();
    }
    let center = bounds.center();
    TransformationMatrix::unit()
        .translate(center.scale(window.scale_factor()))
        .rotate(radians(turn * std::f32::consts::TAU))
        .scale(size(scale, scale))
        .translate(center.scale(-window.scale_factor()))
}
