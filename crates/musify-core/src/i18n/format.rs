//! Numbers, dates, durations and sizes as the UI language writes them: `src/lib/format.ts`, the
//! byte sizes of the downloads and the number and date formats the pages built with `Intl`.
//!
//! Every public function follows the language that is current at the time of the call. How each
//! language writes them comes from `assets/intl.json` (made by `scripts/export-intl.mjs` from the
//! CLDR data of Node), so everything reads exactly as in the web app.

use std::collections::HashMap;
use std::sync::LazyLock;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::Deserialize;

use super::{Arg, language, translate};

/// The parts of `Intl` the app uses, for one language.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Locale {
    /// Thai dates count years from the birth of Buddha.
    year_offset: i32,
    dates: Dates,
    months: Names,
    weekdays: Names,
    this_minute: String,
    /// 1 to 12 hours ago.
    hours_ago: Vec<String>,
    /// 1 to 30 days ago.
    days_ago: Vec<String>,
    numbers: Numbers,
}

/// One pattern per month, with `{d}` (or `{dd}`) and `{y}`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dates {
    long: Vec<String>,
    short: Vec<String>,
    medium: Vec<String>,
    day_month: Vec<String>,
}

#[derive(Deserialize)]
struct Names {
    long: Vec<String>,
    short: Vec<String>,
    #[serde(default)]
    narrow: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Numbers {
    decimal: String,
    group: String,
    minus: String,
    /// The smallest number of digits that is grouped at all.
    group_from: usize,
    /// Groups of two after the first three digits (Hindi).
    pairs: bool,
}

static LOCALES: LazyLock<HashMap<String, Locale>> = LazyLock::new(|| {
    // Part of the program and read by a test, so it cannot fail for a user.
    serde_json::from_str(include_str!("../../../../assets/intl.json")).unwrap_or_default()
});

fn locale(language: &str) -> Option<&'static Locale> {
    LOCALES.get(language).or_else(|| LOCALES.get("en"))
}

/// Entry `number` of a list that counts from 1.
fn nth(list: &[String], number: u32) -> Option<&String> {
    list.get((number as usize).checked_sub(1)?)
}

const HOUR_MS: f64 = 3_600_000.0;
const DAY_MS: f64 = 86_400_000.0;

impl Names {
    fn of(&self, style: NameStyle) -> &[String] {
        match style {
            NameStyle::Long => &self.long,
            NameStyle::Short => &self.short,
        }
    }
}

/// How a calendar date is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateStyle {
    /// "March 13, 2024" / "13. März 2024"
    Long,
    /// "Mar 13, 2024" / "13. März 2024" (`month: "short"`)
    Short,
    /// "Mar 13, 2024" / "13.03.2024" (`dateStyle: "medium"`)
    Medium,
    /// Without the year: "Mar 13" (ranges within a recap).
    DayMonth,
}

/// Length of a month or weekday name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameStyle {
    Long,
    Short,
}

/// "3:07", "1:02:45"
pub fn format_duration(ms: u64) -> String {
    let total = ms / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Long form for headers: "54 Min. 19 Sek.", "6 Std. 14 Min."
pub fn format_long_duration(ms: u64) -> String {
    long_duration_in(language(), ms)
}

fn long_duration_in(language: &str, ms: u64) -> String {
    let total = ms.saturating_add(500) / 1000;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        let args = [("h", Arg::from(h)), ("m", Arg::from(m))];
        translate(language, "format.hoursMinutes", &args)
    } else {
        let args = [("m", Arg::from(m)), ("s", Arg::from(s))];
        translate(language, "format.minutesSeconds", &args)
    }
}

/// Milliseconds since the epoch of an ISO timestamp, read like JavaScript's `new Date(iso)`: a
/// date without a time is UTC, a time without an offset is local.
pub fn parse_timestamp(iso: &str) -> Option<i64> {
    let iso = iso.trim();
    if let Ok(at) = DateTime::parse_from_rfc3339(iso) {
        return Some(at.timestamp_millis());
    }
    // Offsets without a colon ("+0100") are not RFC 3339.
    if let Ok(at) = DateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S%.f%z") {
        return Some(at.timestamp_millis());
    }
    for pattern in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(iso, pattern) {
            let at = Local.from_local_datetime(&naive).earliest()?;
            return Some(at.timestamp_millis());
        }
    }
    let day = NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?;
    Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
}

