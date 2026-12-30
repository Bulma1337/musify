//! Maps Subsonic / OpenSubsonic JSON onto the server-independent model.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde_json::Value;

use super::wire::{count, filled, flag, integer, list, number, object, objects, text};
use crate::model::{
    Album, AlbumDetail, AlbumRef, Artist, ArtistDetail, ArtistRef, AudioFormat, LyricLine,
    LyricWord, Lyrics, LyricsSource, Playlist, PlaylistDetail, ReleaseType, ReplayGain, Track,
    Tracks,
};

/// A duration in seconds as milliseconds.
fn duration_ms(value: &Value) -> u64 {
    let seconds = number(value, "duration").unwrap_or(0.0);
    (seconds.max(0.0) * 1000.0).round() as u64
}

fn artist_refs(value: &Value, key: &str) -> Vec<ArtistRef> {
    objects(value, key)
        .filter_map(|a| {
            Some(ArtistRef {
                name: filled(a, "name")?,
                id: filled(a, "id"),
            })
        })
        .collect()
}

/// The OpenSubsonic artist list, or the single `artist` / `artistId` of the original protocol.
fn artists_with_fallback(value: &Value) -> Vec<ArtistRef> {
    let refs = artist_refs(value, "artists");
    if !refs.is_empty() {
        return refs;
    }
    filled(value, "artist")
        .map(|name| ArtistRef {
            id: filled(value, "artistId"),
            name,
        })
        .into_iter()
        .collect()
}

/// The server's own display text, else the names joined.
fn artist_line(value: &Value, artists: &[ArtistRef]) -> String {
    filled(value, "displayArtist")
        .or_else(|| filled(value, "artist"))
        .unwrap_or_else(|| {
            let names: Vec<&str> = artists.iter().map(|a| a.name.as_str()).collect();
            names.join(", ")
        })
}

fn genres(value: &Value) -> Vec<String> {
    let names: Vec<String> = list(value, "genres")
        .iter()
        .filter_map(|g| match g {
            Value::String(name) => Some(name.clone()),
            _ => text(g, "name"),
        })
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        filled(value, "genre").into_iter().collect()
    } else {
        names
    }
}

fn year(value: &Value) -> Option<i32> {
    integer(value, "year").and_then(|y| i32::try_from(y).ok())
}

pub(super) fn map_track(server_id: &str, c: &Value) -> Track {
    let artists = artists_with_fallback(c);
    Track {
        id: text(c, "id").unwrap_or_default(),
        server_id: server_id.to_owned(),
        title: text(c, "title").unwrap_or_default(),
        artist_line: artist_line(c, &artists),
        artists,
        album_artists: artist_refs(c, "albumArtists"),
        album: filled(c, "albumId").map(|id| AlbumRef {
            id,
            name: text(c, "album").unwrap_or_default(),
        }),
        duration_ms: duration_ms(c),
        track_number: count(c, "track"),
        disc_number: count(c, "discNumber"),
        year: year(c),
        genres: genres(c),
        cover: filled(c, "coverArt"),
        format: AudioFormat {
            container: text(c, "suffix"),
            codec: None,
            bit_rate: number(c, "bitRate"),
            sample_rate: count(c, "samplingRate"),
            bit_depth: count(c, "bitDepth"),
            channels: count(c, "channelCount"),
            size_bytes: count(c, "size"),
        },
        replay_gain: object(c, "replayGain").map(|rg| ReplayGain {
            track_gain: number(rg, "trackGain"),
            album_gain: number(rg, "albumGain"),
            track_peak: number(rg, "trackPeak"),
            album_peak: number(rg, "albumPeak"),
        }),
        explicit: match text(c, "explicitStatus").as_deref() {
            Some("explicit") => Some(true),
            Some("clean") => Some(false),
            _ => None,
        },
        starred: flag(c, "starred"),
        starred_at: filled(c, "starred"),
        play_count: count(c, "playCount"),
        last_played_at: filled(c, "played"),
        rating: number(c, "userRating")
            .filter(|r| *r > 0.0)
            .map(|r| r.round().clamp(1.0, 5.0) as u8),
        bpm: number(c, "bpm").filter(|bpm| *bpm > 0.0),
        music_brainz_id: filled(c, "musicBrainzId"),
        // Subsonic addresses playlist entries by their position.
        playlist_entry_id: None,
    }
}

/// The tracks listed under `key`.
pub(super) fn map_tracks(server_id: &str, parent: &Value, key: &str) -> Tracks {
    objects(parent, key)
        .map(|c| Arc::new(map_track(server_id, c)))
        .collect()
}

