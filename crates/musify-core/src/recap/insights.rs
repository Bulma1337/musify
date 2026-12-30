//! Derived numbers for the Recap slides. Pure functions over a `Summary`.

use crate::history::Summary;

/// Listening time by weekday (Monday = 0) and local hour.
type Heatmap = [[u64; 24]; 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayPart {
    Morning,
    Afternoon,
    Evening,
    Night,
}

impl DayPart {
    /// The order also decides ties.
    pub const ALL: [Self; 4] = [Self::Morning, Self::Afternoon, Self::Evening, Self::Night];

    /// Hours (local) belonging to this part of the day; night wraps around midnight.
    pub fn hours(self) -> &'static [usize] {
        match self {
            Self::Morning => &[5, 6, 7, 8, 9, 10],
            Self::Afternoon => &[11, 12, 13, 14, 15, 16],
            Self::Evening => &[17, 18, 19, 20, 21],
            Self::Night => &[22, 23, 0, 1, 2, 3, 4],
        }
    }

    /// Name used in the text keys.
    pub fn key(self) -> &'static str {
        match self {
            Self::Morning => "morning",
            Self::Afternoon => "afternoon",
            Self::Evening => "evening",
            Self::Night => "night",
        }
    }
}

pub fn hourly_totals(heatmap: &Heatmap) -> [u64; 24] {
    std::array::from_fn(|hour| heatmap.iter().map(|row| row[hour]).sum())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeOfDay {
    pub part: DayPart,
    /// Share of listening time in that part, 0..1.
    pub share: f64,
    pub peak_hour: usize,
    pub hourly: [u64; 24],
}

/// The part of the day with the most listening, and the single busiest hour. `None` without data.
pub fn time_of_day(heatmap: &Heatmap) -> Option<TimeOfDay> {
    let hourly = hourly_totals(heatmap);
    let total: u64 = hourly.iter().sum();
    if total == 0 {
        return None;
    }
    let part_ms = |part: DayPart| part.hours().iter().map(|&h| hourly[h]).sum::<u64>();
    let mut part = DayPart::Morning;
    for candidate in DayPart::ALL {
        if part_ms(candidate) > part_ms(part) {
            part = candidate;
        }
    }
    let max = hourly.iter().copied().max().unwrap_or(0);
    let peak_hour = hourly.iter().position(|&ms| ms == max).unwrap_or(0);
    Some(TimeOfDay {
        part,
        share: part_ms(part) as f64 / total as f64,
        peak_hour,
        hourly,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonalityId {
    NightOwl,
    EarlyBird,
    Explorer,
    Loyalist,
    GenreHopper,
    WeekendListener,
    AllRounder,
}

impl PersonalityId {
    /// Name used in the text keys.
    pub fn key(self) -> &'static str {
        match self {
            Self::NightOwl => "nightOwl",
            Self::EarlyBird => "earlyBird",
            Self::Explorer => "explorer",
            Self::Loyalist => "loyalist",
            Self::GenreHopper => "genreHopper",
            Self::WeekendListener => "weekendListener",
            Self::AllRounder => "allRounder",
        }
    }
}

/// Numbers behind the verdict, shown as small facts on the slide.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    pub night_share: f64,
    pub morning_share: f64,
    pub weekend_share: f64,
    /// Newly discovered tracks as a share of the distinct tracks played.
    pub explore_share: f64,
    /// Plays per distinct track.
    pub repeat_factor: f64,
    /// Genres with a real share of the listening.
    pub genre_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Personality {
    pub id: PersonalityId,
    pub metrics: Metrics,
}

/// Each trait counts when its metric reaches the matching target; the strongest relative score wins.
const NIGHT_OWL: f64 = 0.4;
const EARLY_BIRD: f64 = 0.35;
const EXPLORER: f64 = 0.65;
const LOYALIST: f64 = 6.0;
const GENRE_HOPPER: f64 = 6.0;
const WEEKEND_LISTENER: f64 = 0.5;

pub fn derive_personality(summary: &Summary, has_earlier_history: bool) -> Personality {
    let hourly = hourly_totals(&summary.heatmap);
    let total = hourly.iter().sum::<u64>().max(1) as f64;
    let share = |part: DayPart| part.hours().iter().map(|&h| hourly[h]).sum::<u64>() as f64 / total;
    let weekend: u64 = summary.heatmap[5..].iter().flatten().sum();
    let genre_plays = summary
        .top_genres
        .iter()
        .map(|g| g.plays)
        .sum::<u64>()
        .max(1) as f64;
    let per_track = |n: u64| {
        if summary.distinct_tracks > 0 {
            n as f64 / summary.distinct_tracks as f64
        } else {
            0.0
        }
    };

    let metrics = Metrics {
        night_share: share(DayPart::Night),
        morning_share: share(DayPart::Morning),
        weekend_share: weekend as f64 / total,
        explore_share: per_track(summary.discoveries.tracks),
        repeat_factor: per_track(summary.plays),
        genre_count: summary
            .top_genres
            .iter()
            .filter(|g| g.plays as f64 / genre_plays >= 0.05)
            .count() as u32,
    };

    // Exploring is meaningless in the first year of history: everything is new.
    let explorer = if has_earlier_history {
        metrics.explore_share / EXPLORER
    } else {
        0.0
    };
    let scores = [
        (PersonalityId::NightOwl, metrics.night_share / NIGHT_OWL),
        (PersonalityId::EarlyBird, metrics.morning_share / EARLY_BIRD),
        (PersonalityId::Explorer, explorer),
        (PersonalityId::Loyalist, metrics.repeat_factor / LOYALIST),
        (
            PersonalityId::GenreHopper,
            f64::from(metrics.genre_count) / GENRE_HOPPER,
        ),
        (
            PersonalityId::WeekendListener,
            metrics.weekend_share / WEEKEND_LISTENER,
        ),
    ];
    let mut best = scores[0];
    for candidate in scores {
        if candidate.1 > best.1 {
            best = candidate;
        }
    }
    Personality {
        id: if best.1 >= 1.0 {
            best.0
        } else {
            PersonalityId::AllRounder
        },
        metrics,
    }
}

/// Whole minutes of a duration, rounded.
pub fn minutes_of(ms: u64) -> u64 {
    ms.saturating_add(30_000) / 60_000
}

/// Days and hours for "that is 3 days and 5 hours of music".
pub fn days_and_hours(ms: u64) -> (u64, u64) {
    let total_hours = ms / 3_600_000;
    (total_hours / 24, total_hours % 24)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonthTime {
    /// "2026-03".
    pub month: String,
    pub ms: u64,
}

/// The 12 months of a calendar year with the listening time of each (0 when quiet).
pub fn month_series(summary: &Summary, year: i32) -> Vec<MonthTime> {
    (1..=12)
        .map(|i| {
            let month = format!("{year}-{i:02}");
            let ms = summary
                .months
                .iter()
                .find(|m| m.month == month)
                .map_or(0, |m| m.played_ms);
            MonthTime { month, ms }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{MonthStat, StatRow};

    fn summary_at(day: usize, hour: usize, ms: u64) -> Summary {
        let mut summary = Summary::default();
        summary.heatmap[day][hour] = ms;
        summary
    }

    #[test]
    fn finds_the_part_of_the_day_and_the_busiest_hour() {
        let mut summary = summary_at(0, 23, 600);
        summary.heatmap[1][2] = 300;
        summary.heatmap[2][12] = 100;
        let tod = time_of_day(&summary.heatmap).unwrap();
        assert_eq!(tod.part, DayPart::Night);
        assert_eq!(tod.peak_hour, 23);
        assert!((tod.share - 0.9).abs() < 1e-9);
        assert_eq!(time_of_day(&Summary::default().heatmap), None);
    }

    #[test]
    fn the_strongest_trait_wins_and_a_weak_one_does_not_count() {
        assert_eq!(
            derive_personality(&summary_at(0, 23, 1), false).id,
            PersonalityId::NightOwl
        );
        assert_eq!(
            derive_personality(&Summary::default(), true).id,
            PersonalityId::AllRounder
        );
        let loyal = Summary {
            plays: 70,
            distinct_tracks: 10,
            ..summary_at(0, 12, 1)
        };
        let found = derive_personality(&loyal, false);
        assert_eq!(found.id, PersonalityId::Loyalist);
        assert_eq!(found.metrics.repeat_factor, 7.0);
    }

    #[test]
    fn exploring_needs_earlier_history() {
        let mut summary = summary_at(0, 12, 1);
        summary.distinct_tracks = 10;
        summary.discoveries.tracks = 10;
        assert_eq!(
            derive_personality(&summary, true).id,
            PersonalityId::Explorer
        );
        assert_eq!(
            derive_personality(&summary, false).id,
            PersonalityId::AllRounder
        );
    }

    #[test]
    fn genre_hoppers_need_genres_with_a_real_share() {
        let genre = |plays| StatRow {
            plays,
            ..StatRow::default()
        };
        let mut summary = summary_at(0, 12, 1);
        summary.top_genres = [10, 10, 10, 10, 10, 10, 1].map(genre).to_vec();
        let found = derive_personality(&summary, false);
        assert_eq!(found.metrics.genre_count, 6);
        assert_eq!(found.id, PersonalityId::GenreHopper);
    }

    #[test]
    fn rounds_minutes_and_splits_days() {
        assert_eq!(minutes_of(89_999), 1);
        assert_eq!(minutes_of(90_000), 2);
        assert_eq!(days_and_hours(27 * 3_600_000 + 5), (1, 3));
    }

    #[test]
    fn lists_all_months_of_the_year() {
        let summary = Summary {
            months: vec![MonthStat {
                month: "2026-03".into(),
                played_ms: 5,
                plays: 1,
            }],
            ..Summary::default()
        };
        let series = month_series(&summary, 2026);
        assert_eq!(series.len(), 12);
        assert_eq!((series[2].month.as_str(), series[2].ms), ("2026-03", 5));
        assert_eq!((series[11].month.as_str(), series[11].ms), ("2026-12", 0));
    }
}
