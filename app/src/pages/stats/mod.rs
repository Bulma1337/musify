//! What was heard, when and how often: totals, top lists, calendar, heatmap, months and the way
//! to the Recaps.

mod charts;
mod top_list;

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Role, SharedString, Window, div};
use musify_core::history::ranges::{StatsRange, local_year, range_key, year_tabs};
use musify_core::history::{Discoveries, Streak, Summary};
use musify_core::i18n::format::{DateStyle, format_day_number, format_number};
use musify_core::i18n::{t, t_with};
use musify_core::recap::insights::{days_and_hours, minutes_of};
use musify_ui::*;

use self::charts::{Charts, calendar, day_of, heatmap, month_bars, x_scroll};
use self::top_list::{TopKind, top_list};
use crate::media::*;
use crate::pages::recap::recap_year_card;
use crate::state::{self, data};

/// Entries per top list.
const TOP: u32 = 10;

pub struct StatsPage {
    scroll: Scroll,
    range: StatsRange,
    /// Which top lists show all their rows, in the order of [`TopKind::ALL`].
    expanded: [bool; 4],
    charts: Option<Rc<Charts>>,
}

impl StatsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            range: StatsRange::default(),
            expanded: [false; 4],
            charts: None,
        }
    }
}

impl Render for StatsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = chrono::Local::now().timestamp_millis();
        let width = page_width(&self.scroll, window, cx);
        // Without the padding on both sides.
        let content = (width - 48.).max(0.);
        let viewport = window.viewport_size().width / upx(1., window);

        let years = data::history_years(cx).data;
        let years: &[i32] = years.as_deref().map_or(&[], Vec::as_slice);
        let tabs = self.tabs(local_year(now), years, window, cx);
        let body = self.body(now, content, viewport, window, cx);
        let recaps = recaps(years, content, viewport, window, cx);

        let page = div()
            .flex()
            .flex_col()
            .gap(u(24.))
            .px(u(24.))
            .pt(u(64.))
            .pb(u(40.))
            .type_px(14., 21.)
            .child(
                div()
                    .child(div().type_3xl().extrabold().tight().child(t("stats.title")))
                    .child(
                        div()
                            .text_color(theme::subdued())
                            .child(t("stats.subtitle")),
                    ),
            )
            .child(tabs)
            .children(body)
            .children(recaps);

        scroll_area("stats", &self.scroll).child(page)
    }
}

impl StatsPage {
    fn tabs(
        &self,
        current_year: i32,
        years: &[i32],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let mut row = div()
            .id("stats-tabs")
            .aria_label(SharedString::from(t("stats.rangeLabel")))
            .flex()
            .gap(u(8.))
            .pb(u(4.));
        for range in ranges(current_year, years) {
            let label = match range {
                StatsRange::Weeks4 => t("stats.range.weeks4"),
                StatsRange::Months6 => t("stats.range.months6"),
                StatsRange::Year(year) => year.to_string(),
                StatsRange::All => t("stats.range.all"),
            };
            let selected = range == self.range;
            let id = SharedString::from(format!("stats-range-{}", range_key(range)));
            let state = Interaction::new(id.clone(), window, cx);
            let tab = state
                .track(div().id(id))
                .role(Role::Button)
                .aria_selected(selected)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(u(32.))
                .px(u(16.))
                .rounded_full()
                .type_sm()
                .medium()
                .cursor_pointer()
                .map(|this| {
                    if selected {
                        this.bg(theme::text()).text_color(theme::black(1.))
                    } else {
                        this.bg(mix(theme::highlight(), theme::press(), state.hover))
                            .text_color(theme::text())
                    }
                })
                .children(state.ring(999., cx))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.range != range {
                        this.range = range;
                        this.expanded = [false; 4];
                        cx.notify();
                    }
                }));
            row = row.child(tab);
        }
        // The row lives in a plain box, so that it can be wider than the page.
        x_scroll("stats-ranges", div().child(row))
    }

    /// The numbers and charts of the chosen range, or why there are none. Each part is one child
    /// of the page.
    fn body(
        &mut self,
        now: i64,
        content: f32,
        viewport: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let query = data::stats(self.range, TOP, cx);
        let Some(summary) = query.data.clone() else {
            let part = match query.failed() {
                Some(error) => div()
                    .text_color(theme::subdued())
                    .child(data::error_text(error)),
                None => div()
                    .h(u(256.))
                    .center()
                    .text_color(theme::subdued())
                    .child(Spinner::new(32.)),
            };
            return vec![part.into_any_element()];
        };
        if summary.plays == 0 {
            return vec![empty().into_any_element()];
        }

        let today = day_of(now);
        let charts = match &self.charts {
            Some(charts) if charts.is_for(&summary, self.range, today) => charts.clone(),
            _ => {
                let charts = Rc::new(Charts::new(summary.clone(), self.range, now));
                self.charts = Some(charts.clone());
                charts
            }
        };
        let accent = cx.accent();
        let mut parts = vec![
            tiles(&summary, content).into_any_element(),
            highlights(&summary, self.range, content, viewport, cx).into_any_element(),
            self.top_lists(&summary, content, window, cx)
                .into_any_element(),
            card(t("stats.calendarTitle"))
                .child(calendar(&charts, accent.base))
                .into_any_element(),
            card(t("stats.heatmapTitle"))
                .child(heatmap(&charts, accent.base))
                .into_any_element(),
        ];
        if charts.has_months() {
            parts.push(
                card(t("stats.monthsTitle"))
                    .child(month_bars(&charts, accent))
                    .into_any_element(),
            );
        }
        parts
    }

    fn top_lists(
        &self,
        summary: &Arc<Summary>,
        content: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let columns = if content >= 768. { 2 } else { 1 };
        let width = column_width(content, columns, 16.);
        let context_id = format!("stats:{}", range_key(self.range));
        let page = cx.entity();
        let mut lists = Vec::new();
        for (i, kind) in TopKind::ALL.into_iter().enumerate() {
            let page = page.clone();
            let toggle = move |cx: &mut App| {
                page.update(cx, |this, cx| {
                    this.expanded[i] = !this.expanded[i];
                    cx.notify();
                });
            };
            lists.push(top_list(
                kind,
                summary,
                self.expanded[i],
                width,
                &context_id,
                toggle,
                window,
                cx,
            ));
        }
        grid(lists, columns, 16.)
    }
}