/// "13. März 2024" / "March 13, 2024", in local time; empty for a missing or unreadable date.
pub fn format_date(iso: Option<&str>) -> String {
    date_in(language(), iso)
}

fn date_in(language: &str, iso: Option<&str>) -> String {
    let local = iso
        .and_then(parse_timestamp)
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .map(|at| at.with_timezone(&Local));
    match local {
        Some(at) => ymd_in(language, at.year(), at.month(), at.day(), DateStyle::Long),
        None => String::new(),
    }
}

/// A calendar date (month and day count from 1), without any time zone.
pub fn format_ymd(year: i32, month: u32, day: u32, style: DateStyle) -> String {
    ymd_in(language(), year, month, day, style)
}

/// A day number as the listening history stores it (local days since 1970-01-01).
pub fn format_day_number(day: i64, style: DateStyle) -> String {
    day.checked_mul(86_400)
        .and_then(|seconds| DateTime::<Utc>::from_timestamp(seconds, 0))
        .map_or_else(String::new, |at| {
            format_ymd(at.year(), at.month(), at.day(), style)
        })
}

fn ymd_in(language: &str, year: i32, month: u32, day: u32, style: DateStyle) -> String {
    let pattern = locale(language).and_then(|locale| {
        let patterns = match style {
            DateStyle::Long => &locale.dates.long,
            DateStyle::Short => &locale.dates.short,
            DateStyle::Medium => &locale.dates.medium,
            DateStyle::DayMonth => &locale.dates.day_month,
        };
        Some((nth(patterns, month)?, locale.year_offset))
    });
    match pattern {
        Some((pattern, offset)) => pattern
            .replace("{dd}", &format!("{day:02}"))
            .replace("{d}", &day.to_string())
            .replace("{y}", &(year + offset).to_string()),
        // Better a plain date than none.
        None => format!("{year:04}-{month:02}-{day:02}"),
    }
}

/// The name of a month (1–12) standing alone, as above a calendar.
pub fn month_name(month: u32, style: NameStyle) -> String {
    month_name_in(language(), month, style)
}

fn month_name_in(language: &str, month: u32, style: NameStyle) -> String {
    locale(language)
        .and_then(|locale| nth(locale.months.of(style), month))
        .cloned()
        .unwrap_or_default()
}

/// The shortest month name (1–12) for narrow chart axes; empty for anything else.
pub fn month_narrow(month: u32) -> String {
    month_narrow_in(language(), month)
}

fn month_narrow_in(language: &str, month: u32) -> String {
    locale(language)
        .and_then(|locale| nth(&locale.months.narrow, month))
        .cloned()
        .unwrap_or_default()
}

/// The name of a weekday, Monday = 0 … Sunday = 6.
pub fn weekday_name(weekday: u32, style: NameStyle) -> String {
    weekday_name_in(language(), weekday, style)
}

/// All seven weekday names, Monday first.
pub fn weekday_labels(style: NameStyle) -> Vec<String> {
    (0..7).map(|day| weekday_name(day, style)).collect()
}

fn weekday_name_in(language: &str, weekday: u32, style: NameStyle) -> String {
    locale(language)
        .and_then(|locale| locale.weekdays.of(style).get(weekday as usize))
        .cloned()
        .unwrap_or_default()
}

/// "vor 3 Tagen" for the last 30 days, otherwise the full date; empty for a missing or
/// unreadable date.
pub fn format_relative_date(iso: Option<&str>) -> String {
    relative_date_in(language(), iso, Utc::now().timestamp_millis())
}

