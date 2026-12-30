//! Lyrics from LRCLIB, the public database asked when the server has no synced text.

use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::Value;

use super::lrc::parse_lrc;
use crate::http;
use crate::model::{Lyrics, LyricsSource, Track};
use crate::provider::{ErrorKind, ProviderError, Result};

const BASE_URL: &str = "https://lrclib.net/api";
const CLIENT_HEADER: &str = concat!(
    "Musify ",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/Bulma1337/musify)"
);
const TIMEOUT: Duration = Duration::from_millis(8_000);
/// Accepted difference between our track length and a search hit, in seconds.
const DURATION_TOLERANCE_S: f64 = 3.0;

/// Between two lookups nobody waits for.
const PAUSE: Duration = Duration::from_secs(1);
/// How long LRCLIB is left alone after it answered "too many requests".
const QUIET: Duration = Duration::from_secs(60);

static PACE: Mutex<Pace> = Mutex::new(Pace {
    asked: None,
    refused: None,
});

/// Keeps Musify from being a burden: LRCLIB is free and asks for no key.
struct Pace {
    asked: Option<Instant>,
    /// The last "too many requests".
    refused: Option<Instant>,
}

impl Pace {
    fn quiet(&self, now: Instant) -> Duration {
        self.refused.map_or(Duration::ZERO, |at| {
            (at + QUIET).saturating_duration_since(now)
        })
    }

    fn pause(&self, now: Instant) -> Duration {
        let pause = self.asked.map_or(Duration::ZERO, |at| {
            (at + PAUSE).saturating_duration_since(now)
        });
        pause.max(self.quiet(now))
    }

    fn note(&mut self, now: Instant, refused: bool) {
        self.asked = Some(now);
        if refused {
            self.refused = Some(now);
        }
    }
}

/// How long a lookup in the background has to wait until it is its turn.
pub fn background_pause() -> Duration {
    PACE.lock().pause(Instant::now())
}

/// LRCLIB wants to be asked less.
pub fn is_too_many(error: &ProviderError) -> bool {
    error.kind == ErrorKind::Server && error.code == Some(429)
}

