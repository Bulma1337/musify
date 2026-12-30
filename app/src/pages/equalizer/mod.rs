//! The equalizer, the bass boost and the presets.

mod bands;
mod curve;
mod dialogs;
mod number_field;
mod presets;
mod sliders;

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Div, Entity, MouseButton, Role, SharedString, Toggled, Window, div,
};
use musify_audio::api::{BassEnhancerConfig, EqConfig, EqMode};
use musify_core::equalizer::actions::{
    BassPatch, EqModeChoice, reset_eq, set_auto_headroom, set_eq_enabled, set_eq_mode, set_limiter,
    set_loudness_compensation, set_preamp, update_bass,
};
use musify_core::equalizer::geometry::format_db;
use musify_core::equalizer::{MAX_PARAMETRIC_FILTERS, PREAMP_RANGE_DB, curve_response};
use musify_core::i18n::format::format_decimal;
use musify_core::i18n::t;
use musify_ui::button::scaled_layer;
use musify_ui::*;

use crate::media::page_width;
use crate::state::actions::change_equalizer;
use crate::state::{self, AppState as _, Route};
use curve::{EqCurve, SelectedBand};

/// Holding A/B longer than this switches the equalizer back on when it is released.
const HOLD: Duration = Duration::from_millis(400);
/// The viewport widths from which cards stand side by side (`md:` and `lg:` before).
const MEDIUM_WINDOW: f32 = 768.;
const LARGE_WINDOW: f32 = 1024.;
/// Rate the preamp is computed for while nothing plays.
const DEFAULT_RATE: u32 = 48_000;

/// The A/B comparison: only `eq.enabled` flips. Kept by the page, never saved.
#[derive(Default)]
struct Bypass {
    bypassed: bool,
    pressed_at: Option<Instant>,
}

impl Bypass {
    fn active(&self, enabled: bool) -> bool {
        self.bypassed && !enabled
    }

    /// Starts or ends the comparison. Returns what `eq.enabled` has to become.
    fn toggle(&mut self, enabled: bool) -> Option<bool> {
        if self.active(enabled) {
            self.bypassed = false;
            Some(true)
        } else if enabled {
            self.bypassed = true;
            Some(false)
        } else {
            None
        }
    }

    fn press(&mut self, enabled: bool, now: Instant) -> Option<bool> {
        self.pressed_at = Some(now);
        self.toggle(enabled)
    }

    /// A long press ends with the release; a short one stays until the next press.
    fn release(&mut self, enabled: bool, now: Instant) -> Option<bool> {
        let held = self
            .pressed_at
            .take()
            .is_some_and(|at| now.duration_since(at) > HOLD);
        (held && self.active(enabled))
            .then(|| self.toggle(enabled))
            .flatten()
    }

    fn clear(&mut self) {
        self.bypassed = false;
        self.pressed_at = None;
    }
}

/// What the preamp readout was computed from, so it is not computed on every frame.
struct Effective {
    eq: EqConfig,
    bass: BassEnhancerConfig,
    rate: u32,
    preamp_db: f64,
}

pub struct EqualizerPage {
    scroll: Scroll,
    selected: Entity<SelectedBand>,
    curve: Entity<EqCurve>,
    bypass: Bypass,
    effective: Option<Effective>,
}

