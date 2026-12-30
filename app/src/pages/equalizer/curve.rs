//! The curve of the equalizer with its draggable bands and the live spectrum.
//!
//! Response curve over a log frequency axis (±15 dB). In parametric mode every filter has a point:
//! drag = frequency and gain, wheel = Q, double click on the plot = a new filter.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ContentMask, Context, CursorStyle, Entity, FocusHandle, Hsla,
    KeyDownEvent, LineJoin, MouseButton, MouseDownEvent, PathBuilder, PathStyle, Pixels, Role,
    ScrollDelta, SharedString, StrokeOptions, Subscription, Window, canvas, div, fill, point, px,
    size,
};
use musify_audio::api::{
    BassEnhancerConfig, EqConfig, EqMode, EqResponse, FilterKind, ParametricFilter,
};
use musify_audio::dsp::biquad::has_gain;
use musify_core::equalizer::actions::{FilterPatch, add_filter, update_filter};
use musify_core::equalizer::geometry::{
    GRID_DB, GRID_FREQS, PLOT_MARGIN, db_to_y, format_db, format_frequency, format_frequency_short,
    freq_to_x, response_area, response_path, x_to_freq, y_to_db,
};
use musify_core::equalizer::{F_MAX, F_MIN, MAX_PARAMETRIC_FILTERS, RESPONSE_POINTS};
use musify_core::i18n::format::format_decimal;
use musify_core::i18n::{t, t_with};
use musify_ui::motion::QUICK;
use musify_ui::*;

#[path = "spectrum.rs"]
mod spectrum;

use crate::state::actions::change_equalizer;
use crate::state::{self, AppState as _};
use spectrum::Spectrum;

/// Below this plot width only the decade labels fit without overlapping.
const NARROW_PLOT: f32 = 420.;
/// Factor of Q per wheel notch or key press.
const Q_STEP: f64 = 1.12;
/// Half the edge of the area that takes the pointer around a point.
const HIT: f32 = 14.;

/// The selected parametric band, shared by the curve and the table.
#[derive(Default)]
pub struct SelectedBand(pub Option<usize>);

/// A response and the settings it was computed from.
struct Computed {
    eq: EqConfig,
    bass: BassEnhancerConfig,
    response: Rc<EqResponse>,
}

pub struct EqCurve {
    selected: Entity<SelectedBand>,
    spectrum: Entity<Spectrum>,
    /// Width of this view in design pixels, told by the page.
    width: f32,
    computed: Option<Computed>,
    /// Focus of each filter point; getting it selects the filter.
    points: Vec<(FocusHandle, Subscription)>,
}

impl EqCurve {
    pub fn new(selected: Entity<SelectedBand>, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        cx.observe(&selected, |_, _, cx| cx.notify()).detach();
        Self {
            selected,
            spectrum: cx.new(|_| Spectrum::default()),
            width: 0.,
            computed: None,
            points: Vec::new(),
        }
    }

    /// The page calls this while drawing, with the width it gives the curve.
    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// What the engine applies at the device's rate, computed as if the EQ were on so that the
    /// curve stays while it is off.
    fn response(&mut self, cx: &App) -> Rc<EqResponse> {
        let dsp = &cx.settings().dsp;
        let eq = EqConfig {
            enabled: true,
            ..dsp.eq.clone()
        };
        if let Some(computed) = &self.computed
            && computed.eq == eq
            && computed.bass == dsp.bass
        {
            return computed.response.clone();
        }
        let engine = &cx.services().engine;
        let response = Rc::new(engine.eq_response(&eq, Some(&dsp.bass), RESPONSE_POINTS));
        self.computed = Some(Computed {
            eq,
            bass: dsp.bass,
            response: response.clone(),
        });
        response
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected.update(cx, |selected, cx| {
            if selected.0 != Some(index) {
                selected.0 = Some(index);
                cx.notify();
            }
        });
    }

    fn sync_points(&mut self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.points.truncate(count);
        while self.points.len() < count {
            let index = self.points.len();
            let handle = cx.focus_handle().tab_index(0).tab_stop(true);
            let focused = cx.on_focus(&handle, window, move |this, _, cx| this.select(index, cx));
            self.points.push((handle, focused));
        }
    }