/// The tabs, in order.
fn ranges(current_year: i32, history_years: &[i32]) -> Vec<StatsRange> {
    let years = year_tabs(current_year, history_years);
    [StatsRange::Weeks4, StatsRange::Months6]
        .into_iter()
        .chain(years.into_iter().map(StatsRange::Year))
        .chain([StatsRange::All])
        .collect()
}

/// Width of one of `columns` equal columns with `gap` between them.
fn column_width(width: f32, columns: usize, gap: f32) -> f32 {
    let columns = columns.max(1);
    ((width - gap * (columns - 1) as f32) / columns as f32).max(0.)
}

/// Rows of `columns` items; the items of a row are equally high.
fn grid(items: Vec<AnyElement>, columns: usize, gap: f32) -> Div {
    let mut items = items.into_iter().peekable();
    let mut grid = div().flex().flex_col().gap(u(gap));
    while items.peek().is_some() {
        let row = items.by_ref().take(columns.max(1));
        grid = grid.child(div().flex().gap(u(gap)).children(row));
    }
    grid
}

/// A box with a heading.
fn card(title: String) -> Div {
    div()
        .min_w_0()
        .rounded(u(8.))
        .bg(theme::elevated())
        .p(u(16.))
        .child(div().mb(u(12.)).type_lg().bold().tight().child(title))
}

fn tile(width: f32, value: u64, label: &str, hint: Option<String>) -> AnyElement {
    div()
        .w(u(width))
        .flex_none()
        .rounded(u(8.))
        .bg(theme::elevated())
        .p(u(16.))
        .child(
            div()
                .truncate()
                .type_3xl()
                .extrabold()
                .tight()
                .tabular()
                .child(format_number(value as f64)),
        )
        .child(div().type_sm().text_color(theme::subdued()).child(t(label)))
        .children(hint.map(|hint| {
            div()
                .mt(u(4.))
                .type_xs()
                .text_color(theme::muted())
                .child(hint)
        }))
        .into_any_element()
}

/// "That is 2 days and 3 hours without a break", from one hour on.
fn minutes_hint(played_ms: u64) -> Option<String> {
    let (days, hours) = days_and_hours(played_ms);
    if days > 0 {
        Some(t_with(
            "stats.minutesHint",
            &[("days", days.into()), ("hours", hours.into())],
        ))
    } else {
        (hours > 0).then(|| t_with("stats.minutesHintHours", &[("hours", hours.into())]))
    }
}

