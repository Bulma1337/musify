//! The listening calendar, the weekday/hour heatmap and the monthly bars, all plain boxes.

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{Corners, Div, ElementId, Hsla, Role, SharedString, Stateful, div};
use musify_core::history::heatmap::{
    CalendarDay, calendar_days, calendar_totals, calendar_weeks, heat_level, local_day_number,
    month_labels, peak_cell,
};
use musify_core::history::months::fill_months;
use musify_core::history::ranges::{StatsRange, local_date};
use musify_core::history::{MonthStat, Summary};
use musify_core::i18n::format::{
    DateStyle, NameStyle, format_day_number, format_number, month_name, weekday_name,
};
use musify_core::i18n::{t, t_with};
use musify_core::recap::insights::minutes_of;
use musify_ui::tooltip::tip_view;
use musify_ui::*;

/// Edge of a square and the space between two, in design pixels.
const CELL: f32 = 12.;
const GAP: f32 = 3.;
/// Height of the line with the months or hours above the squares.
const HEAD: f32 = 16.;
/// Height of the area of the monthly bars.
const BARS: f32 = 128.;

/// What the charts show, computed once for a summary.
pub(super) struct Charts {
    summary: Arc<Summary>,
    range: StatsRange,
    /// The day it was computed: the calendar ends today.
    today: i64,
    weeks: Vec<[CalendarDay; 7]>,
    months_above: Vec<Option<u32>>,
    busiest_day: u64,
    active_days: usize,
    busiest_hour: u64,
    months: Vec<MonthStat>,
}

pub(super) fn day_of(now_ms: i64) -> i64 {
    local_day_number(local_date(now_ms))
}

impl Charts {
    pub(super) fn new(summary: Arc<Summary>, range: StatsRange, now_ms: i64) -> Self {
        let (from, to) = calendar_days(range, &summary.daily, now_ms);
        let weeks = calendar_weeks(&summary.daily, from, to);
        let months_above = month_labels(&weeks);
        let (busiest_day, active_days) = calendar_totals(&weeks);
        let busiest_hour = summary.heatmap.iter().flatten().copied().max().unwrap_or(0);
        let months = fill_months(&summary.months);
        Self {
            today: day_of(now_ms),
            summary,
            range,
            weeks,
            months_above,
            busiest_day,
            active_days,
            busiest_hour,
            months,
        }
    }

    /// Whether it still shows this data.
    pub(super) fn is_for(&self, summary: &Arc<Summary>, range: StatsRange, today: i64) -> bool {
        Arc::ptr_eq(&self.summary, summary) && self.range == range && self.today == today
    }

    /// Monthly bars only make sense with more than one month of listening.
    pub(super) fn has_months(&self) -> bool {
        self.summary.months.len() >= 2
    }
}

fn level_color(level: u8, accent: Hsla) -> Hsla {
    match level {
        0 => theme::highlight(),
        1 => accent.opacity(0.3),
        2 => accent.opacity(0.55),
        3 => accent.opacity(0.8),
        _ => accent,
    }
}

fn square(level: u8, accent: Hsla) -> Div {
    div()
        .flex_none()
        .size(u(CELL))
        .rounded(u(3.))
        .border_1()
        .border_color(theme::white(0.05))
        .bg(level_color(level, accent))
}

/// A square with a tooltip; its text is only made when it is shown.
fn cell(
    id: impl Into<ElementId>,
    level: u8,
    accent: Hsla,
    text: impl Fn() -> String + 'static,
) -> Stateful<Div> {
    square(level, accent)
        .id(id)
        .tooltip(move |_, cx| tip_view(text().into(), cx))
}