    fn band_point(
        &self,
        index: usize,
        filter: &ParametricFilter,
        plot: (f32, f32),
        area: &Probe,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (width, height) = plot;
        let gain = if has_gain(filter.kind) {
            filter.gain_db
        } else {
            0.
        };
        let x = (freq_to_x(filter.freq_hz, width.into()) as f32).clamp(0., width);
        let y = (db_to_y(gain, height.into()) as f32).clamp(0., height);
        let is_selected = self.selected.read(cx).0 == Some(index);
        let handle = self.points[index].0.clone();
        let accent = cx.accent();
        let fill_color = if filter.enabled {
            accent.base
        } else {
            theme::muted()
        };

        let drag = DragArea::new(("eq-point-drag", index), window, cx);
        let cursor = if drag.dragging {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        };
        let (area, pressed, selected) = (area.clone(), handle.clone(), self.selected.clone());
        let drag = drag.element(move |event, window, cx| match event.phase {
            DragPhase::Start => {
                // Only the topmost point, and no new filter below it.
                cx.stop_propagation();
                window.focus(&pressed, cx);
                selected.update(cx, |selected, cx| {
                    selected.0 = Some(index);
                    cx.notify();
                });
            }
            DragPhase::Move => {
                let bounds = area.bounds();
                let at = (
                    (event.position.x - bounds.left()) / px(1.),
                    (event.position.y - bounds.top()) / px(1.),
                );
                let size = (bounds.size.width / px(1.), bounds.size.height / px(1.));
                let Some(filter) = filter_at(index, cx) else {
                    return;
                };
                let patch = drag_patch(filter.kind, at, size);
                change_equalizer(cx, |settings, _| update_filter(settings, index, patch));
            }
            DragPhase::End => {}
        });

        div()
            .id(("eq-point", index))
            .absolute()
            .left(u(x - HIT))
            .top(u(y - HIT))
            .size(u(2. * HIT))
            .cursor(cursor)
            .track_focus(&handle)
            .role(Role::Slider)
            .aria_label(t_with(
                "equalizer.curve.point",
                &[("n", (index + 1).into())],
            ))
            .aria_value(point_text(filter, decimal_separator()))
            .aria_numeric_value(filter.freq_hz.round())
            .aria_min_numeric_value(F_MIN)
            .aria_max_numeric_value(F_MAX)
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                let key = &event.keystroke;
                if key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
                    return;
                }
                let name = key.key_char.as_deref().unwrap_or(&key.key);
                let Some(filter) = filter_at(index, cx) else {
                    return;
                };
                if let Some(patch) = key_patch(&filter, name, key.modifiers.shift) {
                    cx.stop_propagation();
                    change_equalizer(cx, |settings, _| update_filter(settings, index, patch));
                }
            }))
            .on_scroll(move |event, _, cx| {
                let turn = match event.delta {
                    ScrollDelta::Lines(delta) => delta.y,
                    ScrollDelta::Pixels(delta) => delta.y / px(1.),
                };
                // The page must not scroll while Q is changed.
                cx.stop_propagation();
                if turn == 0. {
                    return;
                }
                let Some(filter) = filter_at(index, cx) else {
                    return;
                };
                let patch = q_patch(filter.q, turn > 0.);
                change_equalizer(cx, |settings, _| update_filter(settings, index, patch));
            })
            .when(is_selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left(u(HIT - 12.75))
                        .top(u(HIT - 12.75))
                        .size(u(25.5))
                        .rounded_full()
                        .border(u(1.5))
                        .border_color(theme::text()),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(u(HIT - 10.))
                    .top(u(HIT - 10.))
                    .size(u(20.))
                    .rounded_full()
                    .bg(fill_color)
                    .border(u(2.))
                    .border_color(theme::surface()),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .type_px(10., 12.)
                    .bold()
                    .text_color(accent.on)
                    .child((index + 1).to_string()),
            )
            .child(drag)
            .into_any_element()
    }

    /// The area inside the axis labels: grid, curves and filter points.
    fn plot(
        &mut self,
        eq: &EqConfig,
        plot: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (width, height) = plot;
        let response = self.response(cx);
        let accent = cx.accent();
        let area = Probe::new("eq-plot", window, cx);
        let filters: &[ParametricFilter] = match &eq.mode {
            EqMode::Parametric { filters } => filters,
            EqMode::Graphic { .. } => &[],
        };
        self.sync_points(filters.len(), window, cx);
        let points: Vec<AnyElement> = filters
            .iter()
            .enumerate()
            .map(|(index, filter)| self.band_point(index, filter, plot, &area, window, cx))
            .collect();

        let clicked = area.clone();
        div()
            .id("eq-plot-area")
            .absolute()
            .left(u(PLOT_MARGIN.left as f32))
            .top(u(PLOT_MARGIN.top as f32))
            .w(u(width))
            .h(u(height))
            .role(Role::Group)
            .aria_label(t("equalizer.curve.ariaLabel"))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if event.click_count == 2 {
                        this.add_at(event.position, clicked.bounds(), cx);
                    }
                }),
            )
            .child(area.element())
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        paint_grid(bounds, window);
                        paint_response(&response, accent.base, accent.soft(), bounds, window);
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(points)
            .into_any_element()
    }

    fn add_at(
        &mut self,
        position: gpui::Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let EqMode::Parametric { filters } = &cx.settings().dsp.eq.mode else {
            return;
        };
        // Asking a full list would already drop the selected built-in preset.
        if filters.len() >= MAX_PARAMETRIC_FILTERS {
            return;
        }
        let at = (
            (position.x - bounds.left()) / px(1.),
            (position.y - bounds.top()) / px(1.),
        );
        let plot = (bounds.size.width / px(1.), bounds.size.height / px(1.));
        let patch = FilterPatch {
            q: Some(1.),
            kind: Some(FilterKind::Peaking),
            ..drag_patch(FilterKind::Peaking, at, plot)
        };
        if let Some(index) = change_equalizer(cx, |settings, _| add_filter(settings, patch)) {
            self.select(index, cx);
        }
    }
}

