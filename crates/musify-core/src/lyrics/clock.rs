//! What the lyrics views show at a playback position: the smoothed clock, the active line, the fill
//! of its words and where to scroll. Pure, so it can be tested without a screen or timers.

use std::time::Instant;

use crate::model::{LyricLine, LyricWord, Lyrics};

/// The player's position may lag the interpolated one by this much before we jump back.
const HOLD_TOLERANCE_MS: u64 = 250;
/// Length of a last word that has neither an end nor a following line.
const LAST_WORD_MS: i64 = 600;

/// How often the full view needs a new position when there is nothing to fill word by word.
pub const LINE_INTERVAL_MS: u64 = 50;
/// The same for the preview card in the side panel.
pub const PREVIEW_INTERVAL_MS: u64 = 100;

/// How long manual scrolling keeps the view from jumping back to the active line.
pub const AUTO_SCROLL_PAUSE_MS: u64 = 5_000;
/// Where the active line sits in the viewport, measured from the top.
pub const FOCUS_POSITION: f32 = 1.0 / 3.0;
/// Space kept free above and below a line that is brought into view.
pub const EDGE_MARGIN_PX: f32 = 24.0;

// --- Smooth playback clock -----------------------------------------------------------------------

/// Interpolates between position reports (~10 Hz) with a monotonic clock. "Running" means playing,
/// not buffering and with a current track.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaybackClock {
    base_position: u64,
    base_time: Option<Instant>,
    running: bool,
    /// Never display less than this until the next report (avoids small jumps backwards).
    floor: u64,
}

impl PlaybackClock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a report from the player. `snap` discards interpolation (seek, track change, restart).
    pub fn update(&mut self, position_ms: u64, running: bool, now: Instant, snap: bool) {
        let estimate = self.now(now);
        let lag = estimate.saturating_sub(position_ms);
        let hold = !snap && running && self.running && lag > 0 && lag < HOLD_TOLERANCE_MS;
        self.floor = if hold { estimate } else { 0 };
        self.base_position = position_ms;
        self.base_time = Some(now);
        self.running = running;
    }

    /// The position to show at `now`.
    pub fn now(&self, now: Instant) -> u64 {
        let elapsed = match self.base_time {
            Some(base) if self.running => now.saturating_duration_since(base).as_millis() as u64,
            _ => 0,
        };
        self.base_position.saturating_add(elapsed).max(self.floor)
    }
}

// --- Lines -----------------------------------------------------------------------------------------

/// The playback position on the lyrics' own time line: what `LyricLine::start_ms` is compared with.
pub fn lyric_time_ms(position_ms: u64, lyrics: &Lyrics, user_offset_ms: i64) -> i64 {
    i64::try_from(position_ms)
        .unwrap_or(i64::MAX)
        .saturating_sub(lyrics.offset_ms.saturating_add(user_offset_ms))
}

