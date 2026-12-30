//! The moving patterns behind the Recap.

use gpui::prelude::*;
use gpui::{App, Window, div};

/// The pattern of a year, `width` × `height` design pixels; without movement when `still`. Fills
/// its (`relative`) parent.
pub fn pattern_background(
    _year: i32,
    _width: f32,
    _height: f32,
    _still: bool,
    _window: &mut Window,
    _cx: &mut App,
) -> impl IntoElement + use<> {
    div()
}
