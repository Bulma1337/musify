//! A small field for a number.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, ElementId, Entity, ScrollEvent, SharedString, Window, div, px};
use gpui_component::input::{Input, MoveDown, MoveUp};
use musify_core::equalizer::geometry::format_number;
use musify_ui::*;

use super::decimal;

type Commit = Rc<dyn Fn(f64, &mut Window, &mut App)>;

/// Gets the new value.
type OnCommit = Box<dyn Fn(f64, &mut Window, &mut App)>;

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
    pub on_commit: OnCommit,
}

/// What a field keeps between frames.
struct Field {
    input: Entity<InputState>,
    value: f64,
    min: f64,
    max: f64,
    step: f64,
    digits: usize,
    /// The user typed something: it stays as typed until the field is left.
    draft: bool,
    commit: Commit,
}

/// A typed text as a number; a decimal comma counts.
fn parse(text: &str) -> Option<f64> {
    text.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// The next value of the grid `min + n * step` above (`direction` 1) or below (-1).
fn stepped(value: f64, direction: f64, min: f64, max: f64, step: f64) -> f64 {
    let at = (value - min) / step;
    let next = if direction > 0. {
        (at + 1e-6).floor() + 1.
    } else {
        (at - 1e-6).ceil() - 1.
    };
    (((min + next * step) * 1e6).round() / 1e6).clamp(min, max)
}

impl Field {
    fn shown(&self, value: f64) -> String {
        format_number(value, 0, self.digits, decimal())
    }

    fn show(&mut self, value: f64, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.shown(value);
        self.input.update(cx, |input, cx| {
            if input.value().as_ref() != text.as_str() {
                input.set_value(text, window, cx);
            }
        });
    }

    fn typed(&self, cx: &App) -> Option<f64> {
        parse(&self.input.read(cx).value())
    }

    /// Takes over the draft, clamped, and shows the value again.
    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.draft {
            return;
        }
        self.draft = false;
        if let Some(value) = self.typed(cx) {
            (self.commit.clone())(value.clamp(self.min, self.max), window, cx);
        }
        cx.notify();
    }

    fn step_by(&mut self, direction: f64, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.typed(cx).unwrap_or(self.value);
        let next = stepped(from, direction, self.min, self.max, self.step);
        self.draft = true;
        self.value = next;
        self.show(next, window, cx);
        (self.commit.clone())(next, window, cx);
    }

    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.draft = true;
                // Valid values apply while typing; the rest waits for the end.
                if let Some(value) = self.typed(cx)
                    && (self.min..=self.max).contains(&value)
                {
                    (self.commit.clone())(value, window, cx);
                }
            }
            InputEvent::Blur => self.finish(window, cx),
            InputEvent::PressEnter { .. } => {
                self.finish(window, cx);
                window.blur(cx);
            }
            InputEvent::Focus => cx.notify(),
        }
    }
}

impl RenderOnce for NumberField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let commit: Commit = Rc::from(self.on_commit);
        let (value, min, max, step, digits) =
            (self.value, self.min, self.max, self.step, self.digits);
        let first = commit.clone();
        let key = (self.id.clone(), "number");
        let field = window.use_keyed_state(key, cx, move |window, cx: &mut Context<Field>| {
            let input = text_input(format_number(value, 0, digits, decimal()), "", window, cx);
            cx.subscribe_in(&input, window, Field::on_input).detach();
            Field {
                input,
                value,
                min,
                max,
                step,
                digits,
                draft: false,
                commit: first,
            }
        });
        let input = field.update(cx, |field, cx| {
            (field.value, field.min, field.max) = (value, min, max);
            (field.step, field.digits, field.commit) = (step, digits, commit);
            if !field.draft {
                field.show(value, window, cx);
            }
            field.input.clone()
        });
        let focused = input
            .read(cx)
            .presentation()
            .focus_handle()
            .is_focused(window);
        let disabled = self.disabled;

        let (up, down) = (field.clone(), field.clone());
        let (escape, wheel) = (field.clone(), field);
        div()
            .id(self.id)
            .aria_label(self.label)
            .flex()
            .items_center()
            .h(u(32.))
            .w_full()
            .min_w_0()
            .px(u(8.))
            .rounded(u(6.))
            .border_1()
            .border_color(if focused {
                theme::text()
            } else {
                theme::muted()
            })
            .bg(theme::surface())
            .when(disabled, |this| this.opacity(0.4))
            .when(!disabled && !focused, |this| {
                this.hover(|style| style.border_color(theme::subdued()))
            })
            .capture_action(move |_: &MoveUp, window, cx| {
                cx.stop_propagation();
                up.update(cx, |field, cx| field.step_by(1., window, cx));
            })
            .capture_action(move |_: &MoveDown, window, cx| {
                cx.stop_propagation();
                down.update(cx, |field, cx| field.step_by(-1., window, cx));
            })
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    // The draft is dropped; what applied while typing stays.
                    escape.update(cx, |field, cx| {
                        field.draft = false;
                        cx.notify();
                    });
                    window.blur(cx);
                }
            })
            .when(focused && !disabled, |this| {
                this.on_scroll(move |event: &ScrollEvent, window, cx| {
                    let moved = event.delta.pixel_delta(px(20.)).y;
                    if moved != px(0.) {
                        cx.stop_propagation();
                        let direction = if moved > px(0.) { 1. } else { -1. };
                        wheel.update(cx, |field, cx| field.step_by(direction, window, cx));
                    }
                })
            })
            .child(
                Input::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .focus_bordered(false)
                    .disabled(disabled)
                    .p(px(0.))
                    .w_full()
                    .h(u(20.))
                    .text_size(u(14.))
                    .text_right(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decimal_comma_counts() {
        assert_eq!(parse(" 1,5 "), Some(1.5));
        assert_eq!(parse("-3.25"), Some(-3.25));
        assert_eq!(parse(""), None);
        assert_eq!(parse("1,2,3"), None);
        assert_eq!(parse("inf"), None);
    }

    #[test]
    fn steps_follow_the_grid() {
        assert_eq!(stepped(1000., 1., 20., 20_000., 1.), 1001.);
        assert_eq!(stepped(0.7, 1., 0.1, 50., 0.1), 0.8);
        assert_eq!(stepped(1.3, 1., -24., 24., 0.5), 1.5);
        assert_eq!(stepped(1.3, -1., -24., 24., 0.5), 1.);
        assert_eq!(stepped(24., 1., -24., 24., 0.5), 24.);
    }
}