/// The last line whose `start_ms` is at or before `time_ms`; `None` before the first one. Lines must
/// be sorted by `start_ms`; lines without one count as later.
pub fn active_line_index(lines: &[LyricLine], time_ms: i64) -> Option<usize> {
    lines
        .partition_point(|line| line.start_ms.is_some_and(|start| start <= time_ms))
        .checked_sub(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineState {
    Past,
    Active,
    Upcoming,
}

pub fn line_state(index: usize, active: Option<usize>) -> LineState {
    match active {
        Some(active) if index < active => LineState::Past,
        Some(active) if index == active => LineState::Active,
        _ => LineState::Upcoming,
    }
}

/// The lines of the preview card: without spacers. Its active line is counted within these.
pub fn preview_lines(lyrics: &Lyrics) -> Vec<LyricLine> {
    lyrics
        .lines
        .iter()
        .filter(|line| !line.text.trim().is_empty())
        .cloned()
        .collect()
}

// --- Words -----------------------------------------------------------------------------------------

/// Whether any line is filled word by word, which needs a position every frame.
pub fn has_word_timing(lyrics: &Lyrics) -> bool {
    lyrics
        .lines
        .iter()
        .any(|line| line.words.as_ref().is_some_and(|w| !w.is_empty()))
}

/// End of the word at `index`: its own end, else the next word's start, else the next line's.
fn word_end_ms(words: &[LyricWord], index: usize, next_line_start_ms: Option<i64>) -> i64 {
    let start = words[index].start_ms;
    words[index]
        .end_ms
        .or_else(|| words.get(index + 1).map(|w| w.start_ms))
        .or(next_line_start_ms)
        .unwrap_or_else(|| start.saturating_add(LAST_WORD_MS))
        .max(start.saturating_add(1))
}

/// Fill ratio (0..1) of one word at lyric time `time_ms`.
fn word_progress(time_ms: i64, start_ms: i64, end_ms: i64) -> f32 {
    if time_ms <= start_ms {
        0.0
    } else if time_ms >= end_ms {
        1.0
    } else {
        (time_ms - start_ms) as f32 / (end_ms - start_ms) as f32
    }
}

/// How far each word of the active line is filled, in word order; empty without word timing.
pub fn word_fills(line: &LyricLine, time_ms: i64, next_line_start_ms: Option<i64>) -> Vec<f32> {
    let words = line.words.as_deref().unwrap_or_default();
    words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let end = word_end_ms(words, i, next_line_start_ms);
            word_progress(time_ms, word.start_ms, end)
        })
        .collect()
}

// --- Scrolling -------------------------------------------------------------------------------------

/// Scroll position that puts a line at `FOCUS_POSITION` of the viewport. `line_top` is measured in
/// the scrolled content. A line taller than the space below the focus position is moved up until all
/// of it is visible (as far as the viewport allows), so long wrapped lines are never cut off. The
/// view still has to limit the result to its scroll range.
pub fn focus_scroll_top(line_top: f32, line_height: f32, viewport: f32) -> f32 {
    let mut target = line_top - viewport * FOCUS_POSITION;
    let overflow = line_top + line_height - target - (viewport - EDGE_MARGIN_PX);
    if overflow > 0.0 {
        target += overflow;
    }
    target.min(line_top - EDGE_MARGIN_PX).max(0.0)
}

