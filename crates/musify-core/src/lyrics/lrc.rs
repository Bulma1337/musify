//! LRC text (also the "enhanced" variant with word timing) into the lyrics model and back.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::model::{LyricLine, LyricWord, Lyrics, LyricsSource};

/// Tags from the header of an LRC file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LrcMeta {
    pub artist: Option<String>,
    pub title: Option<String>,
    pub album: Option<String>,
    /// Track length from `[length:mm:ss]`.
    pub length_ms: Option<i64>,
    /// `[offset:±ms]` exactly as written: positive values make lines appear earlier.
    pub offset_ms: Option<i64>,
    pub language: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LrcDocument {
    /// `None` when the text contains no lyric lines at all.
    pub lyrics: Option<Lyrics>,
    pub meta: LrcMeta,
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("a constant pattern")
}

// `[0-9]`, not `\d`: the latter also matches digits of other scripts, which cannot be parsed.

/// `[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss]` or `[mm:ss:xx]` at the start of a line.
static LINE_STAMP: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^\s*\[([0-9]{1,3}):([0-9]{1,2})(?:[.:]([0-9]{1,3}))?\]"));
/// `<mm:ss.xx>` inside a line (enhanced LRC word timing).
static WORD_STAMP: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"<([0-9]{1,3}):([0-9]{1,2})(?:[.:]([0-9]{1,3}))?>"));
/// `[key:value]` header tag such as `[ar:Artist]`.
static META_TAG: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^\s*\[([A-Za-z#]+):\s*(.*?)\s*\]\s*$"));
static LENGTH: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^([0-9]+):([0-9]{1,2})(?:[.:]([0-9]{1,3}))?$"));

fn stamp_to_ms(found: &Captures<'_>) -> i64 {
    // Only digits get here, so parsing fails on overflow alone.
    let number = |digits: &str| digits.parse::<i64>().unwrap_or(i64::MAX);
    // "5" = deciseconds, "50" = centiseconds, "500" = milliseconds.
    let fraction_ms = found
        .get(3)
        .map_or(0, |f| number(&format!("{:0<3}", f.as_str())[..3]));
    number(&found[1])
        .saturating_mul(60)
        .saturating_add(number(&found[2]))
        .saturating_mul(1000)
        .saturating_add(fraction_ms)
}

/// The integer a text starts with, like JavaScript's `parseInt`.
fn leading_int(text: &str) -> Option<i64> {
    let text = text.trim_start();
    let (sign, digits) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    Some(sign * digits[..end].parse::<i64>().unwrap_or(i64::MAX))
}

fn apply_meta(meta: &mut LrcMeta, key: &str, value: &str) {
    match key.to_ascii_lowercase().as_str() {
        "ar" => meta.artist = Some(value.to_owned()),
        "ti" => meta.title = Some(value.to_owned()),
        "al" => meta.album = Some(value.to_owned()),
        "length" => meta.length_ms = LENGTH.captures(value).map(|c| stamp_to_ms(&c)),
        "offset" => {
            if let Some(parsed) = leading_int(value.strip_prefix('+').unwrap_or(value)) {
                meta.offset_ms = Some(parsed);
            }
        }
        "la" | "lang" if !value.is_empty() => meta.language = Some(value.to_lowercase()),
        _ => {}
    }
}

/// Splits `text` at `<mm:ss.xx>` markers into words and the plain line. `None` when the line has no
/// word timing. Text in front of the first marker is sung from `line_start_ms` on; a marker without
/// text only closes the previous word.
fn parse_words(text: &str, line_start_ms: i64) -> Option<(Vec<LyricWord>, String)> {
    let markers: Vec<(i64, std::ops::Range<usize>)> = WORD_STAMP
        .captures_iter(text)
        .filter_map(|c| c.get(0).map(|m| (stamp_to_ms(&c), m.range())))
        .collect();

    let mut words: Vec<LyricWord> = Vec::new();
    let lead = &text[..markers.first()?.1.start];
    if !lead.trim().is_empty() {
        words.push(LyricWord {
            start_ms: line_start_ms,
            end_ms: None,
            text: lead.to_owned(),
        });
    }

    for (i, (start, range)) in markers.iter().enumerate() {
        let next = markers.get(i + 1).map_or(text.len(), |m| m.1.start);
        let segment = &text[range.end..next];
        let blank = segment.trim().is_empty();
        if let Some(previous) = words.last_mut() {
            previous.end_ms.get_or_insert(*start);
            if blank {
                previous.text.push_str(segment);
            }
        }
        if !blank {
            words.push(LyricWord {
                start_ms: *start,
                end_ms: None,
                text: segment.to_owned(),
            });
        }
    }

    if let Some(last) = words.last_mut() {
        let length = last.text.trim_end().len();
        last.text.truncate(length);
    }
    let joined: String = words.iter().map(|w| w.text.as_str()).collect();
    let plain = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    Some((words, plain))
}

/// Parses LRC text (also the "enhanced" variant with `<mm:ss.xx>` word timing).
///
/// - Several stamps in front of a line repeat it at each time (choruses).
/// - Lines are sorted by time. A stamp without text is a timed spacer (empty text).
/// - `[offset:+500]` makes lines appear 500 ms earlier; it is stored as `offset_ms: -500` because the
///   model's displayed time is `start_ms + offset_ms`.
/// - Text without any stamps becomes unsynced lines (blank lines stay as spacers).
pub fn parse_lrc_document(input: &str, source: LyricsSource) -> LrcDocument {
    let mut meta = LrcMeta::default();
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    // CRLF, CR and LF all end a line.
    let input = input.replace("\r\n", "\n").replace('\r', "\n");

    let mut timed: Vec<LyricLine> = Vec::new();
    let mut unstamped: Vec<&str> = Vec::new();
    let mut saw_stamp = false;

    for raw_line in input.split('\n') {
        let mut stamps = Vec::new();
        let mut rest = raw_line;
        while let Some(found) = LINE_STAMP.captures(rest) {
            stamps.push(stamp_to_ms(&found));
            rest = &rest[found[0].len()..];
        }

        let Some(&first_stamp) = stamps.first() else {
            match META_TAG.captures(raw_line) {
                Some(tag) => apply_meta(&mut meta, &tag[1], &tag[2]),
                None => unstamped.push(raw_line.trim_end()),
            }
            continue;
        };

        saw_stamp = true;
        let (words, text) = match parse_words(rest, first_stamp) {
            Some((words, plain)) => (words, plain),
            None => (Vec::new(), rest.trim().to_owned()),
        };
        for &stamp in &stamps {
            let shift = stamp.saturating_sub(first_stamp);
            let words = (!words.is_empty()).then(|| {
                words
                    .iter()
                    .map(|w| LyricWord {
                        start_ms: w.start_ms.saturating_add(shift),
                        end_ms: w.end_ms.map(|end| end.saturating_add(shift)),
                        text: w.text.clone(),
                    })
                    .collect()
            });
            timed.push(LyricLine {
                start_ms: Some(stamp),
                text: text.clone(),
                words,
            });
        }
    }

    let language = meta.language.clone();
    if saw_stamp {
        // Stable: lines with the same stamp keep their order.
        timed.sort_by_key(|line| line.start_ms);
        let has_text = timed.iter().any(|line| !line.text.is_empty());
        let lyrics = has_text.then(|| Lyrics {
            synced: true,
            lines: timed,
            offset_ms: meta.offset_ms.map_or(0, i64::saturating_neg),
            language,
            source,
        });
        return LrcDocument { lyrics, meta };
    }

    let filled = |text: &&str| !text.trim().is_empty();
    let lyrics = unstamped.iter().position(filled).map(|first| {
        let last = unstamped.iter().rposition(filled).unwrap_or(first);
        let lines = unstamped[first..=last]
            .iter()
            .map(|text| LyricLine {
                start_ms: None,
                text: if filled(text) {
                    (*text).to_owned()
                } else {
                    String::new()
                },
                words: None,
            })
            .collect();
        Lyrics {
            synced: false,
            lines,
            offset_ms: 0,
            language,
            source,
        }
    });
    LrcDocument { lyrics, meta }
}

/// `parse_lrc_document` for callers that only want the lyrics.
pub fn parse_lrc(input: &str, source: LyricsSource) -> Option<Lyrics> {
    parse_lrc_document(input, source).lyrics
}

/// `[mm:ss.xx]` for a time in ms.
fn lrc_stamp(ms: i64) -> String {
    let centis = ms.max(0).saturating_add(5) / 10;
    format!(
        "[{:02}:{:02}.{:02}]",
        centis / 6000,
        centis / 100 % 60,
        centis % 100
    )
}

/// Writes lyrics as LRC text (the offset is applied to the stamps; word timing is dropped). Unsynced
/// lyrics become plain lines, which `parse_lrc` reads back as unsynced.
pub fn to_lrc(lyrics: &Lyrics) -> String {
    let lines: Vec<String> = lyrics
        .lines
        .iter()
        .map(|line| {
            if lyrics.synced {
                let start = line.start_ms.unwrap_or(0).saturating_add(lyrics.offset_ms);
                format!("{}{}", lrc_stamp(start), line.text)
            } else {
                line.text.clone()
            }
        })
        .collect();
    format!("{}\n", lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(input: &str) -> Lyrics {
        parse_lrc(input, LyricsSource::Lrclib).expect("lyrics")
    }

    fn timed(lyrics: &Lyrics) -> Vec<(i64, &str)> {
        lyrics
            .lines
            .iter()
            .map(|l| (l.start_ms.unwrap(), l.text.as_str()))
            .collect()
    }

    fn texts(lyrics: &Lyrics) -> Vec<&str> {
        lyrics.lines.iter().map(|l| l.text.as_str()).collect()
    }

    fn word(start_ms: i64, end_ms: Option<i64>, text: &str) -> LyricWord {
        LyricWord {
            start_ms,
            end_ms,
            text: text.to_owned(),
        }
    }

    #[test]
    fn parses_centisecond_millisecond_and_whole_second_stamps() {
        let lyrics = parse("[00:12.34]one\n[01:02.345]two\n[02:03]three");
        assert!(lyrics.synced);
        assert_eq!(
            timed(&lyrics),
            [(12_340, "one"), (62_345, "two"), (123_000, "three")]
        );
        assert_eq!(lyrics.source, LyricsSource::Lrclib);
        assert_eq!(lyrics.offset_ms, 0);
    }

    #[test]
    fn a_single_fraction_digit_is_deciseconds() {
        assert_eq!(parse("[00:01.5]x").lines[0].start_ms, Some(1500));
    }

    #[test]
    fn several_stamps_repeat_a_line_and_lines_are_sorted() {
        let lyrics = parse("[00:30.00][01:00.00]chorus\n[00:10.00]verse");
        assert_eq!(
            timed(&lyrics),
            [(10_000, "verse"), (30_000, "chorus"), (60_000, "chorus")]
        );
    }

    #[test]
    fn handles_crlf_a_bom_and_surrounding_whitespace() {
        let lyrics = parse("\u{feff}[00:01.00]a  \r\n[00:02.00]b\r\n");
        assert_eq!(texts(&lyrics), ["a", "b"]);
    }

    #[test]
    fn reads_metadata_tags() {
        let document = parse_lrc_document(
            "[ar:Aurora Lane]\n[ti:Song 1]\n[al:Morning Static]\n[length:03:21]\n[la:DE]\n[00:01.00]hi",
            LyricsSource::Lrclib,
        );
        assert_eq!(
            document.meta,
            LrcMeta {
                artist: Some("Aurora Lane".into()),
                title: Some("Song 1".into()),
                album: Some("Morning Static".into()),
                length_ms: Some(201_000),
                offset_ms: None,
                language: Some("de".into()),
            }
        );
        let lyrics = document.lyrics.unwrap();
        assert_eq!(lyrics.language.as_deref(), Some("de"));
        assert_eq!(lyrics.lines.len(), 1);
    }

    #[test]
    fn a_positive_offset_makes_lines_appear_earlier() {
        let early = parse_lrc_document("[offset:+500]\n[00:10.00]x", LyricsSource::Lrclib);
        assert_eq!(early.meta.offset_ms, Some(500));
        let lyrics = early.lyrics.unwrap();
        assert_eq!(lyrics.offset_ms, -500);
        assert_eq!(lyrics.lines[0].start_ms.unwrap() + lyrics.offset_ms, 9_500);

        assert_eq!(parse("[offset:-250]\n[00:10.00]x").offset_ms, 250);
    }

    #[test]
    fn timed_empty_lines_are_spacers_and_untimed_blank_lines_are_ignored() {
        let lyrics = parse("[00:01.00]a\n\n[00:05.00]\n[00:09.00]b");
        assert_eq!(texts(&lyrics), ["a", "", "b"]);
        assert_eq!(lyrics.lines[1].start_ms, Some(5_000));
    }

    #[test]
    fn parses_enhanced_word_timing() {
        let lyrics = parse("[00:10.00]<00:10.00>Hello <00:10.50>big <00:11.00>world<00:11.80>");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Hello big world");
        assert_eq!(
            line.words,
            Some(vec![
                word(10_000, Some(10_500), "Hello "),
                word(10_500, Some(11_000), "big "),
                word(11_000, Some(11_800), "world"),
            ])
        );
    }

    #[test]
    fn the_last_word_stays_open_and_repeated_lines_are_shifted() {
        let lyrics = parse("[00:10.00][00:20.00]<00:10.00>la <00:10.40>la");
        assert_eq!(lyrics.lines.len(), 2);
        assert_eq!(
            lyrics.lines[1].words,
            Some(vec![
                word(20_000, Some(20_400), "la "),
                word(20_400, None, "la"),
            ])
        );
    }

    #[test]
    fn word_timed_lines_keep_every_letter() {
        let lyrics = parse("[00:10.00]<00:10.00>Yes <00:10.50>sister <00:11.00>kiss  ");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Yes sister kiss");
        let words: Vec<&str> = line
            .words
            .as_ref()
            .unwrap()
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(words, ["Yes ", "sister ", "kiss"]);
    }

    #[test]
    fn text_before_the_first_word_marker_starts_at_the_line_stamp() {
        let lyrics = parse("[00:05.00]Oh <00:05.50>yeah");
        let line = &lyrics.lines[0];
        assert_eq!(line.text, "Oh yeah");
        assert_eq!(
            line.words.as_ref().unwrap()[0],
            word(5_000, Some(5_500), "Oh ")
        );
    }

    #[test]
    fn text_without_stamps_is_unsynced() {
        let lyrics = parse("\nfirst line\r\nsecond line\n\nthird after gap\n\n");
        assert!(!lyrics.synced);
        assert_eq!(
            texts(&lyrics),
            ["first line", "second line", "", "third after gap"]
        );
        assert!(lyrics.lines.iter().all(|l| l.start_ms.is_none()));
    }

    #[test]
    fn empty_input_has_no_lyrics() {
        for input in ["", "[ar:Nobody]\n\n", "[00:01.00]\n[00:02.00]"] {
            assert_eq!(parse_lrc(input, LyricsSource::Lrclib), None, "{input:?}");
        }
    }

    #[test]
    fn written_synced_lyrics_parse_back_to_the_same_lines_and_times() {
        let lyrics = parse("[00:01.50]One\n[01:02.25]Two\n[offset:+100]");
        let back = parse_lrc(&to_lrc(&lyrics), LyricsSource::Local).unwrap();
        assert!(back.synced);
        assert_eq!(back.offset_ms, 0);
        let shown = |l: &Lyrics| -> Vec<(i64, String)> {
            l.lines
                .iter()
                .map(|line| (line.start_ms.unwrap() + l.offset_ms, line.text.clone()))
                .collect()
        };
        assert_eq!(shown(&back), shown(&lyrics));
    }

    #[test]
    fn unsynced_lyrics_are_written_as_plain_lines() {
        let lyrics = parse_lrc("First line\nSecond line", LyricsSource::Server).unwrap();
        assert_eq!(to_lrc(&lyrics), "First line\nSecond line\n");
        let back = parse_lrc(&to_lrc(&lyrics), LyricsSource::Local).unwrap();
        assert!(!back.synced);
    }
}