impl Render for EqCurve {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let eq = cx.settings().dsp.eq.clone();
        // `h-72 sm:h-80`
        let tall = window.viewport_size().width >= upx(640., window);
        let height: f32 = if tall { 320. } else { 288. };
        let plot_width = (self.width - (PLOT_MARGIN.left + PLOT_MARGIN.right) as f32).max(0.);
        let plot_height = height - (PLOT_MARGIN.top + PLOT_MARGIN.bottom) as f32;
        let ready = plot_width > 0.;

        let spectrum = div()
            .absolute()
            .left(u(PLOT_MARGIN.left as f32))
            .top(u(PLOT_MARGIN.top as f32))
            .w(u(plot_width))
            .h(u(plot_height))
            .child(self.spectrum.clone());
        let drawing = ready.then(|| {
            let plot = self.plot(&eq, (plot_width, plot_height), window, cx);
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .when(!eq.enabled, |this| this.opacity(0.5))
                .children(axis_labels(plot_width, plot_height))
                .child(plot)
        });

        let clipping = self.spectrum.read(cx).clipping();
        let lit = transition("eq-clip-lit", clipping, QUICK, window, cx);
        let badge = div()
            .id("eq-clip")
            .absolute()
            .top(u(8.))
            .right(u(20.))
            .rounded(u(4.))
            .px(u(6.))
            .py(u(2.))
            .type_px(11., 16.5)
            .bold()
            .wide()
            .bg(mix(theme::black(0.3), theme::danger(), lit))
            .text_color(mix(theme::muted(), theme::black(1.), lit))
            .role(Role::Status)
            .aria_label(t(if clipping {
                "equalizer.curve.clip"
            } else {
                "equalizer.curve.clipShort"
            }))
            .tip(t("equalizer.curve.clipHint"))
            .child(t("equalizer.curve.clipShort").to_uppercase());

        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(u(height))
                    .child(spectrum)
                    .children(drawing),
            )
            .child(badge)
            .when(matches!(eq.mode, EqMode::Parametric { .. }), |this| {
                this.child(
                    div()
                        .px(u(8.))
                        .pt(u(4.))
                        .font_px(13.)
                        .text_color(theme::subdued())
                        .child(t("equalizer.curve.parametricHint")),
                )
            })
    }
}

fn filter_at(index: usize, cx: &App) -> Option<ParametricFilter> {
    match &cx.settings().dsp.eq.mode {
        EqMode::Parametric { filters } => filters.get(index).cloned(),
        EqMode::Graphic { .. } => None,
    }
}

fn decimal_separator() -> char {
    format_decimal(1.5, 1, 1)
        .chars()
        .find(|c| !c.is_numeric())
        .unwrap_or('.')
}

/// The numbers beside the grid lines.
fn axis_labels(width: f32, height: f32) -> Vec<AnyElement> {
    let decimal = decimal_separator();
    let left = PLOT_MARGIN.left as f32;
    let top = PLOT_MARGIN.top as f32;
    let label = || {
        div()
            .absolute()
            .flex()
            .h(u(14.))
            .whitespace_nowrap()
            .type_px(10., 14.)
            .text_color(theme::muted())
    };
    let levels = GRID_DB.iter().map(|&db| {
        label()
            .left_0()
            .top(u(top + db_to_y(db, height.into()) as f32 - 7.))
            .w(u(left - 8.))
            .justify_end()
            .tabular()
            .child(db_label(db))
            .into_any_element()
    });
    let frequencies = GRID_FREQS
        .iter()
        .filter(|&&f| width >= NARROW_PLOT || is_decade(f))
        .map(|&f| {
            let x = left + freq_to_x(f, width.into()) as f32;
            let text = SharedString::from(format_frequency_short(f, decimal));
            // The outer labels stay inside the plot.
            let place = label().top(u(top + height + 5.5)).w(u(40.));
            let place = if f == F_MIN {
                place.left(u(x))
            } else if f == F_MAX {
                place.left(u(x - 40.)).justify_end()
            } else {
                place.left(u(x - 20.)).justify_center()
            };
            place.child(text).into_any_element()
        });
    levels.chain(frequencies).collect()
}