impl EqualizerPage {
    pub fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let selected = cx.new(|_| SelectedBand::default());
        cx.observe(&selected, |_, _, cx| cx.notify()).detach();
        let curve = cx.new(|cx| EqCurve::new(selected.clone(), cx));
        // The page is kept after leaving it, but the comparison must not go on without it.
        state::on_navigate(cx, |this: &mut Self, cx| {
            if !matches!(cx.route(), Route::Equalizer) {
                this.end_compare(cx);
            }
        });
        cx.on_release(|this, cx| this.end_compare(cx)).detach();
        Self {
            scroll: Scroll::new(),
            selected,
            curve,
            bypass: Bypass::default(),
            effective: None,
        }
    }

    fn end_compare(&mut self, cx: &mut App) {
        if self.bypass.active(cx.settings().dsp.eq.enabled) {
            set_enabled(true, cx);
        }
        self.bypass.clear();
    }

    fn compare(
        &mut self,
        step: impl FnOnce(&mut Bypass, bool) -> Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let enabled = cx.settings().dsp.eq.enabled;
        if let Some(on) = step(&mut self.bypass, enabled) {
            set_enabled(on, cx);
        }
        cx.notify();
    }

    fn effective_preamp(&mut self, eq: &EqConfig, bass: &BassEnhancerConfig, rate: u32) -> f64 {
        if let Some(known) = &self.effective
            && known.eq == *eq
            && known.bass == *bass
            && known.rate == rate
        {
            return known.preamp_db;
        }
        let preamp_db = curve_response(eq, bass, rate).effective_preamp_db;
        self.effective = Some(Effective {
            eq: eq.clone(),
            bass: *bass,
            rate,
            preamp_db,
        });
        preamp_db
    }

    fn header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let enabled = cx.settings().dsp.eq.enabled;
        // Switched on from elsewhere: the comparison is over.
        if enabled {
            self.bypass.bypassed = false;
        }
        let active = self.bypass.active(enabled);
        let page = cx.weak_entity();
        let power = Switch::new("eq-power", t("equalizer.power"), enabled || active).on_change(
            move |on, _, cx| {
                page.update(cx, |page, cx| {
                    page.bypass.clear();
                    cx.notify();
                })
                .ok();
                set_enabled(on, cx);
            },
        );
        let reset = Button::new("eq-reset", t("equalizer.reset"))
            .secondary()
            .size(ButtonSize::Sm)
            .icon(icon(Icon::RotateCcw).size(15.))
            .on_click(|_, _, cx| change_equalizer(cx, reset_eq));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(u(16.))
            .gap_y(u(12.))
            .pt(u(24.))
            .pb(u(16.))
            .child(div().type_3xl().bold().tight().child(t("equalizer.title")))
            .child(power)
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(self.compare_button(enabled, window, cx))
                    .child(reset),
            )
    }

    /// Not a [`Button`]: it needs the press and the release on their own.
    fn compare_button(
        &self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.bypass.active(enabled);
        let off = !enabled && !active;
        let state = Interaction::new("eq-compare", window, cx);
        let accent = cx.accent();
        let layer = scaled_layer(state.scale(1.03, 0.97)).rounded_full();
        let (layer, color) = if active {
            (
                layer.bg(accent.fill_bright(3., 1., 1. + 0.1 * state.hover)),
                accent.on,
            )
        } else {
            let border = mix(theme::muted(), theme::text(), state.hover);
            (layer.border_1().border_color(border), theme::text())
        };
        let base = div().id("eq-compare");
        let base = if off { base } else { state.track(base) };
        let label = SharedString::from(t("equalizer.compare"));
        let button = base
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_toggled(if active {
                Toggled::True
            } else {
                Toggled::False
            })
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(u(32.))
            .px(u(16.))
            .rounded_full()
            .font_px(13.)
            .bold()
            .text_color(color)
            .tip(t("equalizer.compareHint"))
            .child(layer)
            .children(state.ring(999., cx))
            .child(div().relative().child(label));
        if off {
            return button.opacity(0.5);
        }
        button
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let now = Instant::now();
                    this.compare(|bypass, on| bypass.press(on, now), cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let now = Instant::now();
                    this.compare(|bypass, on| bypass.release(on, now), cx);
                }),
            )
            // Releasing beside the button must end a held comparison too.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.bypass.pressed_at.is_some() {
                        let now = Instant::now();
                        this.compare(|bypass, on| bypass.release(on, now), cx);
                    }
                }),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.is_keyboard() {
                    this.compare(Bypass::toggle, cx);
                }
            }))
    }

    fn preamp_card(&mut self, cx: &mut Context<Self>) -> Div {
        let dsp = &cx.settings().dsp;
        let (eq, bass) = (dsp.eq.clone(), dsp.bass);
        let rate = cx
            .player()
            .output_format()
            .map_or(DEFAULT_RATE, |output| output.sample_rate);
        let effective = if eq.enabled {
            self.effective_preamp(&eq, &bass, rate)
        } else {
            0.
        };
        let full = matches!(&eq.mode, EqMode::Parametric { filters }
            if filters.len() >= MAX_PARAMETRIC_FILTERS);
        let decimal = decimal();
        let range = PREAMP_RANGE_DB as f32;
        let slider = RangeSlider::new(
            "eq-preamp",
            t("equalizer.preamp.label"),
            eq.preamp_db as f32,
            -range..=range,
            0.5,
            move |value| format_db(f64::from(value), 1, decimal).into(),
        )
        .default_value(0.)
        .on_change(|value, _, cx| {
            change_equalizer(cx, |settings, _| set_preamp(settings, f64::from(value)));
        });
        card(t("equalizer.preamp.title")).child(
            div()
                .flex()
                .flex_col()
                .gap(u(16.))
                .child(field(t("equalizer.preamp.label"), slider))
                .child(switch_row(
                    "eq-auto-headroom",
                    t("equalizer.preamp.auto"),
                    t("equalizer.preamp.autoHint"),
                    eq.auto_headroom,
                    |on, cx| {
                        change_equalizer(cx, |settings, _| set_auto_headroom(settings, on));
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(u(4.))
                        .type_sm()
                        .child(
                            div()
                                .text_color(theme::subdued())
                                .child(format!("{}:", t("equalizer.preamp.effective"))),
                        )
                        .child(
                            div()
                                .bold()
                                .tabular()
                                .child(format_db(effective, 1, decimal)),
                        ),
                )
                .when(full, |this| {
                    this.child(
                        div()
                            .font_px(13.)
                            .text_color(theme::subdued())
                            .child(t("equalizer.parametric.limitReached")),
                    )
                }),
        )
    }
}

impl Render for EqualizerPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = page_width(&self.scroll, window, cx) - 48.;
        let window_width = window.viewport_size().width / upx(1., window);

        let dsp = &cx.settings().dsp;
        let mode = EqModeChoice::of(&dsp.eq.mode);
        let processing = dsp.eq.enabled || dsp.bass.enabled || dsp.loudness_compensation;

        let header = self.header(window, cx);
        let preset_bar = presets::preset_bar(window, cx);
        let tabs = mode_tabs(mode, window, cx);
        self.curve
            .update(cx, |curve, _| curve.set_width(content - 32.));
        let panel = if mode == EqModeChoice::Parametric {
            bands::parametric_table(&self.selected, content - 40., window, cx).into_any_element()
        } else {
            sliders::graphic_sliders(content - 40., window, cx).into_any_element()
        };
        let preamp = self.preamp_card(cx);
        let bass = bass_card(cx);
        let cards = div().flex().gap(u(16.)).map(|this| {
            if window_width >= LARGE_WINDOW {
                this.child(preamp.flex_1().min_w_0())
                    .child(bass.flex_1().min_w_0())
            } else {
                this.flex_col().child(preamp).child(bass)
            }
        });

        scroll_area("equalizer", &self.scroll).child(
            div()
                .flex()
                .flex_col()
                .px(u(24.))
                .pb(u(40.))
                .child(header)
                .child(preset_bar)
                .when(processing, |this| {
                    this.child(
                        div()
                            .mt(u(12.))
                            .font_px(13.)
                            .text_color(theme::subdued())
                            .child(t("equalizer.notBitPerfect")),
                    )
                })
                .child(tabs)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(u(16.))
                        .child(
                            div()
                                .id("eq-curve-card")
                                .role(Role::Region)
                                .aria_label(t("equalizer.curve.title"))
                                .p(u(16.))
                                .rounded(u(8.))
                                .bg(theme::elevated())
                                .child(self.curve.clone()),
                        )
                        .child(
                            div()
                                .id("eq-mode-panel")
                                .role(Role::TabPanel)
                                .p(u(20.))
                                .rounded(u(8.))
                                .bg(theme::elevated())
                                .child(panel),
                        )
                        .child(cards)
                        .child(more_card(window_width >= MEDIUM_WINDOW, cx)),
                ),
        )
    }
}

