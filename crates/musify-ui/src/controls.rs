//! Slider, switch, choice pills and the spinner.

use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ElementId, Hsla, KeyDownEvent, PathBuilder, Role, SharedString,
    StyleRefinement, Window, canvas, div, fill, point, relative, size,
};

use crate::drag::{DragArea, DragPhase};
use crate::icon::icon;
use crate::icon_names::Icon;
use crate::motion::{Interaction, QUICK, transition, transition_to};
use crate::text::TypeExt as _;
use crate::theme::{self, ThemeExt as _, mix, shadow_sm, u};

type ValueHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;
type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Small circular loading indicator in the color of the text around it.
#[derive(IntoElement)]
pub struct Spinner {
    size: f32,
}

impl Spinner {
    /// Edge length in design pixels.
    pub fn new(size: f32) -> Self {
        Self { size }
    }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // All spinners turn together, one turn per second.
        static START: OnceLock<Instant> = OnceLock::new();
        let turn = if cx.reduce_motion() {
            0.
        } else {
            window.request_animation_frame();
            START
                .get_or_init(Instant::now)
                .elapsed()
                .as_secs_f32()
                .fract()
        };
        div()
            .relative()
            .flex_none()
            .size(u(self.size))
            .child(icon(Icon::SpinnerRing).size(self.size).alpha(0.2))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .child(icon(Icon::SpinnerArc).size(self.size).turn(turn)),
            )
    }
}

/// Ring that fills up with a progress of 0…1, with a small stop square inside. In the accent color.
#[derive(IntoElement)]
pub struct ProgressRing {
    id: ElementId,
    progress: f32,
    size: f32,
}

impl ProgressRing {
    pub fn new(id: impl Into<ElementId>, progress: f32, size: f32) -> Self {
        Self {
            id: id.into(),
            progress,
            size,
        }
    }
}

impl RenderOnce for ProgressRing {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let target = self.progress.clamp(0.04, 1.);
        let shown = transition_to((self.id, "progress"), target, 300, window, cx);
        let color = cx.accent().base;
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                // Drawn on a field of 24 × 24.
                let unit = bounds.size.width / 24.;
                let center = bounds.center();
                let ring = |share: f32, color: Hsla, window: &mut Window| {
                    let mut path = PathBuilder::stroke(unit * 2.5);
                    let steps = (share * 64.).ceil().max(1.) as usize;
                    for step in 0..=steps {
                        let turn = share * step as f32 / steps as f32;
                        let (sin, cos) = (turn * TAU).sin_cos();
                        let at = center + point(unit * 10. * sin, unit * -10. * cos);
                        if step == 0 {
                            path.move_to(at);
                        } else {
                            path.line_to(at);
                        }
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                };
                ring(1., color.opacity(0.25), window);
                ring(shown, color, window);
                for turn in [0., shown] {
                    let (sin, cos) = (turn * TAU).sin_cos();
                    let at = center + point(unit * 10. * sin, unit * -10. * cos);
                    let cap = Bounds::centered_at(at, size(unit * 2.5, unit * 2.5));
                    window.paint_quad(fill(cap, color).corner_radii(unit * 1.25));
                }
                let stop = Bounds::centered_at(center, size(unit * 6., unit * 6.));
                window.paint_quad(fill(stop, color).corner_radii(unit));
            },
        )
        .flex_none()
        .size(u(self.size))
    }
}

/// Direction of an arrow key: 1 for right and up, -1 for left and down.
pub fn arrow_step(event: &KeyDownEvent) -> f32 {
    match event.keystroke.key.as_str() {
        "right" | "up" => 1.,
        "left" | "down" => -1.,
        _ => 0.,
    }
}

/// Thin horizontal slider, 0…1. While dragging it shows the pointer's position; `on_change` runs all
/// the time, `on_commit` once at the end (for example to seek only then).
#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    label: SharedString,
    value: f32,
    step: f32,
    value_text: Option<SharedString>,
    disabled: bool,
    style: StyleRefinement,
    on_change: Option<ValueHandler>,
    on_commit: Option<ValueHandler>,
}

impl Slider {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, value: f32) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
            step: 0.01,
            value_text: None,
            disabled: false,
            style: StyleRefinement::default(),
            on_change: None,
            on_commit: None,
        }
    }
    /// Step of the arrow keys (default 0.01; five times that with Shift).
    pub fn step(mut self, step: f32) -> Self {
        self.step = step;
        self
    }
    /// Text for screen readers, for example "1:23 von 3:45".
    pub fn value_text(mut self, text: impl Into<SharedString>) -> Self {
        self.value_text = Some(text.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, on: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on));
        self
    }
    pub fn on_commit(mut self, on: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_commit = Some(Rc::new(on));
        self
    }
}

impl Styled for Slider {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let drag = DragArea::new(self.id.clone(), window, cx);
        // What the pointer points at; the value from outside may lag behind.
        let held = window.use_keyed_state((self.id.clone(), "held"), cx, |_, _| 0f32);
        let shown = if drag.dragging {
            *held.read(cx)
        } else {
            self.value
        };
        let shown = if shown.is_finite() {
            shown.clamp(0., 1.)
        } else {
            0.
        };
        let lit = if drag.dragging { 1. } else { state.hover };
        let thumb = drag.dragging || state.hovered || state.focused;

