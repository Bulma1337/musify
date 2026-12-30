//! Time ranges offered by the Stats page. Bounds are half-open `[from, to)` in Unix ms, in the
//! user's local calendar.
//!
//! All steps are calendar arithmetic on dates, never multiples of 24 hours, so days that are 23 or
//! 25 hours long (daylight saving) do not shift the bounds. The `_in` variants take the time zone,
//! which keeps the tests independent of the machine they run on.

use std::cmp::Reverse;

use chrono::{
    Datelike, Days, Local, Months, NaiveDate, NaiveTime, Offset as _, TimeDelta, TimeZone,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StatsRange {
    #[default]
    Weeks4,
    Months6,
    Year(i32),
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub from: i64,
    pub to: i64,
}

/// At most this many year tabs on the Stats page.
const MAX_YEAR_TABS: usize = 5;

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or(NaiveDate::MIN)
}

/// The local calendar date of a point in time.
pub fn local_date(ms: i64) -> NaiveDate {
    local_date_in(&Local, ms)
}

pub fn local_date_in<Tz: TimeZone>(tz: &Tz, ms: i64) -> NaiveDate {
    tz.timestamp_millis_opt(ms)
        .single()
        .map_or_else(epoch, |time| time.date_naive())
}

/// Minutes east of UTC at a point in time.
pub fn utc_offset_min_in<Tz: TimeZone>(tz: &Tz, ms: i64) -> i32 {
    tz.timestamp_millis_opt(ms)
        .single()
        .map_or(0, |time| time.offset().fix().local_minus_utc() / 60)
}

/// The start of a local day. Where a clock change skips midnight, the day starts at the first time
/// that exists; where midnight happens twice, at the first of them.
pub fn midnight_ms<Tz: TimeZone>(tz: &Tz, date: NaiveDate) -> i64 {
    let midnight = date.and_time(NaiveTime::MIN);
    // No clock change skips more than a few hours.
    for quarter in 0..=16 {
        let local = midnight + TimeDelta::minutes(15 * quarter);
        if let Some(time) = tz.from_local_datetime(&local).earliest() {
            return time.timestamp_millis();
        }
    }
    midnight.and_utc().timestamp_millis()
}

/// Bounds in the user's local calendar. They are aligned to local midnight so the same range keeps
/// the same cache key all day.
pub fn range_bounds(range: StatsRange, now_ms: i64) -> Bounds {
    range_bounds_in(&Local, range, now_ms)
}

pub fn range_bounds_in<Tz: TimeZone>(tz: &Tz, range: StatsRange, now_ms: i64) -> Bounds {
    let today = local_date_in(tz, now_ms);
    let tomorrow = midnight_ms(tz, today.succ_opt().unwrap_or(today));
    match range {
        StatsRange::Weeks4 => Bounds {
            from: midnight_ms(tz, today.checked_sub_days(Days::new(27)).unwrap_or(today)),
            to: tomorrow,
        },
        // Clamps to the end of a shorter month (31 August starts on 28 February) instead of
        // running over into the next one as Musify 1.x did.
        StatsRange::Months6 => Bounds {
            from: midnight_ms(
                tz,
                today.checked_sub_months(Months::new(6)).unwrap_or(today),
            ),
            to: tomorrow,
        },
        StatsRange::Year(year) => {
            let new_year =
                |y: i32| NaiveDate::from_ymd_opt(y, 1, 1).map_or(0, |date| midnight_ms(tz, date));
            Bounds {
                from: new_year(year),
                to: new_year(year.saturating_add(1)),
            }
        }
        StatsRange::All => Bounds {
            from: 0,
            to: tomorrow,
        },
    }
}

/// A stable name of the range ("weeks4", "year-2026"), for caches and player contexts.
pub fn range_key(range: StatsRange) -> String {
    match range {
        StatsRange::Weeks4 => "weeks4".into(),
        StatsRange::Months6 => "months6".into(),
        StatsRange::Year(year) => format!("year-{year}"),
        StatsRange::All => "all".into(),
    }
}