/// One record as returned by LRCLIB.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Record {
    /// Seconds.
    duration: Option<f64>,
    instrumental: Option<bool>,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Record {
    fn is_instrumental(&self) -> bool {
        self.instrumental == Some(true)
    }

    fn synced(&self) -> Option<&str> {
        self.synced_lyrics.as_deref().filter(|t| !t.is_empty())
    }

    fn plain(&self) -> Option<&str> {
        self.plain_lyrics.as_deref().filter(|t| !t.is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LrclibResult {
    /// `None` when LRCLIB has nothing usable for the track.
    pub lyrics: Option<Lyrics>,
    /// LRCLIB marks the track as instrumental (there are no lyrics to find).
    pub instrumental: bool,
}

fn request() -> http::Request {
    http::Request {
        headers: vec![("Lrclib-Client".into(), CLIENT_HEADER.into())],
        timeout: Some(TIMEOUT),
        ..Default::default()
    }
}

fn url(path: &str, params: &[(&str, &str)]) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish();
    format!("{BASE_URL}{path}?{query}")
}

fn to_result(record: &Record) -> LrclibResult {
    if record.is_instrumental() {
        return LrclibResult {
            lyrics: None,
            instrumental: true,
        };
    }
    let parse = |text: &str| parse_lrc(text, LyricsSource::Lrclib);
    let lyrics = record
        .synced()
        .and_then(parse)
        .filter(|l| l.synced)
        .or_else(|| record.plain().and_then(parse));
    LrclibResult {
        lyrics,
        instrumental: false,
    }
}

/// Best search hit: duration within ±3 s, synced preferred, then the closest duration.
fn pick_best(records: Vec<Record>, duration_s: f64) -> Option<Record> {
    let mut best: Option<(f64, Record)> = None;
    for record in records {
        let Some(duration) = record.duration else {
            continue;
        };
        let distance = (duration - duration_s).abs();
        let synced = record.synced().is_some();
        let usable = record.is_instrumental() || synced || record.plain().is_some();
        if distance > DURATION_TOLERANCE_S || !usable {
            continue;
        }
        let rank = if synced && !record.is_instrumental() {
            0.0
        } else {
            1000.0
        };
        let score = rank + distance;
        // Ties keep the earlier hit.
        if best.as_ref().is_none_or(|(lowest, _)| score < *lowest) {
            best = Some((score, record));
        }
    }
    best.map(|(_, record)| record)
}

/// LRCLIB answered and will answer the same way next time (a request it does not accept).
fn is_refusal(error: &ProviderError) -> bool {
    error.kind == ErrorKind::Server
        && matches!(error.code, Some(400..=499))
        && !error.is_unreachable()
}

fn unexpected() -> ProviderError {
    ProviderError::new(ErrorKind::InvalidResponse, "Unexpected answer from LRCLIB")
}

/// Looks lyrics up on LRCLIB: exact match via `/api/get`, then `/api/search` as fallback on 404.
/// An error means that LRCLIB could not be asked, not that it has nothing.
pub fn fetch_lrclib(track: &Track) -> Result<LrclibResult> {
    if PACE.lock().quiet(Instant::now()) > Duration::ZERO {
        let message = "LRCLIB wants to be asked later";
        return Err(ProviderError::with_code(ErrorKind::Server, message, 429));
    }
    let result = fetch_with(track, &|url| http::json(url, request()));
    let refused = result.as_ref().is_err_and(is_too_many);
    PACE.lock().note(Instant::now(), refused);
    result
}

fn fetch_with(track: &Track, get: &dyn Fn(&str) -> Result<Value>) -> Result<LrclibResult> {
    let artist = track
        .artists
        .first()
        .map_or(track.artist_line.as_str(), |a| a.name.as_str());
    let duration_s = track.duration_ms.saturating_add(500) / 1000;
    let duration = duration_s.to_string();
    let mut params = vec![
        ("track_name", track.title.as_str()),
        ("artist_name", artist),
    ];
    if let Some(album) = track.album.as_ref().filter(|a| !a.name.is_empty()) {
        params.push(("album_name", album.name.as_str()));
    }
    if duration_s > 0 {
        params.push(("duration", duration.as_str()));
    }

    match get(&url("/get", &params)) {
        Ok(answer) => {
            let record: Record = serde_json::from_value(answer).map_err(|_| unexpected())?;
            return Ok(to_result(&record));
        }
        Err(e) if e.kind == ErrorKind::NotFound => {}
        Err(e) if is_refusal(&e) => return Ok(LrclibResult::default()),
        Err(e) => return Err(e),
    }

    // Without a length no hit can be matched, so there is nothing to search for.
    if duration_s == 0 {
        return Ok(LrclibResult::default());
    }
    let search = url(
        "/search",
        &[
            ("track_name", track.title.as_str()),
            ("artist_name", artist),
        ],
    );
    let hits = match get(&search) {
        Ok(Value::Array(hits)) => hits,
        Ok(_) => return Err(unexpected()),
        Err(e) if e.kind == ErrorKind::NotFound || is_refusal(&e) => {
            return Ok(LrclibResult::default());
        }
        Err(e) => return Err(e),
    };
    // One malformed hit does not spoil the others.
    let records: Vec<Record> = hits
        .into_iter()
        .filter_map(|hit| serde_json::from_value(hit).ok())
        .collect();
    Ok(pick_best(records, duration_s as f64)
        .map(|best| to_result(&best))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;
    use crate::model::{AlbumRef, ArtistRef};

    #[test]
    fn asks_once_a_second_and_leaves_it_alone_after_too_many() {
        let second = Duration::from_secs(1);
        let start = Instant::now();
        let mut pace = Pace {
            asked: None,
            refused: None,
        };
        assert_eq!(pace.pause(start), Duration::ZERO);
        pace.note(start, false);
        assert_eq!(pace.pause(start), second);
        assert_eq!(pace.quiet(start), Duration::ZERO);
        assert_eq!(pace.pause(start + second), Duration::ZERO);

        pace.note(start, true);
        assert_eq!(pace.quiet(start + second), 59 * second);
        assert_eq!(pace.pause(start + second), 59 * second);
        assert_eq!(pace.pause(start + 60 * second), Duration::ZERO);
    }

    fn track() -> Track {
        Track {
            id: "t1".into(),
            title: "Song 1".into(),
            artists: vec![ArtistRef {
                id: Some("a1".into()),
                name: "Aurora Lane".into(),
            }],
            artist_line: "Aurora Lane".into(),
            album: Some(AlbumRef {
                id: "al1".into(),
                name: "Morning Static".into(),
            }),
            duration_ms: 181_400,
            ..Default::default()
        }
    }

    fn record(extra: Value) -> Value {
        let mut record = json!({
            "id": 1,
            "trackName": "Song 1",
            "artistName": "Aurora Lane",
            "albumName": "Morning Static",
            "duration": 181,
            "instrumental": false,
            "plainLyrics": "plain one\nplain two",
            "syncedLyrics": "[00:01.00]synced one\n[00:05.00]synced two",
        });
        for (key, value) in extra.as_object().unwrap() {
            record[key] = value.clone();
        }
        record
    }

    /// Runs a lookup against canned answers and returns the addresses asked for.
    fn ask(get: Result<Value>, search: Result<Value>) -> (Result<LrclibResult>, Vec<url::Url>) {
        let calls = RefCell::new(Vec::new());
        let result = fetch_with(&track(), &|address: &str| {
            let address = url::Url::parse(address).unwrap();
            let answer = if address.path() == "/api/get" {
                get.clone()
            } else {
                search.clone()
            };
            calls.borrow_mut().push(address);
            answer
        });
        (result, calls.into_inner())
    }

    fn params(address: &url::Url) -> HashMap<String, String> {
        address.query_pairs().into_owned().collect()
    }

    fn not_found() -> ProviderError {
        ProviderError::with_code(ErrorKind::NotFound, "HTTP 404", 404)
    }

    fn texts(result: &LrclibResult) -> Vec<&str> {
        let lyrics = result.lyrics.as_ref().expect("lyrics");
        lyrics.lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn asks_get_with_track_artist_album_and_whole_seconds() {
        let (result, calls) = ask(Ok(record(json!({}))), Err(not_found()));
        let result = result.unwrap();
        let lyrics = result.lyrics.as_ref().unwrap();
        assert!(lyrics.synced);
        assert_eq!(lyrics.source, LyricsSource::Lrclib);
        assert_eq!(texts(&result), ["synced one", "synced two"]);

        assert_eq!(calls.len(), 1);
        assert!(calls[0].as_str().starts_with("https://lrclib.net/api/get?"));
        let params = params(&calls[0]);
        assert_eq!(params["track_name"], "Song 1");
        assert_eq!(params["artist_name"], "Aurora Lane");
        assert_eq!(params["album_name"], "Morning Static");
        assert_eq!(params["duration"], "181");
        assert_eq!(
            request().headers,
            [("Lrclib-Client".to_owned(), CLIENT_HEADER.to_owned())]
        );
    }

    #[test]
    fn falls_back_to_plain_lyrics() {
        let (result, _) = ask(
            Ok(record(json!({ "syncedLyrics": null }))),
            Err(not_found()),
        );
        let result = result.unwrap();
        assert!(!result.lyrics.as_ref().unwrap().synced);
        assert_eq!(texts(&result), ["plain one", "plain two"]);
    }

    #[test]
    fn searches_on_404_and_picks_a_synced_hit_within_three_seconds() {
        let hits = json!([
            record(json!({ "id": 1, "duration": 200, "syncedLyrics": "[00:01.00]too long" })),
            record(
                json!({ "id": 2, "duration": 182, "syncedLyrics": null, "plainLyrics": "plain hit" })
            ),
            record(json!({ "id": 3, "duration": 184, "syncedLyrics": "[00:01.00]synced hit" })),
            record(json!({ "id": 4, "duration": 185, "syncedLyrics": "[00:01.00]just outside" })),
        ]);
        let (result, calls) = ask(Err(not_found()), Ok(hits));
        let paths: Vec<&str> = calls.iter().map(url::Url::path).collect();
        assert_eq!(paths, ["/api/get", "/api/search"]);
        let params = params(&calls[1]);
        assert_eq!(params["track_name"], "Song 1");
        assert_eq!(params["artist_name"], "Aurora Lane");
        assert_eq!(params.len(), 2);
        assert_eq!(texts(&result.unwrap()), ["synced hit"]);
    }

    #[test]
    fn returns_nothing_when_no_hit_matches_the_duration() {
        let hits = json!([record(json!({ "duration": 300 }))]);
        let (result, _) = ask(Err(not_found()), Ok(hits));
        assert_eq!(result.unwrap(), LrclibResult::default());
    }

    #[test]
    fn respects_instrumental() {
        let answer = record(json!({
            "instrumental": true,
            "plainLyrics": null,
            "syncedLyrics": null,
        }));
        let (result, _) = ask(Ok(answer), Err(not_found()));
        let result = result.unwrap();
        assert!(result.instrumental && result.lyrics.is_none());
    }

    #[test]
    fn a_server_error_is_a_failed_lookup_without_a_search() {
        let error = ProviderError::with_code(ErrorKind::Server, "HTTP 500", 500);
        let (result, calls) = ask(Err(error.clone()), Err(not_found()));
        assert_eq!(result, Err(error));
        assert_eq!(calls.len(), 1);
    }

    #[test]
    fn a_refused_request_is_no_lyrics() {
        let error = ProviderError::with_code(ErrorKind::Server, "HTTP 400", 400);
        let (result, calls) = ask(Err(error), Err(not_found()));
        assert_eq!(result.unwrap(), LrclibResult::default());
        assert_eq!(calls.len(), 1);
    }

    #[test]
    fn a_failed_search_is_an_error() {
        let error = ProviderError::new(ErrorKind::Timeout, "timed out");
        let (result, _) = ask(Err(not_found()), Err(error.clone()));
        assert_eq!(result, Err(error));
        let (result, _) = ask(Err(not_found()), Ok(json!({ "error": "busy" })));
        assert_eq!(result.unwrap_err().kind, ErrorKind::InvalidResponse);
    }
}
