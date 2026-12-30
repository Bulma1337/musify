//! A small field for a number.

use gpui::prelude::*;
use gpui::{App, ElementId, SharedString, Window, div};

/// Shows a number and takes a new one: typed (Enter or leaving the field), with the arrow keys or
/// the wheel.
#[derive(IntoElement)]
pub struct NumberField {
    pub id: ElementId,
    pub label: SharedString,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
    /// Decimal places.
    pub digits: usize,
    pub disabled: bool,
    pub on_commit: Box<dyn Fn(f64, &mut Window, &mut App)>,
}

impl RenderOnce for NumberField {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
    }
}