fn tiles(summary: &Summary, content: f32) -> Div {
    let columns = if content >= 672. { 4 } else { 2 };
    let width = column_width(content, columns, 12.);
    let hint = minutes_hint(summary.played_ms);
    let tiles = vec![
        tile(width, minutes_of(summary.played_ms), "stats.minutes", hint),
        tile(width, summary.plays, "stats.plays", None),
        tile(width, summary.distinct_tracks, "stats.tracks", None),
        tile(width, summary.active_days, "stats.activeDays", None),
    ];
    grid(tiles, columns, 12.)
}

/// A card with an icon, a label, a large value and a small line.
fn highlight_card(
    width: f32,
    sign: Icon,
    label: &str,
    value: String,
    line: Option<String>,
    cx: &App,
) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(u(16.))
        .w(u(width))
        .rounded(u(8.))
        .bg(theme::elevated())
        .p(u(16.))
        .child(
            div()
                .flex_none()
                .text_color(cx.accent().base)
                .child(icon(sign).size(32.).stroke(1.5)),
        )
        .child(
            div()
                .min_w_0()
                .child(div().type_sm().text_color(theme::subdued()).child(t(label)))
                .child(div().type_2xl().extrabold().tight().child(value))
                .children(line.map(|line| {
                    div()
                        .truncate()
                        .type_xs()
                        .text_color(theme::muted())
                        .child(line)
                })),
        )
        .into_any_element()
}

/// "8 Dec 2026 – 14 Dec 2026"; nothing without a streak.
fn streak_days(streak: Streak) -> Option<String> {
    (streak.days > 0).then(|| {
        let start = format_day_number(streak.start_day, DateStyle::Medium);
        let end = format_day_number(streak.end_day, DateStyle::Medium);
        format!("{start} – {end}")
    })
}

/// The longest streak and, unless the range is all time, what was new.
fn highlights(summary: &Summary, range: StatsRange, content: f32, viewport: f32, cx: &App) -> Div {
    let columns = if viewport >= 768. { 2 } else { 1 };
    let width = column_width(content, columns, 12.);
    let streak = summary.longest_streak;
    let mut cards = vec![highlight_card(
        width,
        Icon::Flame,
        "stats.streak",
        t_with("stats.streakDays", &[("count", streak.days.into())]),
        streak_days(streak),
        cx,
    )];
    // Over all time everything was new once.
    if range != StatsRange::All {
        let Discoveries {
            tracks, artists, ..
        } = &summary.discoveries;
        cards.push(highlight_card(
            width,
            Icon::Sparkles,
            "stats.discoveries",
            t_with("stats.discoveryTracks", &[("count", (*tracks).into())]),
            Some(t_with(
                "stats.discoveryArtists",
                &[("count", (*artists).into())],
            )),
            cx,
        ));
    }
    grid(cards, columns, 12.)
}

/// Nothing was played in the range (skips alone don't count).
fn empty() -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(u(4.))
        .py(u(80.))
        .text_center()
        .child(div().type_xl().bold().child(t("stats.emptyTitle")))
        .child(
            div()
                .w_full()
                .max_w(u(448.))
                .text_color(theme::subdued())
                .child(t("stats.emptyText")),
        )
}

/// A tile for every year with history, newest first.
fn recaps(
    years: &[i32],
    content: f32,
    viewport: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement + use<>> {
    if years.is_empty() {
        return None;
    }
    let columns = if viewport >= 1280. {
        4
    } else if viewport >= 768. {
        3
    } else {
        2
    };
    let width = column_width(content, columns, 12.);
    let mut newest_first = years.to_vec();
    newest_first.sort_unstable_by(|a, b| b.cmp(a));
    let cards: Vec<AnyElement> = newest_first
        .into_iter()
        .map(|year| {
            div()
                .w(u(width))
                .flex_none()
                .child(recap_year_card(year, width, window, cx))
                .into_any_element()
        })
        .collect();
    let title = SharedString::from(t("stats.recapTitle"));
    Some(
        div()
            .id("stats-recaps")
            .role(Role::Region)
            .aria_label(title.clone())
            .child(div().mb(u(12.)).type_2xl().bold().tight().child(title))
            .child(grid(cards, columns, 12.)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_hold_the_years_between_the_short_ranges_and_all_time() {
        assert_eq!(
            ranges(2026, &[2024, 2026]),
            [
                StatsRange::Weeks4,
                StatsRange::Months6,
                StatsRange::Year(2026),
                StatsRange::Year(2024),
                StatsRange::All,
            ]
        );
    }

    #[test]
    fn columns_share_the_width() {
        assert_eq!(column_width(508., 2, 12.), 248.);
        assert_eq!(column_width(508., 1, 12.), 508.);
    }
}