/// How far the preview card moves its lines up: the active one to the top, but never so far that
/// empty space shows below.
pub fn preview_shift(line_top: f32, content_height: f32, viewport: f32) -> f32 {
    line_top.min((content_height - viewport).max(0.0))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn line(start_ms: i64, text: &str) -> LyricLine {
        LyricLine {
            start_ms: Some(start_ms),
            text: text.to_owned(),
            words: None,
        }
    }

    fn lines() -> Vec<LyricLine> {
        [1000, 2000, 2000, 5000]
            .iter()
            .map(|&start| line(start, "l"))
            .collect()
    }

    #[test]
    fn no_line_is_active_before_the_first_one() {
        assert_eq!(active_line_index(&lines(), 0), None);
        assert_eq!(active_line_index(&lines(), 999), None);
        assert_eq!(active_line_index(&[], 5000), None);
    }

    #[test]
    fn the_last_line_that_started_is_active() {
        let lines = lines();
        for (time, expected) in [
            (1000, 0),
            (1999, 0),
            (2000, 2),
            (4999, 2),
            (5000, 3),
            (999_999, 3),
        ] {
            assert_eq!(active_line_index(&lines, time), Some(expected), "{time}");
        }
    }

    #[test]
    fn the_search_agrees_with_a_linear_scan() {
        let many: Vec<LyricLine> = (0..500).map(|i| line(i * 700, "")).collect();
        for time in [0, 1, 699, 700, 12_345, 349_300, 400_000] {
            let expected = many.iter().rposition(|l| l.start_ms.unwrap() <= time);
            assert_eq!(active_line_index(&many, time), expected);
        }
    }

    #[test]
    fn line_states_follow_the_active_line() {
        assert_eq!(line_state(0, None), LineState::Upcoming);
        assert_eq!(line_state(0, Some(1)), LineState::Past);
        assert_eq!(line_state(1, Some(1)), LineState::Active);
        assert_eq!(line_state(2, Some(1)), LineState::Upcoming);
    }

    #[test]
    fn offsets_move_the_lyric_time() {
        let lyrics = Lyrics {
            offset_ms: -500,
            ..Default::default()
        };
        assert_eq!(lyric_time_ms(10_000, &lyrics, 200), 10_300);
        assert_eq!(lyric_time_ms(0, &lyrics, 1_000), -500);
    }

    #[test]
    fn words_fill_up_to_their_end() {
        let word = |start_ms, end_ms| LyricWord {
            start_ms,
            end_ms,
            text: "la ".into(),
        };
        let line = LyricLine {
            start_ms: Some(1000),
            text: "la la la".into(),
            words: Some(vec![
                word(1000, Some(1200)),
                word(1400, None),
                word(1800, None),
            ]),
        };
        // The second word ends where the third starts, the last one at the next line.
        assert_eq!(word_fills(&line, 1100, Some(2200)), [0.5, 0.0, 0.0]);
        assert_eq!(word_fills(&line, 1600, Some(2200)), [1.0, 0.5, 0.0]);
        assert_eq!(word_fills(&line, 2000, Some(2200)), [1.0, 1.0, 0.5]);
        // Without a next line the last word lasts 600 ms.
        assert_eq!(word_fills(&line, 2100, None), [1.0, 1.0, 0.5]);
        assert!(word_fills(&lines()[0], 0, None).is_empty());
    }

    #[test]
    fn the_clock_interpolates_while_running_and_freezes_when_paused() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = PlaybackClock::new();
        clock.update(10_000, true, at(1_000), true);
        assert_eq!(clock.now(at(1_000)), 10_000);
        assert_eq!(clock.now(at(1_450)), 10_450);
        clock.update(10_450, false, at(1_450), false);
        assert_eq!(clock.now(at(9_000)), 10_450);
    }

    #[test]
    fn the_clock_snaps_on_a_seek() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = PlaybackClock::new();
        clock.update(10_000, true, at(0), true);
        clock.update(60_000, true, at(500), true);
        assert_eq!(clock.now(at(500)), 60_000);
        clock.update(2_000, true, at(600), true);
        assert_eq!(clock.now(at(600)), 2_000);
    }

    #[test]
    fn the_clock_holds_for_a_late_report_but_follows_large_corrections() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = PlaybackClock::new();
        clock.update(10_000, true, at(0), true);
        // 100 ms later the engine reports 10 060 (we showed 10 100): hold, then catch up.
        clock.update(10_060, true, at(100), false);
        assert_eq!(clock.now(at(100)), 10_100);
        assert_eq!(clock.now(at(200)), 10_160);
        // A report far behind is a real correction (e.g. after buffering).
        clock.update(8_000, true, at(300), false);
        assert_eq!(clock.now(at(300)), 8_000);
    }

    #[test]
    fn the_active_line_sits_a_third_down_and_tall_lines_stay_whole() {
        assert_eq!(focus_scroll_top(600.0, 40.0, 600.0), 400.0);
        // Too tall for the two thirds below: moved up until its end has its margin.
        assert_eq!(focus_scroll_top(600.0, 500.0, 600.0), 524.0);
        // Taller than the viewport: its start keeps the margin.
        assert_eq!(focus_scroll_top(600.0, 900.0, 600.0), 576.0);
        assert_eq!(focus_scroll_top(10.0, 40.0, 600.0), 0.0);
    }

    #[test]
    fn the_preview_stops_at_its_end() {
        assert_eq!(preview_shift(50.0, 400.0, 144.0), 50.0);
        assert_eq!(preview_shift(380.0, 400.0, 144.0), 256.0);
        assert_eq!(preview_shift(50.0, 100.0, 144.0), 0.0);
    }
}