fn set_enabled(on: bool, cx: &mut App) {
    change_equalizer(cx, |settings, _| set_eq_enabled(settings, on));
}

/// The decimal separator of the app's language.
fn decimal() -> char {
    format_decimal(1.5, 1, 1)
        .chars()
        .find(|c| !c.is_numeric())
        .unwrap_or('.')
}

fn mode_key(mode: EqModeChoice) -> &'static str {
    match mode {
        EqModeChoice::Ten => "equalizer.modes.ten",
        EqModeChoice::ThirtyOne => "equalizer.modes.thirtyOne",
        EqModeChoice::Parametric => "equalizer.modes.parametric",
    }
}

/// The tab an arrow, Home or End key leads to from `index`.
fn tab_after(key: &str, index: usize, count: usize) -> Option<usize> {
    match key {
        "right" => Some((index + 1) % count),
        "left" => Some((index + count - 1) % count),
        "home" => Some(0),
        "end" => Some(count - 1),
        _ => None,
    }
}

fn choose_mode(mode: EqModeChoice, cx: &mut App) {
    change_equalizer(cx, |settings, memory| set_eq_mode(settings, memory, mode));
}

/// The three modes as tabs. One stop for Tab; the arrow keys move the choice.
fn mode_tabs(active: EqModeChoice, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let group = Interaction::new("eq-modes", window, cx);
    let index = EqModeChoice::ALL
        .iter()
        .position(|&mode| mode == active)
        .unwrap_or(0);
    let tabs: Vec<_> = EqModeChoice::ALL
        .into_iter()
        .enumerate()
        .map(|(i, mode)| {
            let id = ("eq-mode", i);
            let state = Interaction::new(id, window, cx);
            let on = mode == active;
            let color = if on {
                theme::black(1.)
            } else {
                mix(theme::subdued(), theme::text(), state.hover)
            };
            let label = SharedString::from(t(mode_key(mode)));
            state
                .track_pointer(div().id(id))
                .role(Role::Tab)
                .aria_label(label.clone())
                .aria_selected(on)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(u(36.))
                .px(u(16.))
                .rounded_full()
                .type_sm()
                .bold()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(if on { theme::text() } else { theme::elevated() })
                .text_color(color)
                .children(if on { group.ring(18., cx) } else { None })
                .child(label)
                .on_click(move |_, _, cx| choose_mode(mode, cx))
        })
        .collect();
    group
        .track(div().id("eq-modes"))
        .role(Role::TabList)
        .aria_label(t("equalizer.modeLabel"))
        .flex()
        .flex_wrap()
        .gap(u(4.))
        .mt(u(20.))
        .mb(u(12.))
        .on_key_down(move |event, _, cx| {
            let key = event.keystroke.key.as_str();
            if let Some(next) = tab_after(key, index, EqModeChoice::ALL.len()) {
                cx.stop_propagation();
                choose_mode(EqModeChoice::ALL[next], cx);
            }
        })
        .children(tabs)
}

