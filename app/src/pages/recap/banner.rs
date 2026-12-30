//! Ways to the Recap: the banner of the home page and the tiles on the statistics page.

use gpui::prelude::*;
use gpui::{AnyElement, App, Window, div};

/// Points to this year's Recap in December. `width` in design pixels.
pub fn recap_banner(_width: f32, _window: &mut Window, _cx: &mut App) -> Option<AnyElement> {
    None
}

/// The tile of a year, `width` design pixels wide (4:3).
pub fn recap_year_card(_year: i32, _width: f32, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}
