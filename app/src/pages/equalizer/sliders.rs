//! The graphic equalizer: a slider for each band.

use gpui::prelude::*;
use gpui::{App, Div, ElementId, Entity, Role, SharedString, Stateful, Window, div, relative};
use musify_audio::api::{EqMode, GraphicBands};
use musify_core::equalizer::SLIDER_RANGE_DB;
use musify_core::equalizer::actions::set_graphic_gain;
use musify_core::equalizer::geometry::{format_db, format_frequency, format_frequency_short};
use musify_core::i18n::t;
use musify_ui::*;

use super::decimal;
use crate::state::AppState as _;
use crate::state::actions::change_equalizer;

const STEP_DB: f64 = 0.5;
const PAGE_DB: f64 = 3.0;
const TRACK_HEIGHT: f32 = 192.;
const THUMB: f32 = 14.;

/// On the 0.5 dB grid and inside the range of the sliders.
fn snap(db: f64) -> f64 {
    ((db / STEP_DB).round() * STEP_DB).clamp(-SLIDER_RANGE_DB, SLIDER_RANGE_DB)
}

/// The value at a height of the track, 0 = top … 1 = bottom.
fn db_at(y: f64) -> f64 {
    snap(SLIDER_RANGE_DB - y * 2. * SLIDER_RANGE_DB)
}

/// What a key makes of `value`; `None` for keys that are not the slider's.
fn key_value(key: &str, shift: bool, value: f64) -> Option<f64> {
    let step = if shift { 4. * STEP_DB } else { STEP_DB };
    let next = match key {
        "up" | "right" => value + step,
        "down" | "left" => value - step,
        "pageup" => value + PAGE_DB,
        "pagedown" => value - PAGE_DB,
        "home" => SLIDER_RANGE_DB,
        "end" => -SLIDER_RANGE_DB,
        "0" | "delete" | "backspace" => 0.,
        _ => return None,
    };
    Some(snap(next))
}

fn gain(index: usize, cx: &App) -> f64 {
    match &cx.settings().dsp.eq.mode {
        EqMode::Graphic { gains_db, .. } => gains_db.get(index).copied().unwrap_or(0.),
        EqMode::Parametric { .. } => 0.,
    }
}

/// Saves only real changes: a drag reports every move of the pointer.
fn set_gain(index: usize, db: f64, cx: &mut App) {
    if gain(index, cx) != db {
        change_equalizer(cx, |settings, _| set_graphic_gain(settings, index, db));
    }
}

fn set_active(active: &Entity<usize>, index: usize, cx: &mut App) {
    active.update(cx, |active, cx| {
        if *active != index {
            *active = index;
            cx.notify();
        }
    });
}

/// What all sliders of a layout share.
struct Layout {
    compact: bool,
    dimmed: bool,
    decimal: char,
    /// The last touched band, for the readout of the 31-band layout.
    active: Entity<usize>,
}

/// One band: ±12 dB in 0.5 dB steps, double click resets, fully usable with the keyboard.
fn slider(
    index: usize,
    frequency: f64,
    value: f64,
    layout: &Layout,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let name = if layout.compact {
        "eq-band-31"
    } else {
        "eq-band-10"
    };
    let id: ElementId = (name, index).into();
    let state = Interaction::new(id.clone(), window, cx);
    let drag = DragArea::new(id.clone(), window, cx);
    if state.focused {
        set_active(&layout.active, index, cx);
    }
    let dragging = drag.dragging;
    let label = SharedString::from(format_frequency(frequency, layout.decimal));
    let text = format_db(value, 1, layout.decimal);

    // 0 dB sits in the middle of the track; the bar grows from there.
    let share = ((value.clamp(-SLIDER_RANGE_DB, SLIDER_RANGE_DB) + SLIDER_RANGE_DB)
        / (2. * SLIDER_RANGE_DB)) as f32;
    let scale = if dragging || state.focused {
        1.25
    } else {
        1. + 0.1 * state.hover
    };
    let thumb = THUMB * scale;
    let track = div()
        .relative()
        .w(u(4.))
        .h_full()
        .rounded_full()
        .bg(theme::white(0.2))
        .cursor_pointer()
        .child(
            div()
                .absolute()
                .top(relative(0.5))
                .left(u(-4.))
                .w(u(12.))
                .h(u(1.))
                .bg(theme::muted()),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(relative(share.min(0.5)))
                .h(relative((share - 0.5).abs()))
                .rounded_full()
                .child(cx.accent().layer(1., 999.)),
        )
        .child(
            div()
                .absolute()
                .left(u(2. - thumb / 2.))
                .top(u(TRACK_HEIGHT * (1. - share) - thumb / 2.))
                .size(u(thumb))
                .rounded_full()
                .bg(theme::text())
                .shadow(theme::shadow_sm()),
        );

    let active = layout.active.clone();
    state
        .track(div().id(id))
        .role(Role::Slider)
        .aria_label(label.clone())
        .aria_value(text.clone())
        .tip(format!("{label}: {text}"))
        .relative()
        .flex()
        .justify_center()
        .w_full()
        .h(u(TRACK_HEIGHT))
        .rounded(u(6.))
        .when(state.focused, |this| this.bg(theme::highlight()))
        .when(layout.dimmed, |this| this.opacity(0.6))
        .child(drag.element(move |event, _, cx| match event.phase {
            DragPhase::End => {}
            phase => {
                if phase == DragPhase::Start {
                    set_active(&active, index, cx);
                }
                set_gain(index, db_at(f64::from(event.y())), cx);
            }
        }))
        .child(track)
        .on_click(move |event, _, cx| {
            if event.click_count() == 2 {
                set_gain(index, 0., cx);
            }
        })
        .on_key_down(move |event, _, cx| {
            let keystroke = &event.keystroke;
            let shift = keystroke.modifiers.shift;
            if let Some(next) = key_value(&keystroke.key, shift, gain(index, cx)) {
                cx.stop_propagation();
                set_gain(index, next, cx);
            }
        })
}