        let bar = div()
            .relative()
            .w_full()
            .h(u(4.))
            .rounded_full()
            .overflow_hidden()
            .bg(theme::white(0.3))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(relative(shown))
                    .rounded_full()
                    .bg(cx.accent().fill_bright(50., 1., 1. + 0.1 * lit)),
            );
        let (change, commit) = (self.on_change, self.on_commit);
        let base = div()
            .id(self.id)
            .relative()
            .flex()
            .items_center()
            .h(u(16.))
            .child(bar);
        let mut slider = if self.disabled {
            base.opacity(0.5)
        } else {
            let (on_change, on_commit) = (change.clone(), commit.clone());
            state
                .track(base)
                .cursor_pointer()
                .on_key_down(move |event, window, cx| {
                    let direction = arrow_step(event);
                    if direction == 0. {
                        return;
                    }
                    cx.stop_propagation();
                    let factor = if event.keystroke.modifiers.shift {
                        5.
                    } else {
                        1.
                    };
                    let value = (self.value + direction * self.step * factor).clamp(0., 1.);
                    for on in [&on_change, &on_commit].into_iter().flatten() {
                        on(value, window, cx);
                    }
                })
                .child(drag.element(move |event, window, cx| {
                    let value = event.x();
                    held.update(cx, |held, cx| {
                        *held = value;
                        cx.notify();
                    });
                    let on = if event.phase == DragPhase::End {
                        &commit
                    } else {
                        &change
                    };
                    if let Some(on) = on {
                        on(value, window, cx);
                    }
                }))
                .when(thumb, |this| {
                    this.child(
                        div()
                            .absolute()
                            .top(u(2.))
                            .left(relative(shown))
                            .ml(u(-6.))
                            .size(u(12.))
                            .rounded_full()
                            .bg(theme::text())
                            .shadow(shadow_sm()),
                    )
                })
        };
        slider.style().refine(&self.style);
        slider
            .role(Role::Slider)
            .aria_label(self.label)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(f64::from(self.value * 100.).round())
            .when_some(self.value_text, |this, text| this.aria_value(text))
    }
}

type FormatValue = Rc<dyn Fn(f32) -> SharedString>;

/// [`Slider`] with real units and the value beside it. Double-click sets the default.
#[derive(IntoElement)]
pub struct RangeSlider {
    id: ElementId,
    label: SharedString,
    value: f32,
    min: f32,
    max: f32,
    step: f32,
    default: Option<f32>,
    disabled: bool,
    format: FormatValue,
    on_change: Option<ValueHandler>,
}

impl RangeSlider {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: f32,
        range: std::ops::RangeInclusive<f32>,
        step: f32,
        format: impl Fn(f32) -> SharedString + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
            min: *range.start(),
            max: *range.end(),
            step,
            default: None,
            disabled: false,
            format: Rc::new(format),
            on_change: None,
        }
    }
    pub fn default_value(mut self, value: f32) -> Self {
        self.default = Some(value);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, on: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on));
        self
    }
}

/// The nearest multiple of `step`, inside the range.
fn snap(value: f32, step: f32, min: f32, max: f32) -> f32 {
    let snapped = (f64::from(value) / f64::from(step)).round() * f64::from(step);
    (((snapped * 1e6).round() / 1e6) as f32).clamp(min, max)
}

impl RenderOnce for RangeSlider {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (min, max, step) = (self.min, self.max, self.step);
        let span = max - min;
        let text = (self.format)(self.value);
        let change = self.on_change.filter(|_| !self.disabled);
        let reset = change.clone().zip(self.default);
        div()
            .id((self.id.clone(), "range"))
            .flex()
            .items_center()
            .gap(u(12.))
            .when_some(reset, |this, (on_change, default)| {
                this.on_click(move |event, window, cx| {
                    if event.click_count() == 2 {
                        on_change(default, window, cx);
                    }
                })
            })
            .child(
                Slider::new(self.id, self.label, (self.value - min) / span)
                    .flex_1()
                    .step(step / span)
                    .disabled(self.disabled)
                    .value_text(text.clone())
                    .when_some(change, |this, on_change| {
                        this.on_change(move |value, window, cx| {
                            on_change(snap(min + value * span, step, min, max), window, cx);
                        })
                    }),
            )
            .child(
                div()
                    .w(u(80.))
                    .flex_none()
                    .text_right()
                    .type_sm()
                    .text_color(theme::subdued())
                    .when(self.disabled, |this| this.opacity(0.5))
                    .child(text),
            )
    }
}