fn release_type(a: &Value) -> Option<ReleaseType> {
    if flag(a, "isCompilation") {
        return Some(ReleaseType::Compilation);
    }
    let first = list(a, "releaseTypes").first()?.as_str()?.to_lowercase();
    Some(match first.as_str() {
        "" => return None,
        "album" => ReleaseType::Album,
        "single" => ReleaseType::Single,
        "ep" => ReleaseType::Ep,
        "compilation" => ReleaseType::Compilation,
        "live" => ReleaseType::Live,
        _ => ReleaseType::Other,
    })
}

pub(super) fn map_album(server_id: &str, a: &Value) -> Album {
    let artists = artists_with_fallback(a);
    Album {
        id: text(a, "id").unwrap_or_default(),
        server_id: server_id.to_owned(),
        name: text(a, "name")
            .or_else(|| text(a, "title"))
            .unwrap_or_default(),
        artist_line: artist_line(a, &artists),
        artists,
        year: year(a),
        genres: genres(a),
        cover: filled(a, "coverArt"),
        track_count: count(a, "songCount")
            .unwrap_or_else(|| u32::try_from(objects(a, "song").count()).unwrap_or(u32::MAX)),
        duration_ms: duration_ms(a),
        added_at: filled(a, "created"),
        starred: flag(a, "starred"),
        starred_at: filled(a, "starred"),
        play_count: count(a, "playCount"),
        last_played_at: filled(a, "played"),
        release_type: release_type(a),
    }
}

pub(super) fn map_album_detail(server_id: &str, a: &Value) -> AlbumDetail {
    // Ordered by disc number; a later title for the same disc wins.
    let disc_titles: BTreeMap<u32, String> = objects(a, "discTitles")
        .filter_map(|d| {
            let title = text(d, "title").or_else(|| text(d, "name"))?;
            (!title.is_empty()).then_some((count(d, "disc")?, title))
        })
        .collect();
    AlbumDetail {
        album: map_album(server_id, a),
        tracks: map_tracks(server_id, a, "song"),
        disc_titles: disc_titles.into_iter().collect(),
    }
}

pub(super) fn map_artist(server_id: &str, a: &Value) -> Artist {
    Artist {
        id: text(a, "id").unwrap_or_default(),
        server_id: server_id.to_owned(),
        name: text(a, "name").unwrap_or_default(),
        cover: filled(a, "coverArt"),
        album_count: count(a, "albumCount"),
        starred: flag(a, "starred"),
        starred_at: filled(a, "starred"),
    }
}

pub(super) fn map_artist_detail(server_id: &str, a: &Value) -> ArtistDetail {
    let mut albums: Vec<Album> = objects(a, "album")
        .map(|x| map_album(server_id, x))
        .collect();
    // Newest first, albums without a year last; the sort is stable.
    albums.sort_by_key(|album| Reverse(album.year.unwrap_or(-1)));
    ArtistDetail {
        artist: map_artist(server_id, a),
        albums,
    }
}

/// `username` is the signed-in user; empty with an API key, where the server does not tell it.
pub(super) fn map_playlist(server_id: &str, p: &Value, username: &str) -> Playlist {
    let owner = text(p, "owner");
    let read_only = match p.get("readonly").filter(|v| !v.is_null()) {
        Some(_) => flag(p, "readonly"),
        // Without a user name there is nothing to compare with: the server rejects what is not allowed.
        None => !username.is_empty() && owner.as_deref().is_some_and(|o| o != username),
    };
    Playlist {
        id: text(p, "id").unwrap_or_default(),
        server_id: server_id.to_owned(),
        name: text(p, "name").unwrap_or_default(),
        comment: filled(p, "comment"),
        owner: owner.filter(|o| !o.is_empty()),
        public: flag(p, "public"),
        track_count: count(p, "songCount")
            .unwrap_or_else(|| u32::try_from(objects(p, "entry").count()).unwrap_or(u32::MAX)),
        duration_ms: duration_ms(p),
        cover: filled(p, "coverArt"),
        created_at: filled(p, "created"),
        changed_at: filled(p, "changed"),
        read_only,
    }
}

pub(super) fn map_playlist_detail(server_id: &str, p: &Value, username: &str) -> PlaylistDetail {
    PlaylistDetail {
        playlist: map_playlist(server_id, p, username),
        tracks: map_tracks(server_id, p, "entry"),
    }
}

// --- Lyrics --------------------------------------------------------------------------------------

