//! The table of parametric bands.

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, ElementId, Entity, FocusHandle, Role, SharedString, Window, div};
use musify_audio::api::{EqMode, FilterKind, ParametricFilter};
use musify_core::equalizer::MAX_PARAMETRIC_FILTERS;
use musify_core::equalizer::actions::{FilterPatch, add_filter, remove_filter, update_filter};
use musify_core::i18n::{t, t_with};
use musify_ui::*;

use super::curve::SelectedBand;
use super::number_field::NumberField;
use crate::state::AppState as _;
use crate::state::actions::change_equalizer;

/// From this width on a band is one line; below it the numbers get a second one with captions.
const WIDE: f32 = 416.;
/// Columns of the wide layout; the kind takes what is left.
const NUMBER: f32 = 20.;
const ENABLE: f32 = 40.;
const KIND_MIN: f32 = 80.;
const FREQUENCY: f32 = 80.;
const GAIN: f32 = 60.;
const Q: f32 = 56.;
const REMOVE: f32 = 28.;

const KINDS: [FilterKind; 6] = [
    FilterKind::Peaking,
    FilterKind::LowShelf,
    FilterKind::HighShelf,
    FilterKind::LowPass,
    FilterKind::HighPass,
    FilterKind::Notch,
];

fn kind_key(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::Peaking => "equalizer.filterTypes.peaking",
        FilterKind::LowShelf => "equalizer.filterTypes.lowShelf",
        FilterKind::HighShelf => "equalizer.filterTypes.highShelf",
        FilterKind::LowPass => "equalizer.filterTypes.lowPass",
        FilterKind::HighPass => "equalizer.filterTypes.highPass",
        FilterKind::Notch => "equalizer.filterTypes.notch",
    }
}

/// Pass and notch filters have no gain.
fn has_gain(kind: FilterKind) -> bool {
    matches!(
        kind,
        FilterKind::Peaking | FilterKind::LowShelf | FilterKind::HighShelf
    )
}

fn patch(index: usize, patch: FilterPatch, cx: &mut App) {
    change_equalizer(cx, |settings, _| update_filter(settings, index, patch));
}

fn select_band(selected: &Entity<SelectedBand>, index: Option<usize>, cx: &mut App) {
    selected.update(cx, |selected, cx| {
        if selected.0 != index {
            selected.0 = index;
            cx.notify();
        }
    });
}

fn label_n(key: &str, n: usize) -> String {
    t_with(key, &[("n", n.into())])
}

/// The number fields of one band: frequency, gain and Q.
fn numbers(index: usize, filter: &ParametricFilter) -> [NumberField; 3] {
    let n = index + 1;
    let frequency = NumberField {
        id: ("eq-frequency", index).into(),
        label: label_n("equalizer.parametric.frequencyLabel", n).into(),
        value: filter.freq_hz,
        min: 20.,
        max: 20_000.,
        step: 1.,
        digits: 1,
        disabled: false,
        on_commit: Box::new(move |value, _, cx| {
            let change = FilterPatch {
                freq_hz: Some(value),
                ..FilterPatch::default()
            };
            patch(index, change, cx);
        }),
    };
    let gain = NumberField {
        id: ("eq-gain", index).into(),
        label: label_n("equalizer.parametric.gainLabel", n).into(),
        value: filter.gain_db,
        min: -24.,
        max: 24.,
        step: 0.5,
        digits: 1,
        disabled: !has_gain(filter.kind),
        on_commit: Box::new(move |value, _, cx| {
            let change = FilterPatch {
                gain_db: Some(value),
                ..FilterPatch::default()
            };
            patch(index, change, cx);
        }),
    };
    let q = NumberField {
        id: ("eq-q", index).into(),
        label: label_n("equalizer.parametric.qLabel", n).into(),
        value: filter.q,
        min: 0.1,
        max: 50.,
        step: 0.1,
        digits: 2,
        disabled: false,
        on_commit: Box::new(move |value, _, cx| {
            let change = FilterPatch {
                q: Some(value),
                ..FilterPatch::default()
            };
            patch(index, change, cx);
        }),
    };
    [frequency, gain, q]
}

fn kind_select(index: usize, kind: FilterKind) -> AnyElement {
    let id: ElementId = ("eq-kind", index).into();
    let label = label_n("equalizer.parametric.typeLabel", index + 1);
    select(id, label, t(kind_key(kind)), move |cx| {
        KINDS.into_iter().fold(Menu::new(), |menu, choice| {
            let item = MenuItem::new(t(kind_key(choice)))
                .checked(choice == kind, cx)
                .on_select(move |_, cx| {
                    let change = FilterPatch {
                        kind: Some(choice),
                        ..FilterPatch::default()
                    };
                    patch(index, change, cx);
                });
            menu.item(item)
        })
    })
    .outlined()
    .h(u(32.))
    .px(u(6.))
    .w_full()
    .into_any_element()
}

/// A number field with the caption it has in the stacked layout.
fn captioned(caption: String, field: NumberField) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .mb(u(2.))
                .truncate()
                .font_px(11.)
                .text_color(theme::subdued())
                .child(caption),
        )
        .child(field)
}

