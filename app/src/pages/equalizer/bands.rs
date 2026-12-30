//! The table of parametric bands.

use gpui::prelude::*;
use gpui::{App, Entity, Window, div};

use super::curve::SelectedBand;

/// Reads and changes the bands of the settings. `width` is that of the table in design pixels.
pub fn parametric_table(
    _selected: &Entity<SelectedBand>,
    _width: f32,
    _window: &mut Window,
    _cx: &mut App,
) -> impl IntoElement + use<> {
    div()
}
