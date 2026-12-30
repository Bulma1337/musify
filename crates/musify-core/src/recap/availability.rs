//! When a year's Recap can be opened:
//! - before 1 December of that year: locked
//! - 1 to 30 December: preview (numbers can still change)
//! - from 31 December on, and for every past year: final

use chrono::{Datelike, NaiveDate};

use crate::history::ranges::local_date;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecapPhase {
    Locked,
    Preview,
    Final,
}

fn phase_on(year: i32, today: NaiveDate) -> RecapPhase {
    let now = (today.year(), today.month(), today.day());
    if now < (year, 12, 1) {
        RecapPhase::Locked
    } else if now < (year, 12, 31) {
        RecapPhase::Preview
    } else {
        RecapPhase::Final
    }
}

/// The phase of a year's Recap at `now_ms`, in local time.
pub fn recap_phase(year: i32, now_ms: i64) -> RecapPhase {
    phase_on(year, local_date(now_ms))
}

/// The Recap the home page banner advertises. Its phase is never `Locked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Banner {
    pub year: i32,
    pub phase: RecapPhase,
}

/// Only during December, for the current year. The banner also needs listening in that year.
pub fn banner_year(now_ms: i64) -> Option<Banner> {
    let today = local_date(now_ms);
    let year = today.year();
    let phase = phase_on(year, today);
    (today.month() == 12 && phase != RecapPhase::Locked).then_some(Banner { year, phase })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ranges::local_ms;

    #[test]
    fn is_locked_before_december() {
        assert_eq!(
            recap_phase(2026, local_ms(2026, 11, 30, 23, 59)),
            RecapPhase::Locked
        );
        assert_eq!(
            recap_phase(2027, local_ms(2026, 12, 15, 0, 0)),
            RecapPhase::Locked
        );
    }

    #[test]
    fn is_a_preview_from_december_1_until_december_30() {
        assert_eq!(
            recap_phase(2026, local_ms(2026, 12, 1, 0, 0)),
            RecapPhase::Preview
        );
        assert_eq!(
            recap_phase(2026, local_ms(2026, 12, 30, 23, 59)),
            RecapPhase::Preview
        );
    }

    #[test]
    fn is_final_from_december_31_and_for_past_years() {
        assert_eq!(
            recap_phase(2026, local_ms(2026, 12, 31, 0, 0)),
            RecapPhase::Final
        );
        assert_eq!(
            recap_phase(2025, local_ms(2026, 4, 2, 0, 0)),
            RecapPhase::Final
        );
    }

    #[test]
    fn the_banner_only_shows_in_december() {
        assert_eq!(banner_year(local_ms(2026, 11, 30, 12, 0)), None);
        assert_eq!(banner_year(local_ms(2027, 1, 2, 12, 0)), None);
        assert_eq!(
            banner_year(local_ms(2026, 12, 3, 12, 0)),
            Some(Banner {
                year: 2026,
                phase: RecapPhase::Preview
            })
        );
        assert_eq!(
            banner_year(local_ms(2026, 12, 31, 12, 0)),
            Some(Banner {
                year: 2026,
                phase: RecapPhase::Final
            })
        );
    }
}
