//! The graphic equalizer: a slider for each band.

use gpui::prelude::*;
use gpui::{App, Window, div};

/// Reads and changes the 10 or 31 bands of the settings. `width` in design pixels.
pub fn graphic_sliders(
    _width: f32,
    _window: &mut Window,
    _cx: &mut App,
) -> impl IntoElement + use<> {
    div()
}
