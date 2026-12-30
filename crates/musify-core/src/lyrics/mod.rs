//! Lyrics of a track, from a file next to the download, the music server or LRCLIB.

pub mod clock;
pub mod local;
pub mod lrc;
pub mod lrclib;
pub mod timing;

use std::path::Path;

use self::lrclib::{LrclibResult, fetch_lrclib};
use crate::model::{Lyrics, LyricsSource, Track};
use crate::provider::{ErrorKind, MusicProvider, ProviderError};

/// What the lookup found for one track.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// `None`: the track has no lyrics.
    pub lyrics: Option<Lyrics>,
    /// The track is known to be instrumental (nothing to find).
    pub instrumental: bool,
    /// Every source that was asked answered. When `false` the result may be kept for now, but a
    /// later lookup can find something better.
    pub complete: bool,
}

/// Whether there is any text to show (spacers alone are none).
pub fn has_lines(lyrics: &Lyrics) -> bool {
    lyrics.lines.iter().any(|line| !line.text.trim().is_empty())
}

/// The lyrics of a track (blocking). `local_path` is the downloaded audio file, if there is one;
/// `online` allows asking LRCLIB. `Ok(None)` means there are none; an error means that it could not
/// be found out, and must not be remembered as "no lyrics".
pub fn load(
    provider: &dyn MusicProvider,
    track: &Track,
    local_path: Option<&Path>,
    online: bool,
) -> Result<Option<Lyrics>, ProviderError> {
    resolve(provider, track, local_path, online).map(|found| found.lyrics)
}

/// Like `load`, and also tells whether the track is instrumental.
///
/// Order: a synced file next to the download (works offline, and the user's own files win), synced
/// lyrics from the server, synced lyrics from LRCLIB, else the best unsynced text (server, then the
/// file, then LRCLIB).
pub fn resolve(
    provider: &dyn MusicProvider,
    track: &Track,
    local_path: Option<&Path>,
    online: bool,
) -> Result<Resolved, ProviderError> {
    lookup(
        local_path.and_then(local::read_local_lyrics),
        || {
            if provider.capabilities().lyrics {
                provider.lyrics(track)
            } else {
                Ok(None)
            }
        },
        online,
        || fetch_lrclib(track),
    )
}

fn lookup(
    local: Option<Lyrics>,
    server: impl FnOnce() -> Result<Option<Lyrics>, ProviderError>,
    online: bool,
    lrclib: impl FnOnce() -> Result<LrclibResult, ProviderError>,
) -> Result<Resolved, ProviderError> {
    let from_file = |lyrics, complete| Resolved {
        lyrics: Some(lyrics),
        instrumental: false,
        complete,
    };
    let local = match local {
        Some(file) if file.synced => return Ok(from_file(file, true)),
        other => other,
    };
    match (remote(server, online, lrclib), local) {
        (Ok(found), Some(file)) => {
            let file_is_better = found
                .lyrics
                .as_ref()
                .is_none_or(|l| !l.synced && l.source == LyricsSource::Lrclib);
            Ok(if file_is_better {
                from_file(file, found.complete)
            } else {
                found
            })
        }
        (Err(_), Some(file)) => Ok(from_file(file, false)),
        (found, None) => found,
    }
}