fn paint_grid(bounds: Bounds<Pixels>, window: &mut Window) {
    let width = bounds.size.width / px(1.);
    let height = bounds.size.height / px(1.);
    let line = upx(1., window);
    for db in GRID_DB {
        let y = bounds.top() + px(db_to_y(db, height.into()) as f32) - line / 2.;
        let color = if db == 0. {
            theme::muted()
        } else {
            theme::divider()
        };
        let across = Bounds::new(point(bounds.left(), y), size(bounds.size.width, line));
        window.paint_quad(fill(across, color));
    }
    for f in GRID_FREQS {
        let x = bounds.left() + px(freq_to_x(f, width.into()) as f32) - line / 2.;
        let down = Bounds::new(point(x, bounds.top()), size(line, bounds.size.height));
        window.paint_quad(fill(down, theme::divider()));
    }
}

/// The soft area, the dashed total (with the preamp) and the solid shape of the filters.
fn paint_response(
    response: &EqResponse,
    line: Hsla,
    soft: Hsla,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let width = f64::from(bounds.size.width / px(1.));
    let height = f64::from(bounds.size.height / px(1.));
    let preamp = response.effective_preamp_db;
    let shape: Vec<f64> = response.magnitude_db.iter().map(|v| v - preamp).collect();
    let place =
        |(x, y): (f64, f64)| point(bounds.left() + px(x as f32), bounds.top() + px(y as f32));
    let trace = |builder: &mut PathBuilder, points: Vec<(f64, f64)>| {
        for (i, at) in points.into_iter().enumerate() {
            if i == 0 {
                builder.move_to(place(at));
            } else {
                builder.line_to(place(at));
            }
        }
    };
    let area = response_area(&response.frequencies, &shape, width, height);
    let total = (preamp.abs() >= 0.05)
        .then(|| response_path(&response.frequencies, &response.magnitude_db, width, height));
    let curve = response_path(&response.frequencies, &shape, width, height);
    let thin = upx(1.25, window);
    let dash = upx(4., window);
    let thick = upx(2.25, window) / px(1.);

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let mut filled = PathBuilder::fill();
        trace(&mut filled, area);
        filled.close();
        if let Ok(path) = filled.build() {
            window.paint_path(path, soft);
        }
        if let Some(total) = total {
            let mut dashed = PathBuilder::stroke(thin).dash_array(&[dash, dash]);
            trace(&mut dashed, total);
            if let Ok(path) = dashed.build() {
                window.paint_path(path, theme::subdued());
            }
        }
        let options = StrokeOptions {
            line_width: thick,
            line_join: LineJoin::Round,
            ..StrokeOptions::default()
        };
        let mut solid = PathBuilder::stroke(px(thick)).with_style(PathStyle::Stroke(options));
        trace(&mut solid, curve);
        if let Ok(path) = solid.build() {
            window.paint_path(path, line);
        }
    });
}

/// "+5", "0", "-5": plain ASCII as on the old axis, unlike [`format_db`].
fn db_label(db: f64) -> String {
    let sign = if db > 0. { "+" } else { "" };
    format!("{sign}{db}")
}

fn is_decade(freq_hz: f64) -> bool {
    [20., 100., 1000., 10_000.].contains(&freq_hz)
}

/// What a screen reader says for a point.
fn point_text(filter: &ParametricFilter, decimal: char) -> String {
    let kind = t(match filter.kind {
        FilterKind::Peaking => "equalizer.filterTypes.peaking",
        FilterKind::LowShelf => "equalizer.filterTypes.lowShelf",
        FilterKind::HighShelf => "equalizer.filterTypes.highShelf",
        FilterKind::LowPass => "equalizer.filterTypes.lowPass",
        FilterKind::HighPass => "equalizer.filterTypes.highPass",
        FilterKind::Notch => "equalizer.filterTypes.notch",
    });
    let frequency = format_frequency(filter.freq_hz, decimal);
    let gain = if has_gain(filter.kind) {
        format!("{}, ", format_db(filter.gain_db, 1, decimal))
    } else {
        String::new()
    };
    format!("{kind}, {frequency}, {gain}Q {}", filter.q)
}

