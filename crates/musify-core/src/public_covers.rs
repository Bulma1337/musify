//! A public image of an album for the status shown in Discord, from the public music searches of
//! Deezer and Apple. Only artist and album name go out: the music server's own cover address carries
//! the login and is never sent anywhere.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use regex::Regex;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::cover_match::{self, CoverCandidate, Signature, pick_closest, signature_from_bytes};
use crate::model::Track;
use crate::provider::Result;

/// Up to this many editions per source are compared with the own cover.
const MAX_CANDIDATES: usize = 4;
const SEARCH_TIMEOUT: Duration = Duration::from_millis(6_000);
const IMAGE_TIMEOUT: Duration = Duration::from_millis(8_000);

type Get = Box<dyn Fn(&str, Duration) -> Result<Vec<u8>> + Send + Sync>;

enum Slot {
    /// Somebody is looking it up right now.
    Pending,
    Done(Option<String>),
}

/// The lookups of this session, keyed by artist and album.
pub struct PublicCovers {
    get: Get,
    cache: Mutex<HashMap<String, Slot>>,
    ready: Condvar,
}

/// Ends a pending lookup, also if it panics, so that nobody waits for it forever.
struct Lookup<'a> {
    covers: &'a PublicCovers,
    key: &'a str,
    /// What to remember; `None` to ask again next time.
    keep: Option<Option<String>>,
}

impl Drop for Lookup<'_> {
    fn drop(&mut self) {
        let mut cache = self.covers.cache.lock();
        match self.keep.take() {
            Some(url) => {
                cache.insert(self.key.to_owned(), Slot::Done(url));
            }
            None => {
                cache.remove(self.key);
            }
        }
        drop(cache);
        self.covers.ready.notify_all();
    }
}

static SEPARATORS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").expect("a constant pattern"));
static ARTWORK_SIZE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/[0-9]+x[0-9]+bb\.").expect("a constant pattern"));

/// Letters and digits in lower case, so that punctuation does not matter.
fn normalize(text: &str) -> String {
    let lower = text.to_lowercase();
    let words = SEPARATORS.replace_all(&lower, " ");
    match words.trim() {
        // An album named only with symbols ("÷") must not match every other one.
        "" => lower.trim().to_owned(),
        words => words.to_owned(),
    }
}

/// Percent encoding of one query value (spaces as `%20`).
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[derive(Deserialize)]
struct DeezerAnswer {
    data: Option<Vec<DeezerAlbum>>,
    /// Deezer reports a used up quota with status 200.
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct DeezerAlbum {
    title: Option<String>,
    cover_small: Option<String>,
    cover_xl: Option<String>,
}

#[derive(Deserialize)]
struct AppleAnswer {
    results: Option<Vec<AppleAlbum>>,
}

#[derive(Deserialize)]
struct AppleAlbum {
    #[serde(rename = "collectionName")]
    collection_name: Option<String>,
    #[serde(rename = "artworkUrl100")]
    artwork_url: Option<String>,
}

trait Titled {
    fn title(&self) -> &str;
}

impl Titled for DeezerAlbum {
    fn title(&self) -> &str {
        self.title.as_deref().unwrap_or_default()
    }
}

impl Titled for AppleAlbum {
    fn title(&self) -> &str {
        self.collection_name.as_deref().unwrap_or_default()
    }
}

/// Entries whose title is the album ("The Singles 86>98" matches "The Singles 86-98"), exact first.
fn matching<T: Titled>(items: Vec<T>, album: &str) -> Vec<T> {
    let wanted = normalize(album);
    let mut exact = Vec::new();
    let mut prefixed = Vec::new();
    for item in items {
        let title = normalize(item.title());
        if title == wanted {
            exact.push(item);
        } else if title.starts_with(&wanted) {
            prefixed.push(item);
        }
    }
    exact.append(&mut prefixed);
    exact.truncate(MAX_CANDIDATES);
    exact
}

impl Default for PublicCovers {
    fn default() -> Self {
        Self::new()
    }
}

impl PublicCovers {
    pub fn new() -> Self {
        Self::with_get(cover_match::fetch)
    }

    fn with_get(get: impl Fn(&str, Duration) -> Result<Vec<u8>> + Send + Sync + 'static) -> Self {
        Self {
            get: Box::new(get),
            cache: Mutex::default(),
            ready: Condvar::new(),
        }
    }