/// Word timing of one line. A cue line with its own `cue` list (songLyrics version 2) stands for the
/// words in it; otherwise the entry is a word itself.
fn map_cues<'a>(cues: impl Iterator<Item = &'a Value>) -> Option<Vec<LyricWord>> {
    let mut words = Vec::new();
    for entry in cues {
        let nested = list(entry, "cue");
        let parts = if nested.is_empty() {
            std::slice::from_ref(entry)
        } else {
            nested
        };
        for cue in parts {
            words.push(LyricWord {
                // A word without a time makes the timing of the whole line useless.
                start_ms: integer(cue, "start")?,
                end_ms: integer(cue, "end"),
                text: text(cue, "value").unwrap_or_default(),
            });
        }
    }
    (!words.is_empty()).then_some(words)
}

/// The preferred entry of `getLyricsBySongId` (the first synced one, else the first); `None` without
/// lines.
pub(super) fn map_structured_lyrics(entries: &[Value]) -> Option<Lyrics> {
    let entry = entries
        .iter()
        .find(|e| flag(e, "synced"))
        .or_else(|| entries.first())?;
    let raw_lines = list(entry, "line");
    if raw_lines.is_empty() {
        return None;
    }
    let synced = flag(entry, "synced");

    let mut top_level: HashMap<usize, Vec<&Value>> = HashMap::new();
    for cue in objects(entry, "cueLine") {
        if let Some(index) = count::<usize>(cue, "index") {
            top_level.entry(index).or_default().push(cue);
        }
    }

    let lines = raw_lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let value = text(line, "value").unwrap_or_default();
            let words = if line.get("cueLine").is_some_and(|c| !c.is_null()) {
                map_cues(objects(line, "cueLine"))
            } else {
                top_level
                    .get(&index)
                    .and_then(|cues| map_cues(cues.iter().copied()))
            };
            LyricLine {
                start_ms: if synced { integer(line, "start") } else { None },
                text: if value.trim().is_empty() {
                    String::new()
                } else {
                    value
                },
                words,
            }
        })
        .collect();

    Some(Lyrics {
        synced,
        lines,
        // OpenSubsonic's positive offset means "appears earlier"; the model adds it to the line times.
        offset_ms: integer(entry, "offset").map_or(0, i64::saturating_neg),
        language: filled(entry, "lang").filter(|lang| lang != "xxx"),
        source: LyricsSource::Server,
    })
}

