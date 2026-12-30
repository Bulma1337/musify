//! Where things are on the response curve, and how its numbers are written.
//!
//! Coordinates are relative to the plot area (inside [`PLOT_MARGIN`]), x from left, y from top.
//! Numbers only need the language's decimal separator: the values here never reach a thousand
//! after their unit, and all languages of the app write them with Latin digits.

use super::{F_MAX, F_MIN};

/// The curve view shows ±15 dB.
pub const DB_RANGE: f64 = 15.0;

/// Space around the plot for the axis labels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlotMargin {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

pub const PLOT_MARGIN: PlotMargin = PlotMargin {
    top: 10.0,
    right: 14.0,
    bottom: 26.0,
    left: 40.0,
};

pub const GRID_DB: [f64; 7] = [-15.0, -10.0, -5.0, 0.0, 5.0, 10.0, 15.0];
pub const GRID_FREQS: [f64; 10] = [
    20.0, 50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 20_000.0,
];

pub fn freq_to_x(freq_hz: f64, width: f64) -> f64 {
    (freq_hz.clamp(F_MIN, F_MAX) / F_MIN).ln() / (F_MAX / F_MIN).ln() * width
}

pub fn x_to_freq(x: f64, width: f64) -> f64 {
    let share = if width > 0.0 { x / width } else { 0.0 };
    F_MIN * (share.clamp(0.0, 1.0) * (F_MAX / F_MIN).ln()).exp()
}

pub fn db_to_y(db: f64, height: f64) -> f64 {
    (DB_RANGE - db) / (2.0 * DB_RANGE) * height
}

pub fn y_to_db(y: f64, height: f64) -> f64 {
    let share = if height > 0.0 { y / height } else { 0.0 };
    (DB_RANGE - share * 2.0 * DB_RANGE).clamp(-DB_RANGE, DB_RANGE)
}

/// The line through the response points. Missing magnitudes count as 0 dB.
pub fn response_path(
    frequencies: &[f64],
    magnitude_db: &[f64],
    width: f64,
    height: f64,
) -> Vec<(f64, f64)> {
    frequencies
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let db = magnitude_db.get(i).copied().unwrap_or(0.0);
            (freq_to_x(f, width), db_to_y(db, height))
        })
        .collect()
}

/// Closed shape between the response and the 0 dB line (for the soft fill): the line, then back
/// along 0 dB. The last point connects to the first one.
pub fn response_area(
    frequencies: &[f64],
    magnitude_db: &[f64],
    width: f64,
    height: f64,
) -> Vec<(f64, f64)> {
    let mut points = response_path(frequencies, magnitude_db, width, height);
    if let (Some(&(first, _)), Some(&(last, _))) = (points.first(), points.last()) {
        let zero = db_to_y(0.0, height);
        points.push((last, zero));
        points.push((first, zero));
    }
    points
}