    /// A public image address for the album of `track`, the one that looks most like the cover on
    /// the music server (blocking, for some seconds at worst). `own` is that cover's signature
    /// (`cover_match::signature_of`); it is only asked for when there is something to choose
    /// between, and it is only compared here, never sent anywhere.
    pub fn url(&self, track: &Track, own: impl FnOnce() -> Option<Signature>) -> Option<String> {
        let artist = track.artists.first().map(|a| a.name.as_str())?;
        let album = track.album.as_ref().map(|a| a.name.as_str())?;
        if artist.is_empty() || album.is_empty() {
            return None;
        }
        let key = format!("{}|{}", normalize(artist), normalize(album));
        let mut cache = self.cache.lock();
        loop {
            match cache.get(&key) {
                Some(Slot::Done(url)) => return url.clone(),
                Some(Slot::Pending) => self.ready.wait(&mut cache),
                None => break,
            }
        }
        cache.insert(key.clone(), Slot::Pending);
        drop(cache);

        let mut lookup = Lookup {
            covers: self,
            key: &key,
            keep: None,
        };
        let (url, answered) = self.search(artist, album, own);
        // Without an answer "no image" only means "not now".
        if url.is_some() || answered {
            lookup.keep = Some(url.clone());
        }
        url
    }

    /// The best image, and whether both searches answered.
    fn search(
        &self,
        artist: &str,
        album: &str,
        own: impl FnOnce() -> Option<Signature>,
    ) -> (Option<String>, bool) {
        let (deezer, apple) = std::thread::scope(|scope| {
            let apple = scope.spawn(|| self.apple(artist, album));
            let deezer = self.deezer(artist, album);
            (deezer, apple.join().unwrap_or(None))
        });
        let answered = deezer.is_some() && apple.is_some();
        // Deezer first: with nothing to compare against, its best match wins.
        let mut candidates = deezer.unwrap_or_default();
        candidates.extend(apple.unwrap_or_default());
        let own = if candidates.len() > 1 { own() } else { None };
        let best = pick_closest(own.as_deref(), &candidates, |url| {
            signature_from_bytes(&(self.get)(url, IMAGE_TIMEOUT).ok()?)
        });
        (best.map(|c| c.display_url.clone()), answered)
    }

    fn ask<T: DeserializeOwned>(&self, url: &str) -> Option<T> {
        let body = (self.get)(url, SEARCH_TIMEOUT)
            .map_err(|e| log::debug!("cover search: {e}"))
            .ok()?;
        serde_json::from_slice(&body)
            .map_err(|e| log::debug!("cover search: {e}"))
            .ok()
    }

    /// Deezer has the widest catalog (also German rap and indie releases Apple lacks). `None`: the
    /// search failed.
    fn deezer(&self, artist: &str, album: &str) -> Option<Vec<CoverCandidate>> {
        let q = encode(&format!("artist:\"{artist}\" album:\"{album}\""));
        let url = format!("https://api.deezer.com/search/album?q={q}&limit=10");
        let answer: DeezerAnswer = self.ask(&url)?;
        if answer.error.is_some() {
            return None;
        }
        let found = matching(answer.data.unwrap_or_default(), album)
            .into_iter()
            .filter_map(|a| {
                let large = a.cover_xl.filter(|u| !u.is_empty())?;
                Some(CoverCandidate {
                    compare_url: a.cover_small.unwrap_or_else(|| large.clone()),
                    display_url: large,
                })
            })
            .collect();
        Some(found)
    }

    fn apple(&self, artist: &str, album: &str) -> Option<Vec<CoverCandidate>> {
        let term = encode(&format!("{artist} {album}"));
        let url = format!(
            "https://itunes.apple.com/search?term={term}&media=music&entity=album&limit=10"
        );
        let answer: AppleAnswer = self.ask(&url)?;
        let found = matching(answer.results.unwrap_or_default(), album)
            .into_iter()
            .filter_map(|a| {
                let small = a.artwork_url.filter(|u| !u.is_empty())?;
                Some(CoverCandidate {
                    display_url: ARTWORK_SIZE.replace(&small, "/512x512bb.").into_owned(),
                    compare_url: small,
                })
            })
            .collect();
        Some(found)
    }
}

/// `PublicCovers::url` with the cache the whole program shares.
pub fn public_cover_url(track: &Track, own: impl FnOnce() -> Option<Signature>) -> Option<String> {
    static SHARED: OnceLock<PublicCovers> = OnceLock::new();
    SHARED.get_or_init(PublicCovers::new).url(track, own)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::*;
    use crate::cover_match::signature_of;
    use crate::model::{AlbumRef, ArtistRef};
    use crate::provider::{ErrorKind, ProviderError};

    fn track(artist: &str, album: &str) -> Track {
        Track {
            id: "t".into(),
            title: "Song".into(),
            artists: vec![ArtistRef {
                id: Some("a".into()),
                name: artist.into(),
            }],
            album: Some(AlbumRef {
                id: album.into(),
                name: album.into(),
            }),
            ..Default::default()
        }
    }

    fn color(rgb: [u8; 3]) -> image::DynamicImage {
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(32, 32, image::Rgb(rgb)))
    }