/// The years that get a tab: the current one and those with history, newest first, at most five.
pub fn year_tabs(current_year: i32, history_years: &[i32]) -> Vec<i32> {
    let mut years = history_years.to_vec();
    years.push(current_year);
    years.sort_unstable_by_key(|&year| Reverse(year));
    years.dedup();
    years.truncate(MAX_YEAR_TABS);
    years
}

/// The current local year at `now_ms`.
pub fn local_year(now_ms: i64) -> i32 {
    local_date(now_ms).year()
}

/// Unix ms of a local date and time, like `new Date(y, m - 1, d, h, min)`.
#[cfg(test)]
pub(crate) fn local_ms(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
    let local = NaiveDate::from_ymd_opt(y, m, d)
        .and_then(|date| date.and_hms_opt(h, min, 0))
        .unwrap();
    Local
        .from_local_datetime(&local)
        .earliest()
        .unwrap()
        .timestamp_millis()
}

/// A time zone with daylight saving for tests, independent of the machine: summer time from the
/// last Sunday of March to the last Sunday of October.
#[cfg(test)]
pub(crate) mod test_zone {
    use chrono::{
        Datelike, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta,
        TimeZone,
    };

    #[derive(Clone, Copy, Debug)]
    pub struct SummerZone {
        /// Hours east of UTC in winter.
        pub standard: i32,
        /// UTC hour of both clock changes.
        pub switch_utc_hour: u32,
    }

    /// Central Europe: clocks change at 01:00 UTC.
    pub const BERLIN: SummerZone = SummerZone {
        standard: 1,
        switch_utc_hour: 1,
    };

    /// Clocks jump from 00:00 to 01:00 in spring and repeat that hour in autumn.
    pub const MIDNIGHT: SummerZone = SummerZone {
        standard: 0,
        switch_utc_hour: 0,
    };

    fn offset(hours: i32) -> FixedOffset {
        FixedOffset::east_opt(hours * 3600).unwrap()
    }

    fn last_sunday(year: i32, month: u32) -> NaiveDate {
        // March and October both have 31 days.
        let last = NaiveDate::from_ymd_opt(year, month, 31).unwrap();
        last - TimeDelta::days(i64::from(last.weekday().num_days_from_sunday()))
    }

    impl TimeZone for SummerZone {
        type Offset = FixedOffset;

        fn from_offset(_: &FixedOffset) -> Self {
            BERLIN
        }

        fn offset_from_local_date(&self, local: &NaiveDate) -> LocalResult<FixedOffset> {
            self.offset_from_local_datetime(&local.and_time(NaiveTime::MIN))
        }

        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<FixedOffset> {
            // Summer time first: it is the earlier instant.
            let valid: Vec<FixedOffset> = [offset(self.standard + 1), offset(self.standard)]
                .into_iter()
                .filter(|candidate| {
                    let seconds = i64::from(candidate.local_minus_utc());
                    let utc = *local - TimeDelta::seconds(seconds);
                    self.offset_from_utc_datetime(&utc) == *candidate
                })
                .collect();
            match valid[..] {
                [] => LocalResult::None,
                [one] => LocalResult::Single(one),
                [first, second, ..] => LocalResult::Ambiguous(first, second),
            }
        }

