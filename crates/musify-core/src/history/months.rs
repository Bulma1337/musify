//! Monthly listening for the bar chart of the Stats page.

use super::MonthStat;

/// "2026-03" as (2026, 3).
fn year_month(key: &str) -> Option<(i32, u32)> {
    let (year, month) = key.split_once('-')?;
    let month: u32 = month.parse().ok()?;
    (1..=12)
        .contains(&month)
        .then_some((year.parse().ok()?, month))
}

/// All calendar months between the first and last month of the data (ascending), so quiet months
/// show as gaps.
pub fn fill_months(months: &[MonthStat]) -> Vec<MonthStat> {
    let first = months.first().and_then(|m| year_month(&m.month));
    let last = months.last().and_then(|m| year_month(&m.month));
    let (Some((mut year, mut month)), Some(last)) = (first, last) else {
        return months.to_vec();
    };
    let mut result = Vec::new();
    while (year, month) <= last {
        let key = format!("{year}-{month:02}");
        let found = months.iter().find(|m| m.month == key).cloned();
        result.push(found.unwrap_or_else(|| MonthStat {
            month: key,
            ..MonthStat::default()
        }));
        month += 1;
        if month > 12 {
            month = 1;
            year += 1;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn month(key: &str, played_ms: u64) -> MonthStat {
        MonthStat {
            month: key.into(),
            played_ms,
            plays: 1,
        }
    }

    #[test]
    fn fills_the_gaps_across_a_new_year() {
        let filled = fill_months(&[month("2025-11", 5), month("2026-02", 7)]);
        let shown: Vec<_> = filled
            .iter()
            .map(|m| (m.month.as_str(), m.played_ms))
            .collect();
        assert_eq!(
            shown,
            [
                ("2025-11", 5),
                ("2025-12", 0),
                ("2026-01", 0),
                ("2026-02", 7)
            ]
        );
    }

    #[test]
    fn keeps_an_empty_list_empty() {
        assert!(fill_months(&[]).is_empty());
    }
}