/// Server first, then LRCLIB.
fn remote(
    server: impl FnOnce() -> Result<Option<Lyrics>, ProviderError>,
    online: bool,
    lrclib: impl FnOnce() -> Result<LrclibResult, ProviderError>,
) -> Result<Resolved, ProviderError> {
    let (server, mut failure) = match server() {
        Ok(lyrics) => (lyrics.filter(has_lines), None),
        Err(e) if matches!(e.kind, ErrorKind::NotFound | ErrorKind::Unsupported) => (None, None),
        Err(e) => {
            log::warn!("server lyrics: {e}");
            (None, Some(e))
        }
    };
    let mut other = None;
    let mut instrumental = false;
    if online && !server.as_ref().is_some_and(|l| l.synced) {
        match lrclib() {
            Ok(result) => {
                instrumental = result.instrumental;
                other = result.lyrics.filter(has_lines);
            }
            Err(e) => {
                log::warn!("LRCLIB: {e}");
                failure.get_or_insert(e);
            }
        }
    }

    let lyrics = match other {
        Some(other) if other.synced => Some(other),
        other => server.or(other),
    };
    let instrumental = lyrics.is_none() && instrumental;
    match failure {
        Some(e) if lyrics.is_none() && !instrumental => Err(e),
        failure => Ok(Resolved {
            lyrics,
            instrumental,
            complete: failure.is_none(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::lrc::parse_lrc;
    use super::*;

    fn lyrics(text: &str, source: LyricsSource) -> Lyrics {
        parse_lrc(text, source).expect("lyrics")
    }

    fn server_synced() -> Lyrics {
        lyrics("[00:01.00]server synced", LyricsSource::Server)
    }

    fn server_plain() -> Lyrics {
        lyrics("server plain", LyricsSource::Server)
    }

    fn found(text: &str) -> Result<LrclibResult, ProviderError> {
        Ok(LrclibResult {
            lyrics: Some(lyrics(text, LyricsSource::Lrclib)),
            instrumental: false,
        })
    }

    fn nothing() -> Result<LrclibResult, ProviderError> {
        Ok(LrclibResult::default())
    }

    fn down() -> ProviderError {
        ProviderError::new(ErrorKind::Network, "down")
    }

    fn first_text(found: &Resolved) -> &str {
        &found.lyrics.as_ref().expect("lyrics").lines[0].text
    }

    #[test]
    fn synced_server_lyrics_do_not_ask_lrclib() {
        let result = lookup(
            None,
            || Ok(Some(server_synced())),
            true,
            || panic!("LRCLIB was asked"),
        )
        .unwrap();
        assert_eq!(first_text(&result), "server synced");
        assert!(result.complete);
    }

    #[test]
    fn synced_lrclib_lyrics_beat_unsynced_server_lyrics() {
        let result = lookup(
            None,
            || Ok(Some(server_plain())),
            true,
            || found("[00:01.00]lrclib synced"),
        )
        .unwrap();
        assert_eq!(first_text(&result), "lrclib synced");
    }

    #[test]
    fn unsynced_server_lyrics_beat_unsynced_lrclib_text() {
        let result = lookup(
            None,
            || Ok(Some(server_plain())),
            true,
            || found("lrclib plain"),
        )
        .unwrap();
        assert_eq!(first_text(&result), "server plain");
    }

    #[test]
    fn unsynced_lrclib_text_is_used_without_server_lyrics() {
        let result = lookup(None, || Ok(None), true, || found("lrclib plain")).unwrap();
        assert_eq!(first_text(&result), "lrclib plain");
        assert!(!result.lyrics.unwrap().synced);
    }

    #[test]
    fn offline_lookups_stay_with_the_server() {
        let result = lookup(
            None,
            || Ok(Some(server_plain())),
            false,
            || panic!("LRCLIB was asked"),
        )
        .unwrap();
        assert_eq!(first_text(&result), "server plain");
    }

    #[test]
    fn a_failed_source_is_an_error_not_no_lyrics() {
        assert_eq!(lookup(None, || Err(down()), true, nothing), Err(down()));
        assert_eq!(lookup(None, || Ok(None), true, || Err(down())), Err(down()));
        assert_eq!(lookup(None, || Err(down()), false, nothing), Err(down()));
    }

    #[test]
    fn what_was_found_survives_a_failed_source_but_is_not_complete() {
        let result = lookup(None, || Err(down()), true, || found("lrclib plain")).unwrap();
        assert_eq!(first_text(&result), "lrclib plain");
        assert!(!result.complete);
        let result = lookup(None, || Ok(Some(server_plain())), true, || Err(down())).unwrap();
        assert_eq!(first_text(&result), "server plain");
        assert!(!result.complete);
    }

    #[test]
    fn a_missing_entry_on_the_server_is_no_failure() {
        let missing = ProviderError::new(ErrorKind::NotFound, "none");
        let result = lookup(None, || Err(missing), true, nothing).unwrap();
        assert_eq!((result.lyrics, result.complete), (None, true));
    }

    #[test]
    fn instrumental_tracks_are_flagged() {
        let result = lookup(
            None,
            || Ok(None),
            true,
            || {
                Ok(LrclibResult {
                    lyrics: None,
                    instrumental: true,
                })
            },
        )
        .unwrap();
        assert_eq!((result.lyrics, result.instrumental), (None, true));
    }

    #[test]
    fn a_synced_file_wins_without_asking_anyone() {
        let file = lyrics("[00:01.00]file", LyricsSource::Local);
        let result = lookup(
            Some(file),
            || panic!("the server was asked"),
            true,
            || panic!("LRCLIB was asked"),
        )
        .unwrap();
        assert_eq!(first_text(&result), "file");
    }

    #[test]
    fn an_unsynced_file_beats_lrclib_text_but_not_the_server() {
        let file = || Some(lyrics("file plain", LyricsSource::Local));
        let result = lookup(file(), || Ok(None), true, || found("lrclib plain")).unwrap();
        assert_eq!(first_text(&result), "file plain");
        let result = lookup(file(), || Ok(Some(server_plain())), true, nothing).unwrap();
        assert_eq!(first_text(&result), "server plain");
        let result = lookup(file(), || Ok(None), true, || found("[00:01.00]synced")).unwrap();
        assert_eq!(first_text(&result), "synced");
        let result = lookup(file(), || Err(down()), true, || Err(down())).unwrap();
        assert_eq!(first_text(&result), "file plain");
    }
}