fn relative_date_in(language: &str, iso: Option<&str>, now_ms: i64) -> String {
    let Some(at) = iso.and_then(parse_timestamp) else {
        return String::new();
    };
    let elapsed = now_ms.saturating_sub(at) as f64;
    // JavaScript's Math.round: halves go up.
    let days = (elapsed / DAY_MS + 0.5).floor();
    if !(0.0..=30.0).contains(&days) {
        return date_in(language, iso);
    }
    let words = locale(language).and_then(|locale| {
        if days >= 1.0 {
            return nth(&locale.days_ago, days as u32);
        }
        let hours = (elapsed / HOUR_MS + 0.5).floor();
        if hours < 1.0 {
            Some(&locale.this_minute)
        } else {
            nth(&locale.hours_ago, hours as u32)
        }
    });
    words.cloned().unwrap_or_default()
}

/// "1.234" / "1,234", with at most three fraction digits.
pub fn format_number(value: f64) -> String {
    format_decimal(value, 0, 3)
}

/// A number with between `min_digits` and `max_digits` fraction digits.
pub fn format_decimal(value: f64, min_digits: usize, max_digits: usize) -> String {
    decimal_in(language(), value, min_digits, max_digits)
}

/// [`format_decimal`] with a "+" on positive values and no sign on what rounds to zero
/// (`signDisplay: "exceptZero"`), for offsets.
pub fn format_signed(value: f64, min_digits: usize, max_digits: usize) -> String {
    signed_in(language(), value, min_digits, max_digits)
}

/// `1.5 GB`, `320 KB` … in steps of 1024.
pub fn format_bytes(bytes: u64) -> String {
    bytes_in(language(), bytes)
}

fn decimal_in(language: &str, value: f64, min_digits: usize, max_digits: usize) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "∞" } else { "-∞" }.to_owned();
    }
    localize(language, &plain_number(value, min_digits, max_digits))
}

fn signed_in(language: &str, value: f64, min_digits: usize, max_digits: usize) -> String {
    if !value.is_finite() {
        return decimal_in(language, value, min_digits, max_digits);
    }
    let plain = plain_number(value, min_digits, max_digits);
    let unsigned = plain.trim_start_matches('-');
    if unsigned.bytes().all(|byte| byte == b'0' || byte == b'.') {
        return localize(language, unsigned);
    }
    let text = localize(language, &plain);
    if plain.starts_with('-') {
        text
    } else {
        format!("+{text}")
    }
}

fn bytes_in(language: &str, bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = usize::from(unit != 0 && value < 100.0);
    format!("{} {}", decimal_in(language, value, 0, digits), UNITS[unit])
}

/// A finite value as ASCII digits with `min` to `max` fraction digits, rounded half away from
/// zero on its shortest decimal form, as `Intl.NumberFormat` does (`{:.1}` would make 1.2 of
/// 1.25).
fn plain_number(value: f64, min: usize, max: usize) -> String {
    let max = max.max(min);
    let shortest = value.abs().to_string();
    let (integer, fraction) = shortest.split_once('.').unwrap_or((shortest.as_str(), ""));
    let mut digits: Vec<u8> = integer
        .bytes()
        .chain(fraction.bytes().chain(std::iter::repeat(b'0')).take(max))
        .collect();
    if fraction
        .as_bytes()
        .get(max)
        .is_some_and(|&next| next >= b'5')
    {
        // Carry through the trailing nines.
        let mut at = digits.len();
        loop {
            if at == 0 {
                digits.insert(0, b'1');
                break;
            }
            at -= 1;
            if digits[at] == b'9' {
                digits[at] = b'0';
            } else {
                digits[at] += 1;
                break;
            }
        }
    }
    let point = digits.len() - max;
    let mut end = digits.len();
    while end > point + min && digits[end - 1] == b'0' {
        end -= 1;
    }
    let mut out = String::with_capacity(end + 2);
    if value.is_sign_negative() {
        out.push('-');
    }
    for (at, &digit) in digits[..end].iter().enumerate() {
        if at == point {
            out.push('.');
        }
        out.push(char::from(digit));
    }
    out
}