/// The plain text of the old `getLyrics`; `None` if blank.
pub(super) fn map_legacy_lyrics(value: Option<&str>) -> Option<Lyrics> {
    let lines: Vec<&str> = value?
        .lines()
        .map(|l| if l.trim().is_empty() { "" } else { l })
        .collect();
    let first = lines.iter().position(|l| !l.is_empty())?;
    let last = lines.iter().rposition(|l| !l.is_empty())?;
    Some(Lyrics {
        synced: false,
        lines: lines[first..=last]
            .iter()
            .map(|l| LyricLine {
                text: (*l).to_owned(),
                ..LyricLine::default()
            })
            .collect(),
        offset_ms: 0,
        language: None,
        source: LyricsSource::Server,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The basic fields of a song, with `extra` ones on top.
    fn child(extra: Value) -> Value {
        let mut child = json!({
            "id": "t1", "title": "Song", "artist": "A", "artistId": "ar1", "album": "Alb",
            "albumId": "al1", "duration": 200.5, "suffix": "flac",
        });
        if let (Some(child), Value::Object(extra)) = (child.as_object_mut(), extra) {
            child.extend(extra);
        }
        child
    }

    fn artist(id: &str, name: &str) -> ArtistRef {
        ArtistRef {
            id: Some(id.to_owned()),
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_rich_open_subsonic_child() {
        let t = map_track(
            "s",
            &child(json!({
                "artists": [{"id": "ar1", "name": "A"}, {"id": "ar2", "name": "B"}],
                "displayArtist": "A feat. B",
                "albumArtists": [{"id": "ar1", "name": "A"}],
                "track": 3, "discNumber": 2, "year": 2020,
                "genres": [{"name": "Rock"}, {"name": "Pop"}],
                "coverArt": "al-al1", "bitRate": 900, "samplingRate": 96000, "bitDepth": 24,
                "channelCount": 2, "size": 1234,
                "replayGain": {"trackGain": -6.5, "albumGain": -7, "trackPeak": 0.98, "albumPeak": 1},
                "explicitStatus": "explicit", "starred": "2024-05-01T10:00:00Z", "playCount": 7,
                "played": "2024-06-01T10:00:00Z", "userRating": 4, "bpm": 120,
                "musicBrainzId": "mbid",
            })),
        );
        assert_eq!((t.id.as_str(), t.server_id.as_str()), ("t1", "s"));
        assert_eq!(t.duration_ms, 200_500);
        assert_eq!(t.artist_line, "A feat. B");
        assert_eq!(t.artists, [artist("ar1", "A"), artist("ar2", "B")]);
        assert_eq!(t.album_artists, [artist("ar1", "A")]);
        let album = AlbumRef {
            id: "al1".to_owned(),
            name: "Alb".to_owned(),
        };
        assert_eq!(t.album, Some(album));
        assert_eq!((t.track_number, t.disc_number), (Some(3), Some(2)));
        assert_eq!(t.year, Some(2020));
        assert_eq!(t.genres, ["Rock", "Pop"]);
        assert_eq!(t.cover.as_deref(), Some("al-al1"));
        let format = AudioFormat {
            container: Some("flac".to_owned()),
            codec: None,
            bit_rate: Some(900.0),
            sample_rate: Some(96_000),
            bit_depth: Some(24),
            channels: Some(2),
            size_bytes: Some(1234),
        };
        assert_eq!(t.format, format);
        let gain = ReplayGain {
            track_gain: Some(-6.5),
            album_gain: Some(-7.0),
            track_peak: Some(0.98),
            album_peak: Some(1.0),
        };
        assert_eq!(t.replay_gain, Some(gain));
        assert_eq!(t.explicit, Some(true));
        assert!(t.starred);
        assert_eq!(t.starred_at.as_deref(), Some("2024-05-01T10:00:00Z"));
        assert_eq!(t.play_count, Some(7));
        assert_eq!(t.last_played_at.as_deref(), Some("2024-06-01T10:00:00Z"));
        assert_eq!(t.rating, Some(4));
        assert_eq!(t.bpm, Some(120.0));
        assert_eq!(t.music_brainz_id.as_deref(), Some("mbid"));
    }

    #[test]
    fn legacy_and_sparse_children() {
        let t = map_track(
            "s",
            &child(json!({"genre": "Jazz", "explicitStatus": "clean"})),
        );
        assert_eq!(t.artists, [artist("ar1", "A")]);
        assert_eq!(t.artist_line, "A");
        assert_eq!(t.genres, ["Jazz"]);
        assert_eq!(t.explicit, Some(false));
        assert!(!t.starred);
        assert_eq!(t.replay_gain, None);

        let bare = map_track("s", &json!({"id": "x"}));
        assert_eq!(bare.title, "");
        assert!(bare.artists.is_empty() && bare.artist_line.is_empty());
        assert_eq!(bare.duration_ms, 0);
        assert_eq!(bare.album, None);

        let unknown = map_track("s", &child(json!({"explicitStatus": "notSupported"})));
        assert_eq!(unknown.explicit, None);
    }

    #[test]
    fn zero_ratings_and_tempo_are_unknown() {
        let t = map_track("s", &child(json!({"userRating": 0, "bpm": 0})));
        assert_eq!((t.rating, t.bpm), (None, None));
    }

    #[test]
    fn artist_albums_are_newest_first() {
        let detail = map_artist_detail(
            "s",
            &json!({"id": "ar1", "name": "A", "album": [
                {"id": "none"}, {"id": "old", "year": 1990},
                {"id": "new", "year": 2001}, {"id": "also-new", "year": 2001},
            ]}),
        );
        let ids: Vec<&str> = detail.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["new", "also-new", "old", "none"]);
    }

    #[test]
    fn cue_lines_with_their_own_cues_give_the_words() {
        let entries = [json!({
            "synced": true,
            "line": [{"start": 0, "value": "Hello world"}, {"start": 900, "value": "x"}],
            "cueLine": [
                {"index": 0, "start": 0, "end": 800, "value": "Hello world", "cue": [
                    {"start": 0, "end": 400, "value": "Hello "},
                    {"start": 400, "end": 800, "value": "world"},
                ]},
                {"index": 1, "value": "no time"},
            ],
        })];
        let lyrics = map_structured_lyrics(&entries);
        let lines = lyrics.map(|l| l.lines).unwrap_or_default();
        let words: Vec<usize> = lines
            .iter()
            .map(|l| l.words.as_ref().map_or(0, Vec::len))
            .collect();
        assert_eq!(words, [2, 0]);
    }

    #[test]
    fn blank_legacy_lyrics_are_none() {
        assert_eq!(map_legacy_lyrics(None), None);
        assert_eq!(map_legacy_lyrics(Some("")), None);
        assert_eq!(map_legacy_lyrics(Some(" \r\n\n  ")), None);
    }
}