/// Reads and changes the 10 or 31 bands of the settings. `width` in design pixels.
pub fn graphic_sliders(_width: f32, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let eq = &cx.settings().dsp.eq;
    let EqMode::Graphic { bands, gains_db } = &eq.mode else {
        return div();
    };
    let (bands, gains, enabled) = (*bands, gains_db.clone(), eq.enabled);
    let frequencies = bands.center_frequencies();
    let layout = Layout {
        compact: bands == GraphicBands::ThirtyOne,
        dimmed: !enabled,
        decimal: decimal(),
        active: window.use_keyed_state("eq-graphic-active", cx, |_, _| 0usize),
    };
    let value = |index: usize| gains.get(index).copied().unwrap_or(0.);

    let columns: Vec<Div> = frequencies
        .iter()
        .enumerate()
        .map(|(i, &frequency)| {
            let db = value(i);
            let number = format_db(db, 1, layout.decimal).replace(" dB", "");
            let slider = slider(i, frequency, db, &layout, window, cx);
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(u(4.))
                .when(!layout.compact, |this| {
                    this.child(
                        div()
                            .type_xs()
                            .tabular()
                            .whitespace_nowrap()
                            .text_color(theme::subdued())
                            .child(number),
                    )
                })
                .child(slider)
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_color(theme::subdued())
                        .map(|this| {
                            if layout.compact {
                                this.font_px(10.)
                            } else {
                                this.type_xs()
                            }
                        })
                        .child(format_frequency_short(frequency, layout.decimal)),
                )
        })
        .collect();

    let readout = layout.compact.then(|| {
        let index = (*layout.active.read(cx)).min(frequencies.len() - 1);
        div()
            .flex()
            .gap(u(4.))
            .mb(u(8.))
            .h(u(20.))
            .type_sm()
            .tabular()
            .text_color(theme::subdued())
            .child(format!(
                "{}:",
                format_frequency(frequencies[index], layout.decimal)
            ))
            .child(div().text_color(theme::text()).child(format_db(
                value(index),
                1,
                layout.decimal,
            )))
    });

    div()
        .children(readout)
        .child(
            div()
                .id("eq-graphic")
                .role(Role::Group)
                .aria_label(t("equalizer.bands.groupLabel"))
                .flex()
                .items_start()
                .gap(u(if layout.compact { 2. } else { 8. }))
                .children(columns),
        )
        .child(
            div()
                .mt(u(12.))
                .font_px(13.)
                .text_color(theme::subdued())
                .child(t("equalizer.bands.hint")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_track_runs_from_plus_to_minus_twelve() {
        assert_eq!(db_at(0.), 12.);
        assert_eq!(db_at(0.5), 0.);
        assert_eq!(db_at(1.), -12.);
        assert_eq!(db_at(0.49), 0.);
        assert_eq!(db_at(0.48), 0.5);
    }

    #[test]
    fn keys_step_jump_and_reset() {
        assert_eq!(key_value("up", false, 0.), Some(0.5));
        assert_eq!(key_value("left", true, 0.), Some(-2.));
        assert_eq!(key_value("pageup", false, 11.), Some(12.));
        assert_eq!(key_value("end", false, 3.), Some(-12.));
        assert_eq!(key_value("backspace", false, 3.), Some(0.));
        // A value off the grid (from an imported preset) lands on it.
        assert_eq!(key_value("up", false, 1.3), Some(2.));
        assert_eq!(key_value("a", false, 0.), None);
    }
}
