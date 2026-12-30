//! A text with links in it, for example the artists below a title. It wraps and ends with "…" like
//! any other text, which separate elements could not.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, CursorStyle, DispatchPhase, ElementId, Entity, HighlightStyle, HitboxBehavior,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, StyledText, UnderlineStyle, Window,
    canvas, div, px,
};

use crate::theme;

type Open = Rc<dyn Fn(&mut Window, &mut App)>;

/// Style it through the element around it. The link under the pointer is underlined and bright.
#[derive(IntoElement)]
pub struct Links {
    id: ElementId,
    text: String,
    links: Vec<(Range<usize>, Open)>,
}

impl Links {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            text: String::new(),
            links: Vec::new(),
        }
    }

    pub fn text(mut self, text: &str) -> Self {
        self.text.push_str(text);
        self
    }

    pub fn link(mut self, text: &str, open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        let start = self.text.len();
        self.text.push_str(text);
        self.links.push((start..self.text.len(), Rc::new(open)));
        self
    }

    /// Text that is a link only if there is something to open.
    pub fn maybe_link(
        self,
        text: &str,
        open: Option<impl Fn(&mut Window, &mut App) + 'static>,
    ) -> Self {
        match open {
            Some(open) => self.link(text, open),
            None => self.text(text),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn into_text(self) -> String {
        self.text
    }
}

#[derive(Default)]
struct State {
    hovered: Option<usize>,
    pressed: Cell<Option<usize>>,
}

impl RenderOnce for Links {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state: Entity<State> = window.use_keyed_state(self.id, cx, |_, _| State::default());
        let hovered = state.read(cx).hovered;
        let links = Rc::new(self.links);
        let highlight = hovered
            .and_then(|index| links.get(index))
            .map(|(range, _)| {
                let style = HighlightStyle {
                    color: Some(theme::text()),
                    underline: Some(UnderlineStyle {
                        thickness: px(1.),
                        ..UnderlineStyle::default()
                    }),
                    ..HighlightStyle::default()
                };
                (range.clone(), style)
            });
        let text = StyledText::new(self.text).with_highlights(highlight);
        let layout = text.layout().clone();
        let overlay = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let at = {
                    let (links, hitbox) = (links.clone(), hitbox.clone());
                    move |position, window: &Window| {
                        if !hitbox.is_hovered(window) {
                            return None;
                        }
                        let index = layout.index_for_position(position).ok()?;
                        links.iter().position(|(range, _)| range.contains(&index))
                    }
                };
                if at(window.mouse_position(), window).is_some() {
                    window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                }
                window.on_mouse_event({
                    let (state, at) = (state.clone(), at.clone());
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let now = at(event.position, window);
                        if state.read(cx).hovered != now {
                            state.update(cx, |state, cx| {
                                state.hovered = now;
                                cx.notify();
                            });
                        }
                    }
                });
                window.on_mouse_event({
                    let (state, at) = (state.clone(), at.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            let pressed = at(event.position, window);
                            state.read(cx).pressed.set(pressed);
                        }
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
                        return;
                    }
                    let Some(pressed) = state.read(cx).pressed.take() else {
                        return;
                    };
                    // What is around the link (a card, a row) is not clicked.
                    cx.stop_propagation();
                    if at(event.position, window) == Some(pressed) {
                        (links[pressed].1)(window, cx);
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div().relative().min_w_0().child(text).child(overlay)
    }
}