    fn png(rgb: [u8; 3]) -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        color(rgb)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    type Calls = Arc<Mutex<Vec<String>>>;

    /// Deezer and Apple answers by address; images are red or blue by their name.
    fn servers(deezer: Value, apple: Value) -> (PublicCovers, Calls) {
        let calls = Calls::default();
        let seen = calls.clone();
        let covers = PublicCovers::with_get(move |url: &str, _: Duration| {
            seen.lock().push(url.to_owned());
            Ok(if url.starts_with("https://api.deezer.com/") {
                deezer.to_string().into_bytes()
            } else if url.starts_with("https://itunes.apple.com/") {
                apple.to_string().into_bytes()
            } else if url.contains("red") {
                png([216, 38, 26])
            } else {
                png([26, 26, 230])
            })
        });
        (covers, calls)
    }

    fn no_own() -> Option<Signature> {
        None
    }

    #[test]
    fn takes_the_matching_album_and_asks_each_source_once() {
        let (covers, calls) = servers(
            json!({ "data": [
                { "title": "Something Else", "cover_xl": "https://deezer/other.jpg" },
                { "title": "The Singles 86-98", "cover_xl": "https://deezer/singles.jpg" },
            ] }),
            json!({ "results": [] }),
        );
        let singles = track("Depeche Mode", "The Singles 86>98");
        for _ in 0..2 {
            assert_eq!(
                covers.url(&singles, no_own).as_deref(),
                Some("https://deezer/singles.jpg")
            );
        }
        let calls = calls.lock();
        assert_eq!(calls.len(), 2);
        let deezer = calls.iter().find(|u| u.contains("deezer")).unwrap();
        assert!(
            deezer
                .starts_with("https://api.deezer.com/search/album?q=artist%3A%22Depeche%20Mode%22")
        );
    }

    #[test]
    fn falls_back_to_apple_in_a_larger_size() {
        let (covers, _) = servers(
            json!({ "data": [] }),
            json!({ "results": [{
                "collectionName": "Nafri Trap EP, Vol. 1",
                "artworkUrl100": "https://img/nafri/100x100bb.jpg",
            }] }),
        );
        let track = track("Kollegah", "Nafri Trap EP, Vol. 1");
        assert_eq!(
            covers.url(&track, no_own).as_deref(),
            Some("https://img/nafri/512x512bb.jpg")
        );
    }

    #[test]
    fn gives_up_quietly_without_a_match() {
        let (covers, calls) = servers(json!({ "data": [] }), json!({ "results": [] }));
        let track = track("Nobody", "Unknown");
        assert_eq!(covers.url(&track, no_own), None);
        assert_eq!(covers.url(&track, no_own), None);
        assert_eq!(calls.lock().len(), 2);
    }

    #[test]
    fn takes_the_edition_that_looks_most_like_the_own_cover() {
        let (covers, _) = servers(
            json!({ "data": [
                {
                    "title": "Album",
                    "cover_small": "https://deezer/blue-s.jpg",
                    "cover_xl": "https://deezer/blue.jpg",
                },
                {
                    "title": "Album (Deluxe)",
                    "cover_small": "https://deezer/red-s.jpg",
                    "cover_xl": "https://deezer/red.jpg",
                },
            ] }),
            json!({ "results": [] }),
        );
        let url = covers.url(&track("Band", "Album"), || {
            Some(signature_of(&color([230, 26, 26])))
        });
        assert_eq!(url.as_deref(), Some("https://deezer/red.jpg"));
    }

    #[test]
    fn a_failed_search_is_asked_again() {
        let calls = Calls::default();
        let seen = calls.clone();
        let covers = PublicCovers::with_get(move |url: &str, _: Duration| -> Result<Vec<u8>> {
            seen.lock().push(url.to_owned());
            Err(ProviderError::new(ErrorKind::Network, "down"))
        });
        let track = track("Band", "Album");
        assert_eq!(covers.url(&track, no_own), None);
        assert_eq!(covers.url(&track, no_own), None);
        assert_eq!(calls.lock().len(), 4);
    }

    #[test]
    fn an_album_of_symbols_does_not_match_every_title() {
        assert_eq!(normalize("The Singles 86>98"), "the singles 86 98");
        assert_eq!(normalize(" ÷ "), "÷");
        let albums = vec![DeezerAlbum {
            title: Some("Plus".into()),
            cover_small: None,
            cover_xl: None,
        }];
        assert!(matching(albums, "÷").is_empty());
    }
}