/// Decimal separator and digit grouping of the language for an ASCII number.
fn localize(language: &str, plain: &str) -> String {
    let Some(rules) = locale(language).map(|locale| &locale.numbers) else {
        return plain.to_owned();
    };
    let (sign, unsigned) = match plain.strip_prefix('-') {
        Some(rest) => (rules.minus.as_str(), rest),
        None => ("", plain),
    };
    let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
    let mut out = String::with_capacity(plain.len() + 8);
    out.push_str(sign);
    for (at, digit) in whole.char_indices() {
        let left = whole.len() - at;
        let boundary = if rules.pairs && left > 3 {
            (left - 3).is_multiple_of(2)
        } else {
            left.is_multiple_of(3)
        };
        if at > 0 && boundary && whole.len() >= rules.group_from {
            out.push_str(&rules.group);
        }
        out.push(digit);
    }
    if !fraction.is_empty() {
        out.push_str(&rules.decimal);
        out.push_str(fraction);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::LANGUAGES;
    use super::*;

    /// 2024-03-13T12:00:00Z; noon keeps the date the same in every usual time zone.
    const NOW: i64 = 1_710_331_200_000;

    fn ago(language: &str, ms: i64) -> String {
        let iso = DateTime::<Utc>::from_timestamp_millis(NOW - ms)
            .expect("in range")
            .to_rfc3339();
        relative_date_in(language, Some(&iso), NOW)
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(999), "0:00");
        assert_eq!(format_duration(187_000), "3:07");
        assert_eq!(format_duration(3_765_000), "1:02:45");
    }

    #[test]
    fn long_durations() {
        assert_eq!(long_duration_in("de", 3_259_000), "54 Min. 19 Sek.");
        assert_eq!(long_duration_in("en", 3_258_500), "54 min 19 sec");
        assert_eq!(long_duration_in("de", 22_440_000), "6 Std. 14 Min.");
    }

    #[test]
    fn timestamps() {
        assert_eq!(parse_timestamp("2024-03-13T12:00:00Z"), Some(NOW));
        assert_eq!(parse_timestamp("2024-03-13T13:00:00.000+01:00"), Some(NOW));
        assert_eq!(parse_timestamp("2024-03-13T13:00:00+0100"), Some(NOW));
        assert_eq!(parse_timestamp("2024-03-13T12:00:00.0000000Z"), Some(NOW));
        assert_eq!(parse_timestamp("2024-03-13"), Some(NOW - 43_200_000));
        assert!(parse_timestamp("2024-03-13T12:00:00").is_some());
        assert_eq!(parse_timestamp("yesterday"), None);
        assert_eq!(parse_timestamp(""), None);
    }

    #[test]
    fn dates() {
        let long = |language| ymd_in(language, 2024, 3, 13, DateStyle::Long);
        assert_eq!(long("de"), "13. März 2024");
        assert_eq!(long("en"), "March 13, 2024");
        assert_eq!(long("fr"), "13 mars 2024");
        assert_eq!(long("ja"), "2024年3月13日");
        assert_eq!(
            date_in("en", Some("2024-03-13T12:00:00Z")),
            "March 13, 2024"
        );
        assert_eq!(date_in("en", Some("nonsense")), "");
        assert_eq!(date_in("en", None), "");
    }

    #[test]
    fn every_language_is_complete() {
        for &(language, _) in LANGUAGES {
            let locale = LOCALES.get(language).expect(language);
            for list in [
                &locale.dates.long,
                &locale.dates.short,
                &locale.dates.medium,
                &locale.dates.day_month,
                &locale.months.long,
                &locale.months.short,
                &locale.months.narrow,
                &locale.hours_ago,
            ] {
                assert_eq!(list.len(), 12, "{language}");
            }
            assert_eq!(locale.weekdays.long.len(), 7);
            assert_eq!(locale.weekdays.short.len(), 7);
            assert_eq!(locale.days_ago.len(), 30);
        }
    }

    #[test]
    fn date_styles() {
        let german = |style| ymd_in("de", 2024, 3, 5, style);
        assert_eq!(german(DateStyle::Short), "5. März 2024");
        assert_eq!(german(DateStyle::Medium), "05.03.2024");
        assert_eq!(german(DateStyle::DayMonth), "5. März");
        assert_eq!(ymd_in("th", 2024, 3, 5, DateStyle::Long), "5 มีนาคม 2567");
        assert_eq!(ymd_in("en", 2024, 13, 5, DateStyle::Long), "2024-13-05");
    }

    #[test]
    fn names() {
        assert_eq!(month_name_in("en", 3, NameStyle::Long), "March");
        assert_eq!(month_name_in("de", 3, NameStyle::Long), "März");
        assert_eq!(weekday_name_in("en", 0, NameStyle::Long), "Monday");
        assert_eq!(weekday_name_in("de", 6, NameStyle::Long), "Sonntag");
        assert_eq!(month_narrow_in("en", 1), "J");
        assert_eq!(month_narrow_in("hu", 9), "Sz");
        assert_eq!(month_narrow_in("en", 0), "");
        assert_eq!(month_narrow_in("en", 13), "");
    }

    #[test]
    fn relative_dates() {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        assert_eq!(ago("en", 0), "this minute");
        assert_eq!(ago("en", 29 * 60_000), "this minute");
        assert_eq!(ago("en", HOUR), "1 hour ago");
        assert_eq!(ago("de", 2 * HOUR), "vor 2 Stunden");
        // A little in the future still counts as now.
        assert_eq!(ago("en", -HOUR), "this minute");
        // Days are rounded: 13 hours are already "yesterday".
        assert_eq!(ago("en", 13 * HOUR), "yesterday");
        assert_eq!(ago("en", 2 * DAY), "2 days ago");
        assert_eq!(ago("de", 2 * DAY), "vorgestern");
        assert_eq!(ago("de", 3 * DAY), "vor 3 Tagen");
        assert_eq!(ago("ru", 21 * DAY), "21 день назад");
        assert_eq!(ago("pl", 5 * DAY), "5 dni temu");
        assert_eq!(ago("ro", 20 * DAY), "acum 20 de zile");
        assert_eq!(ago("zh-CN", 4 * DAY), "4天前");
        assert_eq!(ago("en", 30 * DAY), "30 days ago");
    }

    #[test]
    fn old_and_future_dates_are_written_in_full() {
        assert_eq!(ago("en", 31 * 86_400_000), "February 11, 2024");
        assert_eq!(ago("en", -2 * 86_400_000), "March 15, 2024");
        assert_eq!(relative_date_in("en", Some("nonsense"), NOW), "");
        assert_eq!(relative_date_in("en", None, NOW), "");
    }

    #[test]
    fn rounding() {
        assert_eq!(plain_number(1234.0, 0, 3), "1234");
        assert_eq!(plain_number(1.25, 0, 1), "1.3");
        assert_eq!(plain_number(1.005, 0, 2), "1.01");
        assert_eq!(plain_number(9.99, 0, 1), "10");
        assert_eq!(plain_number(0.0005, 0, 3), "0.001");
        assert_eq!(plain_number(2.0, 1, 1), "2.0");
        assert_eq!(plain_number(-1.5, 0, 0), "-2");
    }

    #[test]
    fn numbers() {
        assert_eq!(decimal_in("en", 1234.0, 0, 3), "1,234");
        assert_eq!(decimal_in("de", 1234.0, 0, 3), "1.234");
        assert_eq!(decimal_in("de", 0.5, 0, 3), "0,5");
        // Spanish groups from five digits on, Hindi in lakhs.
        assert_eq!(decimal_in("es", 1234.0, 0, 3), "1234");
        assert_eq!(decimal_in("hi", 1_234_567.0, 0, 3), "12,34,567");
        assert_eq!(decimal_in("hi", 1_234.5, 0, 3), "1,234.5");
        assert_eq!(decimal_in("en", -123_456_789.0, 0, 3), "-123,456,789");
        assert_eq!(decimal_in("en", 999.0, 0, 3), "999");
        assert_eq!(signed_in("en", 0.25, 1, 1), "+0.3");
        assert_eq!(signed_in("de", -0.5, 1, 1), "-0,5");
        assert_eq!(signed_in("en", -0.01, 1, 1), "0.0");
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes_in("en", 0), "0 B");
        assert_eq!(bytes_in("en", 1023), "1,023 B");
        assert_eq!(bytes_in("en", 1280), "1.3 KB");
        assert_eq!(bytes_in("de", 1_610_612_736), "1,5 GB");
        assert_eq!(bytes_in("en", 320 * 1024), "320 KB");
        assert_eq!(bytes_in("en", 1024), "1 KB");
    }
}
