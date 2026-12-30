//! Maths of the listening calendar and the weekday/hour heatmap. Day numbers are days since
//! 1970-01-01 in local time, as the history stores them. Weekday and month names are texts and
//! come from the UI.

use chrono::{Datelike, Local, NaiveDate, TimeZone};

use super::DayStat;
use super::ranges::{StatsRange, local_date_in, range_bounds_in};

/// At most this many weeks: a year, like a contribution graph.
pub const CALENDAR_WEEKS: i64 = 53;

/// Days between 0001-01-01 (day 1 of chrono) and 1970-01-01.
const EPOCH_FROM_CE: i64 = 719_163;

/// The cell of the heatmap with the most listening time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeakCell {
    /// Monday = 0.
    pub day: usize,
    pub hour: usize,
    pub ms: u64,
}

/// `None` for an empty heatmap; on ties the first cell wins.
pub fn peak_cell(heatmap: &[[u64; 24]; 7]) -> Option<PeakCell> {
    let mut best: Option<PeakCell> = None;
    for (day, row) in heatmap.iter().enumerate() {
        for (hour, &ms) in row.iter().enumerate() {
            if ms > 0 && best.is_none_or(|b| ms > b.ms) {
                best = Some(PeakCell { day, hour, ms });
            }
        }
    }
    best
}

/// Day number of a local date.
pub fn local_day_number(date: NaiveDate) -> i64 {
    i64::from(date.num_days_from_ce()) - EPOCH_FROM_CE
}

/// The date of a day number, for formatting.
pub fn date_of_day(day: i64) -> Option<NaiveDate> {
    i32::try_from(day.checked_add(EPOCH_FROM_CE)?)
        .ok()
        .and_then(NaiveDate::from_num_days_from_ce_opt)
}

