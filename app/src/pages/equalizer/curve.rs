//! The curve of the equalizer with its draggable bands and the live spectrum.

use gpui::prelude::*;
use gpui::{Context, Entity, Window, div};

use crate::state;

/// The selected parametric band, shared by the curve and the table.
#[derive(Default)]
pub struct SelectedBand(pub Option<usize>);

pub struct EqCurve {
    _selected: Entity<SelectedBand>,
}

impl EqCurve {
    pub fn new(selected: Entity<SelectedBand>, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        cx.observe(&selected, |_, _, cx| cx.notify()).detach();
        Self {
            _selected: selected,
        }
    }
}

impl Render for EqCurve {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
