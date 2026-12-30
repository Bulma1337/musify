//! When a line is shown, and the user's own offset per track. The maths of a position in the song
//! (active line, smooth clock) is in `clock`.

use serde_json::{Map, Value};

pub use super::clock::{PlaybackClock, active_line_index};
use crate::model::Lyrics;
use crate::persist::Persist;

pub const OFFSET_STEP_MS: i64 = 100;
pub const OFFSET_LIMIT_MS: i64 = 10_000;

const OFFSETS_FILE: &str = "lyrics.json";
const OFFSETS_KEY: &str = "musify.lyrics.offsets";

/// Position at which a line is shown, including the lyrics' own offset and the user's per-track
/// offset. This is also where a click on the line seeks to.
pub fn display_start_ms(lyrics: &Lyrics, start_ms: i64, user_offset_ms: i64) -> u64 {
    let shown = start_ms
        .saturating_add(lyrics.offset_ms)
        .saturating_add(user_offset_ms);
    u64::try_from(shown).unwrap_or(0)
}

/// Rounded to the nearest step, then kept within the limit.
fn clamp_offset(ms: i64) -> i64 {
    let steps = ms
        .saturating_add(OFFSET_STEP_MS / 2)
        .div_euclid(OFFSET_STEP_MS);
    steps
        .saturating_mul(OFFSET_STEP_MS)
        .clamp(-OFFSET_LIMIT_MS, OFFSET_LIMIT_MS)
}

fn offsets(persist: &Persist) -> Map<String, Value> {
    persist
        .read(OFFSETS_FILE, OFFSETS_KEY)
        .unwrap_or_else(|| offsets_of_version_1(persist))
}

/// Version 1 kept every offset as an entry of its own in its WebView.
fn offsets_of_version_1(persist: &Persist) -> Map<String, Value> {
    let entries = persist.read_webview().into_iter();
    let offsets = entries.filter_map(|(key, value)| {
        let track = key.strip_prefix("musify.lyrics.offset.")?;
        let ms: f64 = value.as_str()?.parse().ok()?;
        Some((track.to_owned(), ms.into()))
    });
    offsets.collect()
}

/// User offset for a track in ms; positive = lyrics appear later. Only the first call reads the file.
pub fn lyrics_offset(persist: &Persist, track_id: &str) -> i64 {
    offsets(persist)
        .get(track_id)
        .and_then(Value::as_f64)
        .map_or(0, |ms| clamp_offset(ms.round() as i64))
}

/// Saves the offset and returns the value that was kept. Zero removes the entry.
pub fn set_lyrics_offset(persist: &Persist, track_id: &str, offset_ms: i64) -> i64 {
    let value = clamp_offset(offset_ms);
    let mut all = offsets(persist);
    if value == 0 {
        all.remove(track_id);
    } else {
        all.insert(track_id.to_owned(), value.into());
    }
    persist.write(OFFSETS_FILE, OFFSETS_KEY, &all);
    value
}

/// One step later (`direction` 1) or earlier (-1). Returns the new offset.
pub fn nudge_lyrics_offset(persist: &Persist, track_id: &str, direction: i64) -> i64 {
    let step = direction.signum() * OFFSET_STEP_MS;
    set_lyrics_offset(persist, track_id, lyrics_offset(persist, track_id) + step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_display_time_adds_both_offsets_and_never_goes_negative() {
        let lyrics = Lyrics {
            synced: true,
            offset_ms: -500,
            ..Default::default()
        };
        assert_eq!(display_start_ms(&lyrics, 10_000, 200), 9_700);
        assert_eq!(display_start_ms(&lyrics, 100, 0), 0);
    }

    #[test]
    fn offsets_are_rounded_to_steps_and_clamped() {
        for (input, expected) in [
            (123, 100),
            (150, 200),
            (-150, -100),
            (-151, -200),
            (99_999, 10_000),
            (i64::MIN, -10_000),
        ] {
            assert_eq!(clamp_offset(input), expected, "{input}");
        }
    }

    #[test]
    fn offsets_are_saved_per_track() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        assert_eq!(lyrics_offset(&persist, "t1"), 0);
        assert_eq!(set_lyrics_offset(&persist, "t1", 300), 300);
        assert_eq!(nudge_lyrics_offset(&persist, "t1", 1), 400);
        assert_eq!(nudge_lyrics_offset(&persist, "t2", -1), -100);
        persist.flush();

        let persist = Persist::new(dir.path().into());
        assert_eq!(lyrics_offset(&persist, "t1"), 400);
        assert_eq!(lyrics_offset(&persist, "t2"), -100);
        set_lyrics_offset(&persist, "t1", 0);
        assert!(!offsets(&persist).contains_key("t1"));
        assert_eq!(lyrics_offset(&persist, "t3"), 0);
    }

    #[test]
    fn offsets_of_version_1_are_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        persist.write(
            "webview.json",
            "localStorage",
            &serde_json::json!({ "musify.lyrics.offset.t1": "300", "musify.layout": "{}" }),
        );
        assert_eq!(lyrics_offset(&persist, "t1"), 300);
        set_lyrics_offset(&persist, "t2", 100);
        assert_eq!(lyrics_offset(&persist, "t1"), 300);
        set_lyrics_offset(&persist, "t1", 0);
        assert_eq!(lyrics_offset(&persist, "t1"), 0);
    }
}