fn row(
    index: usize,
    filter: &ParametricFilter,
    selected: &Entity<SelectedBand>,
    wide: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let n = index + 1;
    // Selecting when the focus arrives, not while it stays: the curve may select another band.
    let focus = window.use_keyed_state(("eq-row-focus", index), cx, |_, cx| {
        (cx.focus_handle(), false)
    });
    let (handle, had): (FocusHandle, bool) = focus.read(cx).clone();
    let has = handle.contains_focused(window, cx);
    if has != had {
        focus.update(cx, |focus, _| focus.1 = has);
        if has {
            select_band(selected, Some(index), cx);
        }
    }
    let is_selected = selected.read(cx).0 == Some(index);
    let enabled = filter.enabled;

    let number = div()
        .w(u(NUMBER))
        .flex_none()
        .bold()
        .tabular()
        .child(n.to_string());
    let enable = div().w(u(ENABLE)).flex_none().child(
        Switch::new(
            ("eq-enabled", index),
            label_n("equalizer.parametric.activeLabel", n),
            enabled,
        )
        .on_change(move |on, _, cx| {
            let change = FilterPatch {
                enabled: Some(on),
                ..FilterPatch::default()
            };
            patch(index, change, cx);
        }),
    );
    let kind = div()
        .flex_1()
        .min_w_0()
        .child(kind_select(index, filter.kind));
    let removed = selected.clone();
    let remove = div().w(u(REMOVE)).flex_none().flex().justify_end().child(
        IconButton::new(
            ("eq-remove", index),
            Icon::Trash2,
            label_n("equalizer.parametric.remove", n),
        )
        .size(28.)
        .icon_size(16.)
        .on_click(move |_, _, cx| {
            change_equalizer(cx, |settings, _| remove_filter(settings, index));
            select_band(&removed, None, cx);
        }),
    );
    let [frequency, gain, q] = numbers(index, filter);
    let line = || div().flex().items_center().gap(u(8.));
    let body = if wide {
        line()
            .child(number)
            .child(enable)
            .child(kind.min_w(u(KIND_MIN)))
            .child(div().w(u(FREQUENCY)).flex_none().child(frequency))
            .child(div().w(u(GAIN)).flex_none().child(gain))
            .child(div().w(u(Q)).flex_none().child(q))
            .child(remove)
    } else {
        div()
            .flex()
            .flex_col()
            .gap(u(6.))
            .child(line().child(number).child(enable).child(kind).child(remove))
            .child(
                div()
                    .flex()
                    .gap(u(8.))
                    .child(captioned(
                        t("equalizer.parametric.frequencyShort"),
                        frequency,
                    ))
                    .child(captioned(t("equalizer.parametric.gainShort"), gain))
                    .child(captioned("Q".to_owned(), q)),
            )
    };

    let clicked = selected.clone();
    div()
        .id(("eq-row", index))
        .role(Role::Row)
        .track_focus(&handle)
        .relative()
        .px(u(8.))
        .py(u(6.))
        .rounded(u(6.))
        .bg(theme::surface())
        .when(!enabled, |this| this.text_color(theme::subdued()))
        .capture_any_mouse_down(move |_, _, cx| select_band(&clicked, Some(index), cx))
        .child(body)
        .when(is_selected, |this| {
            this.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .rounded(u(6.))
                    .border_2()
                    .border_color(cx.accent().base),
            )
        })
}

fn header_row() -> Div {
    let cell = |width: f32| div().w(u(width)).flex_none().truncate();
    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .px(u(8.))
        .mb(u(6.))
        .type_xs()
        .text_color(theme::subdued())
        .child(cell(NUMBER).child("#"))
        .child(cell(ENABLE).child(t("equalizer.parametric.active")))
        .child(
            div()
                .flex_1()
                .min_w(u(KIND_MIN))
                .truncate()
                .child(t("equalizer.parametric.type")),
        )
        .child(
            cell(FREQUENCY)
                .text_right()
                .child(t("equalizer.parametric.frequencyShort")),
        )
        .child(
            cell(GAIN)
                .text_right()
                .child(t("equalizer.parametric.gainShort")),
        )
        .child(cell(Q).text_right().child("Q"))
        .child(cell(REMOVE))
}

/// Reads and changes the bands of the settings. `width` is that of the table in design pixels.
pub fn parametric_table(
    selected: &Entity<SelectedBand>,
    width: f32,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let EqMode::Parametric { filters } = &cx.settings().dsp.eq.mode else {
        return div();
    };
    let filters = filters.clone();
    let wide = width >= WIDE;
    let count = filters.len();
    let rows: Vec<_> = filters
        .iter()
        .enumerate()
        .map(|(index, filter)| row(index, filter, selected, wide, window, cx))
        .collect();

    let added = selected.clone();
    let add = Button::new("eq-add", t("equalizer.parametric.add"))
        .secondary()
        .size(ButtonSize::Sm)
        .icon(icon(Icon::Plus).size(16.))
        .disabled(count >= MAX_PARAMETRIC_FILTERS)
        .on_click(move |_, _, cx| {
            let index = change_equalizer(cx, |settings, _| {
                add_filter(settings, FilterPatch::default())
            });
            if index.is_some() {
                select_band(&added, index, cx);
            }
        });
    let counted = t_with(
        "equalizer.parametric.count",
        &[
            ("count", count.into()),
            ("max", MAX_PARAMETRIC_FILTERS.into()),
        ],
    );
    let name = SharedString::from(t("equalizer.modes.parametric"));

    div()
        .child(
            div()
                .id("eq-table")
                .role(Role::Table)
                .aria_label(name)
                .when(wide, |this| this.child(header_row()))
                .child(div().flex().flex_col().gap(u(4.)).children(rows)),
        )
        .when(filters.is_empty(), |this| {
            this.child(
                div()
                    .px(u(8.))
                    .py(u(12.))
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(t("equalizer.parametric.empty")),
            )
        })
        .child(
            div()
                .mt(u(12.))
                .flex()
                .items_center()
                .gap(u(12.))
                .child(add)
                .child(
                    div()
                        .font_px(13.)
                        .tabular()
                        .text_color(theme::subdued())
                        .child(counted),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_peaks_and_shelves_have_a_gain() {
        let with_gain: Vec<bool> = KINDS.into_iter().map(has_gain).collect();
        assert_eq!(with_gain, [true, true, true, false, false, false]);
    }
}
