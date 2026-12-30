//! The yearly Recap: the numbers behind its slides, its artwork and when it opens. Drawing the
//! slides and the share images belongs to the UI.

pub mod availability;
pub mod chart;
pub mod insights;
pub mod palette;
pub mod patterns;

use std::path::Path;

use crate::history::ranges::{StatsRange, range_bounds};
use crate::history::{History, HistoryError, StatRow, Streak, Summary};
use insights::{
    MonthTime, Personality, TimeOfDay, days_and_hours, derive_personality, minutes_of,
    month_series, time_of_day,
};

/// Entries per top list on the slides.
pub const TOP: usize = 5;
/// Top lists are read longer than shown: genre shares and the variety of genres use all of them.
pub const SUMMARY_TOP_LIMIT: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideId {
    Intro,
    Minutes,
    TopSong,
    TopSongs,
    TopArtists,
    TopAlbums,
    Genres,
    Personality,
    TimeOfDay,
    Streak,
    Discoveries,
    Months,
    Summary,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GenreShare {
    pub row: StatRow,
    /// 0..1 of all genre-tagged plays of the top genres.
    pub share: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecapData {
    pub year: i32,
    pub summary: Summary,
    pub minutes: u64,
    pub days: u64,
    pub hours: u64,
    pub top_songs: Vec<StatRow>,
    pub top_artists: Vec<StatRow>,
    pub top_albums: Vec<StatRow>,
    pub genres: Vec<GenreShare>,
    pub personality: Personality,
    pub time_of_day: Option<TimeOfDay>,
    /// All 12 months of the year.
    pub months: Vec<MonthTime>,
    pub peak_month: Option<MonthTime>,
    pub streak: Streak,
    pub has_earlier_history: bool,
}

fn top(rows: &[StatRow]) -> Vec<StatRow> {
    rows.iter().take(TOP).cloned().collect()
}

pub fn build_recap_data(summary: Summary, year: i32, has_earlier_history: bool) -> RecapData {
    let genre_plays = summary
        .top_genres
        .iter()
        .map(|g| g.plays)
        .sum::<u64>()
        .max(1) as f64;
    let months = month_series(&summary, year);
    // The first of equally loud months is the peak.
    let peak_month = months
        .iter()
        .fold(None::<&MonthTime>, |best, month| match best {
            Some(best) if month.ms <= best.ms => Some(best),
            _ => Some(month),
        })
        .filter(|month| month.ms > 0)
        .cloned();
    let (days, hours) = days_and_hours(summary.played_ms);
    let genres = top(&summary.top_genres)
        .into_iter()
        .map(|row| GenreShare {
            share: row.plays as f64 / genre_plays,
            row,
        })
        .collect();
    RecapData {
        year,
        minutes: minutes_of(summary.played_ms),
        days,
        hours,
        top_songs: top(&summary.top_tracks),
        top_artists: top(&summary.top_artists),
        top_albums: top(&summary.top_albums),
        genres,
        personality: derive_personality(&summary, has_earlier_history),
        time_of_day: time_of_day(&summary.heatmap),
        months,
        peak_month,
        streak: summary.longest_streak,
        has_earlier_history,
        summary,
    }
}

/// The slides to show, in order. Slides without enough data are left out.
pub fn slide_ids(data: &RecapData) -> Vec<SlideId> {
    let mut ids = vec![SlideId::Intro, SlideId::Minutes];
    let mut add = |shown: bool, id| {
        if shown {
            ids.push(id);
        }
    };
    add(!data.top_songs.is_empty(), SlideId::TopSong);
    add(data.top_songs.len() >= 2, SlideId::TopSongs);
    add(!data.top_artists.is_empty(), SlideId::TopArtists);
    add(!data.top_albums.is_empty(), SlideId::TopAlbums);
    add(!data.genres.is_empty(), SlideId::Genres);
    add(true, SlideId::Personality);
    add(data.time_of_day.is_some(), SlideId::TimeOfDay);
    add(data.streak.days >= 2, SlideId::Streak);
    add(
        data.has_earlier_history && data.summary.discoveries.tracks >= 1,
        SlideId::Discoveries,
    );
    add(
        data.months.iter().filter(|m| m.ms > 0).count() >= 2,
        SlideId::Months,
    );
    add(true, SlideId::Summary);
    ids
}

/// Everything the Recap of `year` shows, or `None` when nothing was played in it. Blocks.
pub fn load_recap(
    history: &History,
    server_id: &str,
    year: i32,
) -> Result<Option<RecapData>, HistoryError> {
    // A year's bounds do not depend on the current time.
    let bounds = range_bounds(StatsRange::Year(year), 0);
    let summary = history.summary(server_id, bounds.from, bounds.to, SUMMARY_TOP_LIMIT)?;
    if summary.plays == 0 {
        return Ok(None);
    }
    let has_earlier_history = history.years(server_id)?.iter().any(|&y| y < year);
    Ok(Some(build_recap_data(summary, year, has_earlier_history)))
}

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const MAX_PNG_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum SaveImageError {
    #[error("the path must be absolute")]
    RelativePath,
    #[error("only .png files can be saved")]
    NotAPngPath,
    #[error("the data is not a PNG image")]
    NotPng,
    #[error("the image is too large")]
    TooLarge,
    #[error("cannot write the image: {0}")]
    Write(#[from] std::io::Error),
}

/// Writes a Recap image to the path the user picked in the save dialog. Deliberately narrow: only
/// absolute `.png` paths, and only data that really is a PNG. Blocks.
pub fn save_png(path: &Path, bytes: &[u8]) -> Result<(), SaveImageError> {
    if !path.is_absolute() {
        return Err(SaveImageError::RelativePath);
    }
    let is_png = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if !is_png {
        return Err(SaveImageError::NotAPngPath);
    }
    if !bytes.starts_with(PNG_MAGIC) {
        return Err(SaveImageError::NotPng);
    }
    if bytes.len() > MAX_PNG_BYTES {
        return Err(SaveImageError::TooLarge);
    }
    std::fs::write(path, bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::ranges::local_ms;
    use crate::history::test_support::{SERVER, history, play_row};

    fn rows(n: usize) -> Vec<StatRow> {
        (0..n)
            .map(|i| StatRow {
                title: format!("{i}"),
                plays: (n - i) as u64,
                ..StatRow::default()
            })
            .collect()
    }

    #[test]
    fn an_almost_empty_year_keeps_only_the_fixed_slides() {
        let data = build_recap_data(Summary::default(), 2026, false);
        assert_eq!(
            slide_ids(&data),
            [
                SlideId::Intro,
                SlideId::Minutes,
                SlideId::Personality,
                SlideId::Summary
            ]
        );
        assert_eq!(data.peak_month, None);
    }

    #[test]
    fn shows_five_of_each_list_with_shares_over_all_genres() {
        let summary = Summary {
            top_tracks: rows(7),
            top_genres: rows(7),
            ..Summary::default()
        };
        let data = build_recap_data(summary, 2026, false);
        assert_eq!(data.top_songs.len(), TOP);
        assert_eq!(data.genres.len(), TOP);
        assert!((data.genres[0].share - 7.0 / 28.0).abs() < 1e-9);
    }

    #[test]
    fn a_full_year_gets_every_slide() {
        let mut played = Vec::new();
        for day in 1..=3 {
            played.push(play_row(1, local_ms(2026, 3, day, 12, 0)));
            played.push(play_row(7, local_ms(2026, 5, day, 23, 0)));
        }
        played.push(play_row(4, local_ms(2025, 6, 1, 12, 0)));
        let history = history(&played);
        let data = load_recap(&history, SERVER, 2026).unwrap().unwrap();
        assert!(data.has_earlier_history);
        assert_eq!(slide_ids(&data).len(), 13);
        assert_eq!(
            data.peak_month.map(|m| m.month),
            Some("2026-05".to_string())
        );
        assert_eq!(load_recap(&history, SERVER, 2024).unwrap(), None);
    }

    fn target_dir() -> std::path::PathBuf {
        let dir = std::env::current_dir()
            .unwrap()
            .join("target")
            .join("recap-test");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn png() -> Vec<u8> {
        let mut data = PNG_MAGIC.to_vec();
        data.extend_from_slice(&[0; 16]);
        data
    }

    #[test]
    fn writes_a_png_to_an_absolute_path() {
        let path = target_dir().join("ok.png");
        let _ = std::fs::remove_file(&path);
        save_png(&path, &png()).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), png());
    }

    #[test]
    fn rejects_other_data_extensions_and_relative_paths() {
        let dir = target_dir();
        assert!(save_png(&dir.join("x.png"), b"not a png").is_err());
        assert!(save_png(&dir.join("x.exe"), &png()).is_err());
        assert!(save_png(&dir.join("x"), &png()).is_err());
        assert!(save_png(Path::new("relative.png"), &png()).is_err());
    }
}
