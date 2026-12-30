//! Following the pointer while a button is held down on something: sliders, scrollbars, curves,
//! and the edges of panels.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Canvas, DispatchPhase, ElementId, Entity, HitboxBehavior, Modifiers, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, canvas, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Start,
    Move,
    End,
}

#[derive(Clone, Copy, Debug)]
pub struct DragEvent {
    pub phase: DragPhase,
    /// In window coordinates.
    pub position: Point<Pixels>,
    /// Where the drag began, in window coordinates.
    pub origin: Point<Pixels>,
    /// The area itself.
    pub bounds: Bounds<Pixels>,
    pub modifiers: Modifiers,
}

impl DragEvent {
    /// Horizontal position inside the area, 0…1.
    pub fn x(&self) -> f32 {
        if self.bounds.size.width <= px(0.) {
            return 0.;
        }
        ((self.position.x - self.bounds.left()) / self.bounds.size.width).clamp(0., 1.)
    }

    /// Vertical position inside the area, 0 (top) … 1 (bottom).
    pub fn y(&self) -> f32 {
        if self.bounds.size.height <= px(0.) {
            return 0.;
        }
        ((self.position.y - self.bounds.top()) / self.bounds.size.height).clamp(0., 1.)
    }
}

/// Origin of the running drag.
struct Dragging(Option<Point<Pixels>>);

/// An area that reports a drag beginning on it, also when the pointer leaves it. Lay it over the
/// control (`.absolute().size_full()` is set) and read [`DragArea::dragging`] for its look.
pub struct DragArea {
    state: Entity<Dragging>,
    pub dragging: bool,
}

impl DragArea {
    pub fn new(id: impl Into<ElementId>, window: &mut Window, cx: &mut App) -> Self {
        let state = window.use_keyed_state((id.into(), "drag"), cx, |_, _| Dragging(None));
        let dragging = state.read(cx).0.is_some();
        Self { state, dragging }
    }

    pub fn element(
        self,
        on_drag: impl Fn(&DragEvent, &mut Window, &mut App) + 'static,
    ) -> Canvas<gpui::Hitbox> {
        let state = self.state;
        let on_drag = Rc::new(on_drag);
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                window.on_mouse_event({
                    let (state, on_drag) = (state.clone(), on_drag.clone());
                    move |event: &MouseDownEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble
                            || event.button != MouseButton::Left
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        state.update(cx, |state, cx| {
                            state.0 = Some(event.position);
                            cx.notify();
                        });
                        let event = DragEvent {
                            phase: DragPhase::Start,
                            position: event.position,
                            origin: event.position,
                            bounds,
                            modifiers: event.modifiers,
                        };
                        on_drag(&event, window, cx);
                    }
                });
                window.on_mouse_event({
                    let (state, on_drag) = (state.clone(), on_drag.clone());
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        let Some(origin) = state.read(cx).0 else {
                            return;
                        };
                        if phase != DispatchPhase::Capture {
                            return;
                        }
                        let event = DragEvent {
                            phase: DragPhase::Move,
                            position: event.position,
                            origin,
                            bounds,
                            modifiers: event.modifiers,
                        };
                        on_drag(&event, window, cx);
                        // Nothing else reacts to the pointer meanwhile (pointer capture).
                        cx.stop_propagation();
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let Some(origin) = state.update(cx, |state, cx| {
                        cx.notify();
                        state.0.take()
                    }) else {
                        return;
                    };
                    let event = DragEvent {
                        phase: DragPhase::End,
                        position: event.position,
                        origin,
                        bounds,
                        modifiers: event.modifiers,
                    };
                    on_drag(&event, window, cx);
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