/// Monday = 0 … Sunday = 6. Day 0 (1 January 1970) was a Thursday.
pub fn weekday_of(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CalendarDay {
    pub day: i64,
    pub played_ms: u64,
    /// Outside the shown range (padding of the first week, days after the last one).
    pub outside: bool,
}

/// Week columns (Monday first) from `from_day` to `to_day` (both included), capped to the last
/// [`CALENDAR_WEEKS`] weeks.
pub fn calendar_weeks(daily: &[DayStat], from_day: i64, to_day: i64) -> Vec<[CalendarDay; 7]> {
    let start = from_day.max(to_day - weekday_of(to_day) as i64 - (CALENDAR_WEEKS - 1) * 7);
    let first_monday = start - weekday_of(start) as i64;
    let mut weeks = Vec::new();
    let mut monday = first_monday;
    while monday <= to_day {
        weeks.push(std::array::from_fn(|i| {
            let day = monday + i as i64;
            // `daily` is ascending.
            let played_ms = daily
                .binary_search_by_key(&day, |d| d.day)
                .map_or(0, |index| daily[index].played_ms);
            CalendarDay {
                day,
                played_ms,
                outside: day < start || day > to_day,
            }
        }));
        monday += 7;
    }
    weeks
}

/// First and last day of a range for the calendar: it never reaches past today, and "all time"
/// starts at the first listening day.
pub fn calendar_days(range: StatsRange, daily: &[DayStat], now_ms: i64) -> (i64, i64) {
    calendar_days_in(&Local, range, daily, now_ms)
}

pub fn calendar_days_in<Tz: TimeZone>(
    tz: &Tz,
    range: StatsRange,
    daily: &[DayStat],
    now_ms: i64,
) -> (i64, i64) {
    let bounds = range_bounds_in(tz, range, now_ms);
    let day_of = |ms| local_day_number(local_date_in(tz, ms));
    let to_day = day_of(now_ms).min(day_of(bounds.to - 1));
    let from_day = if bounds.from == 0 {
        daily.first().map_or(to_day, |d| d.day)
    } else {
        day_of(bounds.from)
    };
    (from_day, to_day)
}

/// The month (1 to 12) to write above each week column: set where a week's first day in range
/// falls into another month than that of the week before.
pub fn month_labels(weeks: &[[CalendarDay; 7]]) -> Vec<Option<u32>> {
    let month = |week: &[CalendarDay; 7]| {
        let first = week.iter().find(|d| !d.outside).unwrap_or(&week[0]);
        date_of_day(first.day).map(|date| date.month())
    };
    let mut previous = None;
    weeks
        .iter()
        .map(|week| {
            let current = month(week);
            let label = if current != previous { current } else { None };
            previous = current;
            label
        })
        .collect()
}

/// The largest listening time of the days in range (the scale of the calendar shades) and how many
/// of them had any listening.
pub fn calendar_totals(weeks: &[[CalendarDay; 7]]) -> (u64, usize) {
    let shown = move || weeks.iter().flatten().filter(|d| !d.outside);
    (
        shown().map(|d| d.played_ms).max().unwrap_or(0),
        shown().filter(|d| d.played_ms > 0).count(),
    )
}

/// Level of a value next to the largest one: nothing (0), then four shades of the accent. A square
/// root keeps quiet cells apart from empty ones.
pub fn heat_level(value: u64, max: u64) -> u8 {
    if value == 0 || max == 0 {
        return 0;
    }
    let r = (value as f64 / max as f64).sqrt();
    if r > 0.75 {
        4
    } else if r > 0.5 {
        3
    } else if r > 0.25 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ranges::test_zone::BERLIN;

    fn day(y: i32, m: u32, d: u32) -> i64 {
        local_day_number(NaiveDate::from_ymd_opt(y, m, d).unwrap())
    }

    #[test]
    fn numbers_local_days_like_the_history_and_knows_their_weekday() {
        let saturday = day(2026, 10, 17);
        assert_eq!(weekday_of(saturday), 5);
        assert_eq!(day(2026, 10, 18) - saturday, 1);
        assert_eq!(day(1970, 1, 1), 0);
        assert_eq!(date_of_day(saturday), NaiveDate::from_ymd_opt(2026, 10, 17));
        assert_eq!(weekday_of(-1), 2); // 31 December 1969 was a Wednesday.
    }

    #[test]
    fn lays_out_monday_first_weeks_and_marks_days_outside_the_range() {
        let saturday = day(2026, 10, 17);
        let daily = [DayStat {
            day: saturday,
            played_ms: 60_000,
        }];
        let weeks = calendar_weeks(&daily, saturday - 13, saturday);
        assert_eq!(weeks.len(), 3);
        assert_eq!(weekday_of(weeks[0][0].day), 0);
        let last = weeks[2];
        assert_eq!(
            last[5],
            CalendarDay {
                day: saturday,
                played_ms: 60_000,
                outside: false,
            }
        );
        assert!(last[6].outside, "Sunday is still to come");
        assert!(weeks[0][0].outside, "before the range");
        assert_eq!(calendar_totals(&weeks), (60_000, 1));
    }

    #[test]
    fn shows_at_most_a_year() {
        let today = day(2026, 10, 17);
        assert_eq!(calendar_weeks(&[], 0, today).len() as i64, CALENDAR_WEEKS);
    }

    #[test]
    fn labels_each_month_once() {
        let weeks = calendar_weeks(&[], day(2026, 9, 14), day(2026, 10, 17));
        assert_eq!(month_labels(&weeks), [Some(9), None, None, Some(10), None]);
    }

    #[test]
    fn the_calendar_stops_today_and_all_time_starts_at_the_first_day() {
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 17)
            .and_then(|d| d.and_hms_opt(12, 0, 0))
            .unwrap()
            .and_utc()
            .timestamp_millis();
        let today = day(2026, 10, 17);
        assert_eq!(
            calendar_days_in(&BERLIN, StatsRange::Year(2026), &[], now),
            (day(2026, 1, 1), today)
        );
        assert_eq!(
            calendar_days_in(&BERLIN, StatsRange::Year(2025), &[], now),
            (day(2025, 1, 1), day(2025, 12, 31))
        );
        let daily = [DayStat {
            day: day(2026, 3, 1),
            played_ms: 1,
        }];
        assert_eq!(
            calendar_days_in(&BERLIN, StatsRange::All, &daily, now),
            (day(2026, 3, 1), today)
        );
        assert_eq!(
            calendar_days_in(&BERLIN, StatsRange::All, &[], now),
            (today, today)
        );
    }

    #[test]
    fn grades_cells_in_five_steps() {
        assert_eq!(heat_level(0, 100), 0);
        assert_eq!(heat_level(1, 100), 1);
        assert_eq!(heat_level(30, 100), 3);
        assert_eq!(heat_level(100, 100), 4);
    }

    #[test]
    fn the_first_peak_wins() {
        let mut heatmap = [[0; 24]; 7];
        assert_eq!(peak_cell(&heatmap), None);
        heatmap[2][5] = 10;
        heatmap[4][1] = 10;
        assert_eq!(
            peak_cell(&heatmap),
            Some(PeakCell {
                day: 2,
                hour: 5,
                ms: 10
            })
        );
    }
}