fn card(title: String) -> Div {
    div()
        .p(u(20.))
        .rounded(u(8.))
        .bg(theme::elevated())
        .child(div().mb(u(12.)).bold().child(title))
}

/// A control with its name above.
fn field(label: String, control: impl IntoElement) -> Div {
    div()
        .child(
            div()
                .mb(u(4.))
                .font_px(13.)
                .text_color(theme::subdued())
                .child(label),
        )
        .child(control)
}

fn switch_row(
    id: &'static str,
    label: String,
    hint: String,
    on: bool,
    change: impl Fn(bool, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(12.))
        .child(Switch::new(id, label.clone(), on).on_change(move |on, _, cx| change(on, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().type_sm().bold().child(label))
                .child(div().font_px(13.).text_color(theme::subdued()).child(hint)),
        )
}

fn patch_bass(patch: BassPatch, cx: &mut App) {
    change_equalizer(cx, |settings, _| update_bass(settings, patch));
}

fn bass_card(cx: &App) -> Div {
    let bass = cx.settings().dsp.bass;
    let decimal = decimal();
    let off = !bass.enabled;
    let boost = RangeSlider::new(
        "eq-bass-boost",
        t("equalizer.bass.boost"),
        bass.boost_db as f32,
        0.0..=12.0,
        0.5,
        move |value| format_db(f64::from(value), 1, decimal).into(),
    )
    .default_value(6.)
    .disabled(off)
    .on_change(|value, _, cx| {
        let patch = BassPatch {
            boost_db: Some(f64::from(value)),
            ..BassPatch::default()
        };
        patch_bass(patch, cx);
    });
    let frequency = RangeSlider::new(
        "eq-bass-frequency",
        t("equalizer.bass.frequency"),
        bass.frequency_hz as f32,
        40.0..=150.0,
        1.,
        |value| format!("{} Hz", value.round()).into(),
    )
    .default_value(80.)
    .disabled(off)
    .on_change(|value, _, cx| {
        let patch = BassPatch {
            frequency_hz: Some(f64::from(value)),
            ..BassPatch::default()
        };
        patch_bass(patch, cx);
    });
    let harmonics = RangeSlider::new(
        "eq-bass-harmonics",
        t("equalizer.bass.harmonics"),
        (bass.harmonics * 100.).round() as f32,
        0.0..=100.0,
        5.,
        |value| format!("{} %", value.round()).into(),
    )
    .default_value(30.)
    .disabled(off)
    .on_change(|percent, _, cx| {
        let patch = BassPatch {
            harmonics: Some(f64::from(percent.round()) / 100.),
            ..BassPatch::default()
        };
        patch_bass(patch, cx);
    });
    card(t("equalizer.bass.title")).child(
        div()
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(switch_row(
                "eq-bass",
                t("equalizer.bass.enable"),
                t("equalizer.bass.hint"),
                bass.enabled,
                |on, cx| {
                    let patch = BassPatch {
                        enabled: Some(on),
                        ..BassPatch::default()
                    };
                    patch_bass(patch, cx);
                },
            ))
            .child(field(t("equalizer.bass.boost"), boost))
            .child(field(t("equalizer.bass.frequency"), frequency))
            .child(field(t("equalizer.bass.harmonics"), harmonics)),
    )
}

fn more_card(side_by_side: bool, cx: &App) -> Div {
    let dsp = &cx.settings().dsp;
    let loudness = switch_row(
        "eq-loudness",
        t("equalizer.more.loudness"),
        t("equalizer.more.loudnessHint"),
        dsp.loudness_compensation,
        |on, cx| {
            change_equalizer(cx, |settings, _| set_loudness_compensation(settings, on));
        },
    );
    let limiter = switch_row(
        "eq-limiter",
        t("equalizer.more.limiter"),
        t("equalizer.more.limiterHint"),
        dsp.limiter,
        |on, cx| change_equalizer(cx, |settings, _| set_limiter(settings, on)),
    );
    let rows = div().flex().gap(u(20.)).map(|this| {
        if side_by_side {
            this.child(loudness.flex_1().min_w_0())
                .child(limiter.flex_1().min_w_0())
        } else {
            this.flex_col().child(loudness).child(limiter)
        }
    });
    card(t("equalizer.more.title")).child(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_press_stays_and_a_long_one_returns() {
        let start = Instant::now();
        let mut bypass = Bypass::default();
        assert_eq!(bypass.press(true, start), Some(false));
        assert_eq!(bypass.release(false, start + HOLD / 2), None);
        assert!(bypass.active(false));
        // The next press ends it, and its release does nothing.
        assert_eq!(bypass.press(false, start), Some(true));
        assert_eq!(bypass.release(true, start + HOLD * 2), None);

        assert_eq!(bypass.press(true, start), Some(false));
        assert_eq!(bypass.release(false, start + HOLD * 2), Some(true));
        assert!(!bypass.bypassed);
    }

    #[test]
    fn there_is_nothing_to_compare_while_the_eq_is_off() {
        let mut bypass = Bypass::default();
        assert_eq!(bypass.toggle(false), None);
        assert_eq!(bypass.toggle(true), Some(false));
        assert_eq!(bypass.toggle(false), Some(true));
    }

    #[test]
    fn arrow_keys_go_around_the_tabs() {
        assert_eq!(tab_after("right", 2, 3), Some(0));
        assert_eq!(tab_after("left", 0, 3), Some(2));
        assert_eq!(tab_after("home", 2, 3), Some(0));
        assert_eq!(tab_after("end", 0, 3), Some(2));
        assert_eq!(tab_after("a", 0, 3), None);
    }
}