/// `value` with at least `min_digits` and at most `max_digits` decimals, halves rounded away from
/// zero as written in decimal (1.125 gives "1.13"), like the formatter of Musify 1.x.
pub fn format_number(value: f64, min_digits: usize, max_digits: usize, decimal: char) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    // The shortest text that reads back as `value`; rounding that, not the binary value, is what
    // people expect.
    let text = value.abs().to_string();
    let (whole, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let padded = fraction.bytes().chain(std::iter::repeat(b'0'));
    let mut digits: Vec<u8> = whole.bytes().chain(padded.take(max_digits)).collect();
    if fraction
        .as_bytes()
        .get(max_digits)
        .is_some_and(|&d| d >= b'5')
    {
        let mut i = digits.len();
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    let point = digits.len() - max_digits;
    let mut end = digits.len();
    while end > point + min_digits && digits[end - 1] == b'0' {
        end -= 1;
    }

    let mut out = String::new();
    if value < 0.0 && digits.iter().any(|&d| d != b'0') {
        out.push('-');
    }
    out.extend(digits[..point].iter().map(|&d| char::from(d)));
    if end > point {
        out.push(decimal);
        out.extend(digits[point..end].iter().map(|&d| char::from(d)));
    }
    out
}

/// "20", "500", "1k", "1.25k"
pub fn format_frequency_short(freq_hz: f64, decimal: char) -> String {
    if freq_hz >= 1000.0 {
        format!("{}k", format_number(freq_hz / 1000.0, 0, 2, decimal))
    } else {
        format_number(freq_hz, 0, 1, decimal)
    }
}

/// "500 Hz", "1.25 kHz"
pub fn format_frequency(freq_hz: f64, decimal: char) -> String {
    if freq_hz >= 1000.0 {
        format!("{} kHz", format_number(freq_hz / 1000.0, 0, 2, decimal))
    } else {
        format!("{} Hz", format_number(freq_hz, 0, 1, decimal))
    }
}

/// "+3.0 dB", "−2.5 dB" (with a real minus sign). The usual `digits` is 1.
pub fn format_db(db: f64, digits: usize, decimal: char) -> String {
    let smallest = 0.5 * 10f64.powi(-(digits as i32));
    let rounded = if db.abs() < smallest { 0.0 } else { db };
    let sign = if rounded > 0.0 {
        "+"
    } else if rounded < 0.0 {
        "−"
    } else {
        ""
    };
    let number = format_number(rounded.abs(), digits, digits, decimal);
    format!("{sign}{number} dB")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_frequencies_and_levels_to_the_plot_and_back() {
        assert_eq!(freq_to_x(20.0, 600.0), 0.0);
        assert!((freq_to_x(20_000.0, 600.0) - 600.0).abs() < 1e-9);
        assert_eq!(freq_to_x(5.0, 600.0), 0.0);
        assert!((x_to_freq(freq_to_x(1000.0, 600.0), 600.0) - 1000.0).abs() < 1e-6);
        assert_eq!(x_to_freq(50.0, 0.0), 20.0);
        assert_eq!(db_to_y(15.0, 300.0), 0.0);
        assert_eq!(db_to_y(0.0, 300.0), 150.0);
        assert_eq!(y_to_db(300.0, 300.0), -15.0);
        assert_eq!(y_to_db(-100.0, 300.0), 15.0);
    }

    #[test]
    fn the_area_closes_on_the_zero_line() {
        let area = response_area(&[20.0, 20_000.0], &[15.0], 100.0, 30.0);
        assert_eq!(area.len(), 4);
        assert_eq!(area[0], (0.0, 0.0));
        assert_eq!(area[1].1, 15.0, "a missing magnitude is 0 dB");
        assert_eq!(area[2], (area[1].0, 15.0));
        assert_eq!(area[3], (0.0, 15.0));
        assert!(response_area(&[], &[], 100.0, 30.0).is_empty());
    }

    #[test]
    fn writes_numbers_like_musify_1() {
        assert_eq!(format_number(1.125, 0, 2, '.'), "1.13");
        assert_eq!(format_number(9.999, 0, 2, '.'), "10");
        assert_eq!(format_number(31.5, 0, 1, ','), "31,5");
        assert_eq!(format_number(3.0, 1, 1, '.'), "3.0");
        assert_eq!(format_frequency_short(20.0, '.'), "20");
        assert_eq!(format_frequency_short(1000.0, '.'), "1k");
        assert_eq!(format_frequency_short(1250.0, ','), "1,25k");
        assert_eq!(format_frequency(500.0, '.'), "500 Hz");
        assert_eq!(format_frequency(1250.0, '.'), "1.25 kHz");
        assert_eq!(format_db(3.0, 1, '.'), "+3.0 dB");
        assert_eq!(format_db(-2.5, 1, '.'), "−2.5 dB");
        assert_eq!(format_db(-0.04, 1, '.'), "0.0 dB");
    }
}