/// On/off switch, in the accent color when on.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    label: SharedString,
    on: bool,
    disabled: bool,
    on_change: Option<ToggleHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            on,
            disabled: false,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, on: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let moved = transition((self.id.clone(), "on"), self.on, QUICK, window, cx);
        let base = div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(self.label)
            .aria_toggled(if self.on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .relative()
            .flex_none()
            .w(u(40.))
            .h(u(24.))
            .rounded_full();
        let track = if self.disabled {
            // Grey and still, so it never reads as "on".
            base.cursor_not_allowed().bg(theme::muted().opacity(0.5))
        } else {
            let on = self.on;
            let base = state.track(base).cursor_pointer();
            let base = if on {
                base.bg(cx.accent().fill_bright(40., 24., 1. + 0.1 * state.hover))
            } else {
                base.bg(mix(theme::muted(), theme::subdued(), state.hover))
            };
            base.when_some(self.on_change, |this, on_change| {
                this.on_click(move |_, window, cx| on_change(!on, window, cx))
            })
        };
        track.children(state.ring(12., cx)).child(
            div()
                .absolute()
                .top(u(4.))
                .left(u(4. + 16. * moved))
                .size(u(16.))
                .rounded_full()
                .shadow(shadow_sm())
                .bg(if self.disabled {
                    theme::subdued()
                } else {
                    theme::text()
                }),
        )
    }
}

/// One of the pills of [`Segmented`].
pub struct Choice<T> {
    pub value: T,
    pub label: SharedString,
    /// Small element in front of the label, for example a color swatch.
    pub icon: Option<AnyElement>,
}

impl<T> Choice<T> {
    pub fn new(value: T, label: impl Into<SharedString>) -> Self {
        Self {
            value,
            label: label.into(),
            icon: None,
        }
    }
    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }
}

type ChoiceHandler<T> = Rc<dyn Fn(&T, &mut Window, &mut App)>;

/// Radio group drawn as a row of pills; the arrow keys move the choice.
#[derive(IntoElement)]
pub struct Segmented<T: Clone + PartialEq + 'static> {
    id: ElementId,
    label: SharedString,
    value: T,
    choices: Vec<Choice<T>>,
    disabled: bool,
    on_change: Option<ChoiceHandler<T>>,
}

impl<T: Clone + PartialEq + 'static> Segmented<T> {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        value: T,
        choices: Vec<Choice<T>>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
            choices,
            disabled: false,
            on_change: None,
        }
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_change(mut self, on: impl Fn(&T, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(on));
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for Segmented<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let values: Rc<[T]> = self
            .choices
            .iter()
            .map(|choice| choice.value.clone())
            .collect();
        let selected = values.iter().position(|value| *value == self.value);
        let group = Interaction::new(self.id.clone(), window, cx);
        let on_change = self.on_change.filter(|_| !self.disabled);
        let pills: Vec<_> = self
            .choices
            .into_iter()
            .enumerate()
            .map(|(i, choice)| {
                let id: ElementId = (self.id.clone(), i.to_string()).into();
                let state = Interaction::new(id.clone(), window, cx);
                let on = Some(i) == selected;
                let chosen = transition((id.clone(), "on"), on, QUICK, window, cx);
                let (fill, color) = if self.disabled && on {
                    (theme::muted(), theme::text())
                } else {
                    let rest = mix(theme::subdued(), theme::text(), state.hover);
                    (
                        mix(theme::surface(), theme::text(), chosen),
                        mix(rest, theme::black(1.), chosen),
                    )
                };
                let pill = div().id(id);
                let pill = if self.disabled {
                    pill
                } else {
                    state.track_pointer(pill).cursor_pointer()
                };
                pill.role(Role::RadioButton)
                    .aria_label(choice.label.clone())
                    .relative()
                    .flex()
                    .items_center()
                    .h(u(36.))
                    .gap(u(8.))
                    .px(u(16.))
                    .rounded_full()
                    .bg(fill)
                    .text_color(color)
                    .type_sm()
                    .bold()
                    .whitespace_nowrap()
                    .children(if on { group.ring(18., cx) } else { None })
                    .children(choice.icon)
                    .child(choice.label)
                    .when_some(on_change.clone(), |this, on_change| {
                        let value = choice.value;
                        this.on_click(move |_, window, cx| on_change(&value, window, cx))
                    })
            })
            .collect();
        let row = div().id(self.id);
        let row = if self.disabled {
            row.cursor_not_allowed().opacity(0.5)
        } else {
            group.track(row)
        };
        row.role(Role::RadioGroup)
            .aria_label(self.label)
            .flex()
            .flex_wrap()
            .gap(u(6.))
            .when_some(on_change, |this, on_change| {
                this.on_key_down(move |event, window, cx| {
                    let step = match event.keystroke.key.as_str() {
                        "right" | "down" => 1,
                        "left" | "up" => values.len() - 1,
                        _ => return,
                    };
                    cx.stop_propagation();
                    let next = (selected.unwrap_or(0) + step) % values.len();
                    on_change(&values[next], window, cx);
                })
            })
            .children(pills)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_snap_to_the_step() {
        assert_eq!(snap(2.26, 0.5, -12., 12.), 2.5);
        assert_eq!(snap(0.1 + 0.2, 0.1, 0., 1.), 0.3);
        assert_eq!(snap(13., 0.5, -12., 12.), 12.);
    }
}