        fn offset_from_utc_date(&self, utc: &NaiveDate) -> FixedOffset {
            self.offset_from_utc_datetime(&utc.and_time(NaiveTime::MIN))
        }

        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> FixedOffset {
            let change = |month| {
                last_sunday(utc.year(), month)
                    .and_hms_opt(self.switch_utc_hour, 0, 0)
                    .unwrap()
            };
            let summer = *utc >= change(3) && *utc < change(10);
            offset(self.standard + i32::from(summer))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_zone::{BERLIN, MIDNIGHT};
    use super::*;

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        NaiveDate::from_ymd_opt(y, m, d)
            .and_then(|date| date.and_hms_opt(h, min, 0))
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    /// Oct 17, 2026, 15:30 in Berlin (summer time).
    fn noon() -> i64 {
        utc(2026, 10, 17, 13, 30)
    }

    #[test]
    fn covers_four_weeks_up_to_the_end_of_today() {
        let b = range_bounds_in(&BERLIN, StatsRange::Weeks4, noon());
        assert_eq!(b.from, utc(2026, 9, 19, 22, 0));
        assert_eq!(b.to, utc(2026, 10, 17, 22, 0));
    }

    #[test]
    fn four_weeks_across_a_clock_change_still_start_at_midnight() {
        let b = range_bounds_in(&BERLIN, StatsRange::Weeks4, utc(2026, 11, 10, 12, 0));
        // 14 October 00:00 summer time, 11 November 00:00 winter time.
        assert_eq!(b.from, utc(2026, 10, 13, 22, 0));
        assert_eq!(b.to, utc(2026, 11, 10, 23, 0));
    }

    #[test]
    fn covers_six_calendar_months() {
        let b = range_bounds_in(&BERLIN, StatsRange::Months6, noon());
        assert_eq!(local_date_in(&BERLIN, b.from), date(2026, 4, 17));
        assert_eq!(b.from, utc(2026, 4, 16, 22, 0));
        assert_eq!(b.to, utc(2026, 10, 17, 22, 0));
    }

    #[test]
    fn six_months_include_the_whole_first_day_at_month_ends() {
        let start = |y, m, d| {
            let b = range_bounds_in(&BERLIN, StatsRange::Months6, utc(y, m, d, 12, 0));
            (local_date_in(&BERLIN, b.from), b.from)
        };
        assert_eq!(
            start(2026, 8, 31),
            (date(2026, 2, 28), utc(2026, 2, 27, 23, 0))
        );
        assert_eq!(start(2024, 8, 29).0, date(2024, 2, 29));
    }

    #[test]
    fn covers_a_calendar_year_in_local_time() {
        let b = range_bounds_in(&BERLIN, StatsRange::Year(2025), noon());
        assert_eq!(b.from, utc(2024, 12, 31, 23, 0));
        assert_eq!(b.to, utc(2025, 12, 31, 23, 0));
    }

    #[test]
    fn starts_at_zero_for_all_time() {
        assert_eq!(range_bounds_in(&BERLIN, StatsRange::All, noon()).from, 0);
    }

    #[test]
    fn is_stable_through_the_day() {
        let morning = range_bounds_in(&BERLIN, StatsRange::Weeks4, utc(2026, 10, 16, 22, 5));
        let evening = range_bounds_in(&BERLIN, StatsRange::Weeks4, utc(2026, 10, 17, 21, 55));
        assert_eq!(morning, evening);
    }

    #[test]
    fn a_skipped_or_repeated_midnight_still_starts_the_day() {
        // 29 March: 00:00 does not exist, the day starts at 01:00 local = 00:00 UTC.
        assert_eq!(
            midnight_ms(&MIDNIGHT, date(2026, 3, 29)),
            utc(2026, 3, 29, 0, 0)
        );
        // 25 October: the hour after midnight repeats; the first midnight counts.
        assert_eq!(
            midnight_ms(&MIDNIGHT, date(2026, 10, 25)),
            utc(2026, 10, 24, 23, 0)
        );
    }

    #[test]
    fn offsets_follow_the_season() {
        assert_eq!(utc_offset_min_in(&BERLIN, utc(2026, 1, 1, 0, 0)), 60);
        assert_eq!(utc_offset_min_in(&BERLIN, noon()), 120);
    }

    #[test]
    fn range_keys_include_the_year() {
        assert_eq!(range_key(StatsRange::Year(2024)), "year-2024");
        assert_eq!(range_key(StatsRange::All), "all");
    }

    #[test]
    fn year_tabs_hold_the_current_year_and_the_newest_five() {
        assert_eq!(year_tabs(2026, &[]), [2026]);
        assert_eq!(
            year_tabs(2026, &[2019, 2020, 2022, 2023, 2024, 2026]),
            [2026, 2024, 2023, 2022, 2020]
        );
    }
}