/// One decimal below 100 Hz, whole numbers above.
fn round_freq(freq_hz: f64) -> f64 {
    if freq_hz < 100. {
        (freq_hz * 10.).round() / 10.
    } else {
        freq_hz.round()
    }
}

/// The new frequency and (for kinds that have one) gain of a point at `(x, y)` in a plot.
fn drag_patch(kind: FilterKind, (x, y): (f32, f32), (width, height): (f32, f32)) -> FilterPatch {
    // Halves upwards, like Musify 1.x.
    let gain = (y_to_db(y.into(), height.into()) * 10. + 0.5).floor() / 10.;
    FilterPatch {
        freq_hz: Some(round_freq(x_to_freq(x.into(), width.into()))),
        gain_db: has_gain(kind).then_some(gain),
        ..FilterPatch::default()
    }
}

/// Q one step up or down, two decimals.
fn q_patch(q: f64, up: bool) -> FilterPatch {
    let next = if up { q * Q_STEP } else { q / Q_STEP };
    FilterPatch {
        q: Some((next.clamp(0.1, 50.) * 100.).round() / 100.),
        ..FilterPatch::default()
    }
}

/// What a key does to the focused point; `None` for keys that are not its own. Left and right move
/// by a semitone (a third of an octave with Shift), up and down change the gain.
fn key_patch(filter: &ParametricFilter, key: &str, shift: bool) -> Option<FilterPatch> {
    let octaves: f64 = if shift { 1. / 3. } else { 1. / 12. };
    let step = 2f64.powf(octaves);
    let frequency = |f: f64| {
        Some(FilterPatch {
            freq_hz: Some(round_freq(f.clamp(F_MIN, F_MAX))),
            ..FilterPatch::default()
        })
    };
    let gain = |direction: f64| {
        let by = direction * if shift { 2. } else { 0.5 };
        has_gain(filter.kind).then(|| FilterPatch {
            gain_db: Some((filter.gain_db + by).clamp(-24., 24.)),
            ..FilterPatch::default()
        })
    };
    match key {
        "left" => frequency(filter.freq_hz / step),
        "right" => frequency(filter.freq_hz * step),
        "up" => gain(1.),
        "down" => gain(-1.),
        "+" => Some(q_patch(filter.q, true)),
        "-" => Some(q_patch(filter.q, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(kind: FilterKind) -> ParametricFilter {
        ParametricFilter {
            enabled: true,
            kind,
            freq_hz: 1000.,
            gain_db: 0.,
            q: 1.,
        }
    }

    #[test]
    fn dragging_sets_frequency_and_gain_where_the_kind_has_one() {
        let patch = drag_patch(FilterKind::Peaking, (0., 0.), (600., 300.));
        assert_eq!(patch.freq_hz, Some(20.));
        assert_eq!(patch.gain_db, Some(15.));
        let patch = drag_patch(FilterKind::Notch, (600., 900.), (600., 300.));
        assert_eq!(patch.freq_hz, Some(20_000.));
        assert_eq!(patch.gain_db, None);
        assert_eq!(round_freq(31.46), 31.5);
        assert_eq!(round_freq(440.4), 440.);
    }

    #[test]
    fn keys_move_the_point() {
        let peak = filter(FilterKind::Peaking);
        let right = key_patch(&peak, "right", false).and_then(|p| p.freq_hz);
        assert_eq!(right, Some(1059.));
        let left = key_patch(&peak, "left", true).and_then(|p| p.freq_hz);
        assert_eq!(left, Some(794.));
        let up = key_patch(&peak, "up", true).and_then(|p| p.gain_db);
        assert_eq!(up, Some(2.));
        assert_eq!(key_patch(&peak, "+", false).and_then(|p| p.q), Some(1.12));
        assert_eq!(key_patch(&peak, "-", false).and_then(|p| p.q), Some(0.89));
        assert_eq!(key_patch(&filter(FilterKind::LowPass), "down", false), None);
        assert_eq!(key_patch(&peak, "a", false), None);
    }

    #[test]
    fn q_stays_in_its_range() {
        assert_eq!(q_patch(50., true).q, Some(50.));
        assert_eq!(q_patch(0.1, false).q, Some(0.1));
    }

    #[test]
    fn the_axis_is_written_as_before() {
        assert_eq!(db_label(15.), "+15");
        assert_eq!(db_label(0.), "0");
        assert_eq!(db_label(-5.), "-5");
        assert!(is_decade(100.) && !is_decade(200.));
    }
}