/// The first column: a weekday name beside every other row.
fn weekday_column() -> Div {
    let labels = (0..7u32).map(|day| {
        let name = (day % 2 == 0).then(|| weekday_name(day, NameStyle::Short));
        div()
            .h(u(CELL))
            .pr(u(8.))
            .type_px(11., 12.)
            .whitespace_nowrap()
            .text_color(theme::subdued())
            .children(name)
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(u(GAP))
        .child(div().h(u(HEAD)))
        .children(labels)
}

/// A column of squares with room for a label above it that may be wider than the column.
fn column(head: Option<String>) -> Div {
    let head = head.map(|text| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .whitespace_nowrap()
            .type_px(11., 16.5)
            .text_color(theme::subdued())
            .child(text)
    });
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(u(CELL))
        .gap(u(GAP))
        .child(div().relative().h(u(HEAD)).children(head))
}

/// Content that scrolls sideways when it does not fit; the wheel stays with the page.
pub(super) fn x_scroll(id: &'static str, content: Div) -> Stateful<Div> {
    let mut area = div().id(id).flex().w_full().min_w_0().overflow_x_scroll();
    area.style().restrict_scroll_to_axis = Some(true);
    area.child(content.flex_none())
}

/// The line below a chart: what it says, and the scale of the shades.
fn caption(text: String, accent: Hsla) -> Div {
    let legend = div()
        .flex()
        .items_center()
        .gap(u(4.))
        .type_xs()
        .child(div().mr(u(4.)).child(t("stats.less")))
        .children((0..5u8).map(|level| square(level, accent)))
        .child(div().ml(u(4.)).child(t("stats.more")));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(u(8.))
        .type_sm()
        .text_color(theme::subdued())
        .child(text)
        .child(legend)
}

fn figure(id: &'static str, label: String, chart: Stateful<Div>, caption: Div) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Region)
        .aria_label(SharedString::from(label))
        .flex()
        .flex_col()
        .gap(u(12.))
        .child(chart)
        .child(caption)
}

/// One square per day, a column per week (at most the last year).
pub(super) fn calendar(charts: &Charts, accent: Hsla) -> Stateful<Div> {
    let max = charts.busiest_day;
    let weeks = charts.weeks.iter().enumerate().map(|(w, week)| {
        let month = charts.months_above.get(w).copied().flatten();
        let head = month.map(|month| month_name(month, NameStyle::Short));
        column(head).children(week.iter().enumerate().map(|(i, day)| {
            if day.outside {
                return div().size(u(CELL)).into_any_element();
            }
            let CalendarDay { day, played_ms, .. } = *day;
            let level = heat_level(played_ms, max);
            cell(("stats-day", w * 7 + i), level, accent, move || {
                let date = format_day_number(day, DateStyle::Medium);
                t_with(
                    "stats.calendarCell",
                    &[
                        ("date", date.into()),
                        ("minutes", minutes_of(played_ms).into()),
                    ],
                )
            })
            .into_any_element()
        }))
    });
    let grid = div()
        .flex()
        .gap(u(GAP))
        .pb(u(4.))
        .child(weekday_column())
        .children(weeks);
    let summary = t_with(
        "stats.calendarSummary",
        &[("count", charts.active_days.into())],
    );
    figure(
        "stats-calendar",
        t("stats.calendarTitle"),
        x_scroll("stats-calendar-scroll", grid),
        caption(summary, accent),
    )
}

/// Listening time by weekday and hour of the day, 7 × 24 squares.
pub(super) fn heatmap(charts: &Charts, accent: Hsla) -> Stateful<Div> {
    let heatmap = &charts.summary.heatmap;
    let max = charts.busiest_hour;
    let hours = (0..24usize).map(|hour| {
        let head = (hour % 6 == 0).then(|| hour.to_string());
        column(head).children(heatmap.iter().enumerate().map(|(day, row)| {
            let ms = row[hour];
            let level = heat_level(ms, max);
            cell(("stats-hour", day * 24 + hour), level, accent, move || {
                let name = weekday_name(day as u32, NameStyle::Long);
                t_with(
                    "stats.heatmapCell",
                    &[
                        ("day", name.into()),
                        ("hour", hour.into()),
                        ("minutes", minutes_of(ms).into()),
                    ],
                )
            })
        }))
    });
    let grid = div()
        .flex()
        .gap(u(GAP))
        .child(weekday_column())
        .children(hours);
    let peak = match peak_cell(heatmap) {
        Some(peak) => {
            let day = weekday_name(peak.day as u32, NameStyle::Long);
            t_with(
                "stats.heatmapPeak",
                &[("day", day.into()), ("hour", peak.hour.into())],
            )
        }
        None => t("stats.heatmapEmpty"),
    };
    figure(
        "stats-heatmap",
        t("stats.heatmapTitle"),
        x_scroll("stats-heatmap-scroll", grid),
        caption(peak, accent),
    )
}

/// "2026-03" as year and month.
fn year_month(key: &str) -> (&str, u32) {
    match key.split_once('-') {
        Some((year, month)) => (year, month.parse().unwrap_or(0)),
        None => (key, 0),
    }
}

/// Height of a bar as a share of the largest; a month with any listening stays visible.
fn bar_share(played_ms: u64, max: u64) -> f32 {
    if played_ms == 0 || max == 0 {
        return 0.;
    }
    (played_ms as f32 / max as f32).max(0.03)
}

pub(super) fn month_bars(charts: &Charts, accent: Accent) -> Stateful<Div> {
    let max = charts.months.iter().map(|m| m.played_ms).max().unwrap_or(0);
    let top = Corners {
        top_left: 3.,
        top_right: 3.,
        ..Corners::default()
    };
    let bars = charts.months.iter().enumerate().map(|(i, month)| {
        let (year, number) = year_month(&month.month);
        let (year, played_ms) = (year.to_owned(), month.played_ms);
        let height = BARS * bar_share(played_ms, max);
        div()
            .id(("stats-month", i))
            .flex_1()
            .min_w_0()
            .h(u(height))
            .child(accent.layer_with(1., top))
            .tooltip(move |_, cx| {
                let name = format!("{} {year}", month_name(number, NameStyle::Short));
                let minutes = format_number(minutes_of(played_ms) as f64);
                let text = t_with(
                    "stats.monthCell",
                    &[("month", name.into()), ("minutes", minutes.into())],
                );
                tip_view(text.into(), cx)
            })
    });
    let names = charts.months.iter().map(|month| {
        let (_, number) = year_month(&month.month);
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_center()
            .child(month_name(number, NameStyle::Short))
    });
    div()
        .id("stats-months")
        .role(Role::Region)
        .aria_label(SharedString::from(t("stats.monthsChart")))
        .child(
            div()
                .flex()
                .items_end()
                .gap(u(6.))
                .h(u(BARS))
                .children(bars),
        )
        .child(
            div()
                .flex()
                .gap(u(6.))
                .mt(u(4.))
                .type_xs()
                .text_color(theme::subdued())
                .children(names),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_keep_a_visible_height() {
        assert_eq!(bar_share(0, 100), 0.);
        assert_eq!(bar_share(100, 100), 1.);
        assert_eq!(bar_share(1, 1000), 0.03);
        assert_eq!(bar_share(0, 0), 0.);
    }

    #[test]
    fn month_keys_are_split() {
        assert_eq!(year_month("2026-03"), ("2026", 3));
        assert_eq!(year_month("broken"), ("broken", 0));
    }
}
