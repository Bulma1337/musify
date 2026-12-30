//! Jellyfin's items and lyrics as the server-independent model.

use std::cmp::Reverse;
use std::sync::Arc;

use crate::model::{
    Album, AlbumDetail, AlbumRef, Artist, ArtistDetail, ArtistRef, AudioFormat, CoverRef,
    LyricLine, LyricWord, Lyrics, LyricsSource, Playlist, PlaylistDetail, ReplayGain, Track,
    Tracks,
};

use super::wire::{WireItem, WireLyricCue, WireLyricDto, WireLyricLine, WireNameId};

/// Jellyfin time unit: 1 tick = 100 ns.
const TICKS_PER_MS: f64 = 10_000.0;

/// Rounds like `Math.round`, which matters for negative lyric offsets.
pub fn ticks_to_ms(ticks: f64) -> i64 {
    (ticks / TICKS_PER_MS + 0.5).floor() as i64
}

pub fn ms_to_ticks(ms: u64) -> u64 {
    ms.saturating_mul(10_000)
}

fn duration_ms(ticks: Option<f64>) -> u64 {
    ticks_to_ms(ticks.unwrap_or(0.0)).max(0).unsigned_abs()
}

// --- Cover references ------------------------------------------------------------------------------

/// A cover ref is `<itemId>` or `<itemId>:<imageTag>`; the tag only serves HTTP cache busting.
pub fn make_cover(item_id: &str, tag: Option<&str>) -> CoverRef {
    match tag.filter(|t| !t.is_empty()) {
        Some(tag) => format!("{item_id}:{tag}"),
        None => item_id.to_owned(),
    }
}

/// The item id and image tag of a cover ref.
pub fn parse_cover(cover: &str) -> (&str, Option<&str>) {
    match cover.split_once(':') {
        Some((id, tag)) => (id, Some(tag).filter(|t| !t.is_empty())),
        None => (cover, None),
    }
}

/// A text that is there and not empty.
fn filled(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|v| !v.is_empty())
}

fn primary_tag(item: &WireItem) -> Option<&str> {
    let tag = item.image_tags.get("Primary");
    tag.map(String::as_str).filter(|t| !t.is_empty())
}

fn own_cover(item: &WireItem) -> Option<CoverRef> {
    primary_tag(item).map(|tag| make_cover(&item.id, Some(tag)))
}

/// The item's own image if it has one, else its album's.
fn track_cover(item: &WireItem) -> Option<CoverRef> {
    own_cover(item).or_else(|| {
        let album_id = filled(&item.album_id)?;
        let tag = filled(&item.album_primary_image_tag)?;
        Some(make_cover(album_id, Some(tag)))
    })
}

// --- Shared pieces ---------------------------------------------------------------------------------

/// The artists with their ids, else the bare names.
fn artist_refs(items: &[WireNameId], names: &[String]) -> Vec<ArtistRef> {
    let refs: Vec<ArtistRef> = items
        .iter()
        .filter_map(|item| {
            Some(ArtistRef {
                id: filled(&item.id).map(str::to_owned),
                name: filled(&item.name)?.to_owned(),
            })
        })
        .collect();
    if !refs.is_empty() {
        return refs;
    }
    names
        .iter()
        .filter(|name| !name.is_empty())
        .map(|name| ArtistRef {
            id: None,
            name: name.clone(),
        })
        .collect()
}

fn join_names(refs: &[ArtistRef]) -> String {
    let names: Vec<&str> = refs.iter().map(|a| a.name.as_str()).collect();
    names.join(", ")
}

const KNOWN_CONTAINERS: [&str; 12] = [
    "flac", "mp3", "m4a", "ogg", "opus", "wav", "aiff", "wma", "ape", "wv", "dsf", "mka",
];

/// Jellyfin reports ffmpeg format lists such as "mov,mp4,m4a,3gp,3g2,mj2"; pick the audio suffix.
pub fn normalize_container(container: &str) -> Option<String> {
    let lower = container.to_lowercase();
    let parts: Vec<&str> = lower
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let known = KNOWN_CONTAINERS.iter().find(|c| parts.contains(*c));
    match known {
        Some(known) if parts.len() > 1 => Some((*known).to_owned()),
        _ => parts.first().map(|p| (*p).to_owned()),
    }
}

/// A count or number; negative values are nonsense and count as unknown.
fn whole(value: Option<f64>) -> Option<u64> {
    value.filter(|v| *v >= 0.0).map(|v| v.round() as u64)
}

fn whole_u32(value: Option<f64>) -> Option<u32> {
    whole(value).and_then(|v| u32::try_from(v).ok())
}

fn map_format(item: &WireItem) -> AudioFormat {
    let source = item.media_sources.first();
    let stream = source.and_then(|s| {
        s.media_streams
            .iter()
            .find(|m| m.kind.as_deref() == Some("Audio"))
    });
    let container = source
        .and_then(|s| s.container.as_deref())
        .or(item.container.as_deref());
    let bits_per_second = stream
        .and_then(|s| s.bit_rate)
        .or_else(|| source.and_then(|s| s.bitrate));
    // Zero means "not known" for all of these.
    let known = |value: Option<f64>| whole_u32(value).filter(|v| *v > 0);
    AudioFormat {
        container: container.and_then(normalize_container),
        codec: stream.and_then(|s| filled(&s.codec)).map(str::to_lowercase),
        bit_rate: bits_per_second
            .filter(|b| *b > 0.0)
            .map(|b| (b / 1000.0).round()),
        sample_rate: known(stream.and_then(|s| s.sample_rate)),
        bit_depth: known(stream.and_then(|s| s.bit_depth)),
        channels: known(stream.and_then(|s| s.channels)),
        size_bytes: whole(source.and_then(|s| s.size)).filter(|v| *v > 0),
    }
}

fn map_replay_gain(item: &WireItem) -> Option<ReplayGain> {
    let gain = ReplayGain {
        track_gain: item.normalization_gain,
        album_gain: item.album_normalization_gain,
        track_peak: None,
        album_peak: None,
    };
    (gain.track_gain.is_some() || gain.album_gain.is_some()).then_some(gain)
}

/// `year` 0 is how some files say "no year".
fn year(item: &WireItem) -> Option<i32> {
    item.production_year.map(|y| y as i32).filter(|y| *y != 0)
}

// --- Items -----------------------------------------------------------------------------------------

pub fn map_track(server_id: &str, item: &WireItem) -> Track {
    let artists = artist_refs(&item.artist_items, &item.artists);
    let album_artists = artist_refs(&item.album_artists, item.album_artist.as_slice());
    let user_data = item.user_data.as_ref();
    let mbid = item
        .provider_ids
        .get("MusicBrainzRecording")
        .or_else(|| item.provider_ids.get("MusicBrainzTrack"));
    Track {
        id: item.id.clone(),
        server_id: server_id.to_owned(),
        title: item.name.clone().unwrap_or_default(),
        artist_line: join_names(&artists),
        artists,
        album_artists,
        album: filled(&item.album_id).map(|id| AlbumRef {
            id: id.to_owned(),
            name: item.album.clone().unwrap_or_default(),
        }),
        duration_ms: duration_ms(item.run_time_ticks),
        track_number: whole_u32(item.index_number),
        disc_number: whole_u32(item.parent_index_number),
        year: year(item),
        genres: item.genres.clone(),
        cover: track_cover(item),
        format: map_format(item),
        replay_gain: map_replay_gain(item),
        starred: user_data.and_then(|u| u.is_favorite).unwrap_or(false),
        play_count: whole(user_data.and_then(|u| u.play_count)),
        last_played_at: user_data
            .and_then(|u| filled(&u.last_played_date))
            .map(str::to_owned),
        music_brainz_id: mbid.filter(|id| !id.is_empty()).cloned(),
        playlist_entry_id: filled(&item.playlist_item_id).map(str::to_owned),
        ..Track::default()
    }
}

pub fn map_tracks(server_id: &str, items: &[WireItem]) -> Tracks {
    items
        .iter()
        .map(|item| Arc::new(map_track(server_id, item)))
        .collect()
}

pub fn map_album(server_id: &str, item: &WireItem) -> Album {
    let named = if item.album_artists.is_empty() {
        &item.artist_items
    } else {
        &item.album_artists
    };
    let artists = artist_refs(named, item.album_artist.as_slice());
    let artist_line = match filled(&item.album_artist) {
        Some(line) => line.to_owned(),
        None => join_names(&artists),
    };
    let user_data = item.user_data.as_ref();
    Album {
        id: item.id.clone(),
        server_id: server_id.to_owned(),
        name: item.name.clone().unwrap_or_default(),
        artists,
        artist_line,
        year: year(item),
        genres: item.genres.clone(),
        cover: own_cover(item),
        track_count: whole_u32(item.child_count.or(item.song_count)).unwrap_or(0),
        duration_ms: duration_ms(item.run_time_ticks),
        added_at: filled(&item.date_created).map(str::to_owned),
        starred: user_data.and_then(|u| u.is_favorite).unwrap_or(false),
        play_count: whole(user_data.and_then(|u| u.play_count)).filter(|c| *c > 0),
        last_played_at: user_data
            .and_then(|u| filled(&u.last_played_date))
            .map(str::to_owned),
        ..Album::default()
    }
}

pub fn map_albums(server_id: &str, items: &[WireItem]) -> Vec<Album> {
    items
        .iter()
        .map(|item| map_album(server_id, item))
        .collect()
}

fn total_duration(tracks: &[Arc<Track>]) -> u64 {
    tracks.iter().map(|t| t.duration_ms).sum()
}

pub fn map_album_detail(server_id: &str, item: &WireItem, tracks: &[WireItem]) -> AlbumDetail {
    let tracks = map_tracks(server_id, tracks);
    let mut album = map_album(server_id, item);
    // Albums often lack ChildCount/RunTimeTicks in listings; the tracks are authoritative here.
    if album.track_count == 0 {
        album.track_count = u32::try_from(tracks.len()).unwrap_or(u32::MAX);
    }
    if album.duration_ms == 0 {
        album.duration_ms = total_duration(&tracks);
    }
    AlbumDetail {
        album,
        tracks,
        disc_titles: Vec::new(),
    }
}

pub fn map_artist(server_id: &str, item: &WireItem) -> Artist {
    Artist {
        id: item.id.clone(),
        server_id: server_id.to_owned(),
        name: item.name.clone().unwrap_or_default(),
        cover: own_cover(item),
        album_count: whole_u32(item.album_count),
        starred: item
            .user_data
            .as_ref()
            .and_then(|u| u.is_favorite)
            .unwrap_or(false),
        starred_at: None,
    }
}

pub fn map_artists(server_id: &str, items: &[WireItem]) -> Vec<Artist> {
    items
        .iter()
        .map(|item| map_artist(server_id, item))
        .collect()
}

pub fn map_artist_detail(server_id: &str, item: &WireItem, albums: &[WireItem]) -> ArtistDetail {
    let mut albums = map_albums(server_id, albums);
    // Newest first; albums without a year go last. The sort is stable.
    albums.sort_by_key(|album| Reverse(album.year.unwrap_or(-1)));
    let mut artist = map_artist(server_id, item);
    if artist.album_count.is_none() {
        artist.album_count = u32::try_from(albums.len()).ok();
    }
    ArtistDetail { artist, albums }
}

/// What the item itself does not tell about a playlist.
#[derive(Clone, Copy, Default)]
pub struct PlaylistExtra {
    pub public: Option<bool>,
    pub read_only: Option<bool>,
    pub track_count: Option<u32>,
}

pub fn map_playlist(server_id: &str, item: &WireItem, extra: PlaylistExtra) -> Playlist {
    Playlist {
        id: item.id.clone(),
        server_id: server_id.to_owned(),
        name: item.name.clone().unwrap_or_default(),
        comment: filled(&item.overview).map(str::to_owned),
        public: extra.public.unwrap_or(false),
        track_count: extra
            .track_count
            .or_else(|| whole_u32(item.child_count))
            .unwrap_or(0),
        duration_ms: duration_ms(item.run_time_ticks),
        cover: own_cover(item),
        created_at: filled(&item.date_created).map(str::to_owned),
        read_only: extra.read_only.unwrap_or(item.can_delete == Some(false)),
        ..Playlist::default()
    }
}

pub fn map_playlist_detail(
    server_id: &str,
    item: &WireItem,
    tracks: &[WireItem],
    extra: PlaylistExtra,
) -> PlaylistDetail {
    let tracks = map_tracks(server_id, tracks);
    let extra = PlaylistExtra {
        track_count: u32::try_from(tracks.len()).ok(),
        ..extra
    };
    let mut playlist = map_playlist(server_id, item, extra);
    if playlist.duration_ms == 0 {
        playlist.duration_ms = total_duration(&tracks);
    }
    PlaylistDetail { playlist, tracks }
}

// --- Lyrics ----------------------------------------------------------------------------------------

/// Cuts the words out of the line. Jellyfin counts positions in UTF-16 units.
fn map_words(line: &WireLyricLine) -> Option<Vec<LyricWord>> {
    let units: Vec<u16> = line.text.as_deref().unwrap_or("").encode_utf16().collect();
    let cues: Vec<&WireLyricCue> = line.cues.iter().filter(|c| c.start.is_some()).collect();
    let mut words = Vec::new();
    for (index, cue) in cues.iter().enumerate() {
        let from = cue.position.unwrap_or(0.0).max(0.0);
        let next = cues.get(index + 1).and_then(|c| c.position);
        let to = cue.end_position.filter(|end| *end > from).or(next);
        let to = to.map_or(units.len(), |to| (to as usize).min(units.len()));
        let from = (from as usize).min(to);
        if from == to {
            continue;
        }
        words.push(LyricWord {
            start_ms: ticks_to_ms(cue.start.unwrap_or(0.0)),
            end_ms: cue.end.map(ticks_to_ms),
            text: String::from_utf16_lossy(&units[from..to]),
        });
    }
    (!words.is_empty()).then_some(words)
}

/// Maps `GET /Audio/{id}/Lyrics`; `None` if the track has no lyric lines.
pub fn map_lyrics(dto: &WireLyricDto) -> Option<Lyrics> {
    if dto.lyrics.is_empty() {
        return None;
    }
    let synced = dto.lyrics.iter().any(|l| l.start.is_some());
    let lines = dto
        .lyrics
        .iter()
        .map(|line| {
            let text = line.text.as_deref().unwrap_or("");
            LyricLine {
                start_ms: line.start.filter(|_| synced).map(ticks_to_ms),
                text: if text.trim().is_empty() {
                    String::new()
                } else {
                    text.to_owned()
                },
                words: if synced { map_words(line) } else { None },
            }
        })
        .collect();
    // The offset is stored in ticks like every other Jellyfin time value.
    let offset = dto.metadata.as_ref().and_then(|m| m.offset);
    Some(Lyrics {
        synced,
        lines,
        offset_ms: ticks_to_ms(offset.filter(|_| synced).unwrap_or(0.0)),
        language: None,
        source: LyricsSource::Server,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const RICH_TRACK: &str = include_str!("../../tests/fixtures/jellyfin/rich_track.json");

    fn item(value: Value) -> WireItem {
        serde_json::from_value(value).unwrap()
    }

    /// The rich fixture with some fields replaced.
    fn rich(changes: Value) -> WireItem {
        let mut value: Value = serde_json::from_str(RICH_TRACK).unwrap();
        for (key, change) in changes.as_object().unwrap() {
            value[key.as_str()] = change.clone();
        }
        item(value)
    }

    fn artist(id: Option<&str>, name: &str) -> ArtistRef {
        ArtistRef {
            id: id.map(str::to_owned),
            name: name.into(),
        }
    }

    #[test]
    fn ticks_and_milliseconds() {
        assert_eq!(ticks_to_ms(10_000.0), 1);
        assert_eq!(ticks_to_ms(2_005_000_000.0), 200_500);
        assert_eq!(ticks_to_ms(-25_000.0), -2);
        assert_eq!(duration_ms(None), 0);
        assert_eq!(ms_to_ticks(1500), 15_000_000);
    }

    #[test]
    fn maps_a_rich_audio_item() {
        let t = map_track("s", &rich(json!({})));
        assert_eq!(
            t,
            Track {
                id: "t1".into(),
                server_id: "s".into(),
                title: "Song".into(),
                artists: vec![artist(Some("ar1"), "A"), artist(Some("ar2"), "B")],
                artist_line: "A, B".into(),
                album_artists: vec![artist(Some("ar1"), "A")],
                album: Some(AlbumRef {
                    id: "al1".into(),
                    name: "Alb".into()
                }),
                duration_ms: 200_500,
                track_number: Some(3),
                disc_number: Some(2),
                year: Some(2020),
                genres: vec!["Rock".into(), "Pop".into()],
                cover: Some("t1:trktag".into()),
                format: AudioFormat {
                    container: Some("flac".into()),
                    codec: Some("flac".into()),
                    bit_rate: Some(900.0),
                    sample_rate: Some(96_000),
                    bit_depth: Some(24),
                    channels: Some(2),
                    size_bytes: Some(1234),
                },
                replay_gain: Some(ReplayGain {
                    track_gain: Some(-6.5),
                    ..ReplayGain::default()
                }),
                starred: true,
                play_count: Some(7),
                last_played_at: Some("2024-06-01T10:00:00Z".into()),
                music_brainz_id: Some("mbid-1".into()),
                ..Track::default()
            }
        );
    }

    #[test]
    fn falls_back_to_album_cover_file_bitrate_and_plain_names() {
        let t = map_track(
            "s",
            &rich(json!({
                "ImageTags": {},
                "ArtistItems": [],
                "MediaSources": [{
                    "Container": "mov,mp4,m4a,3gp,3g2,mj2",
                    "Bitrate": 256_000,
                    "MediaStreams": []
                }]
            })),
        );
        assert_eq!(t.cover.as_deref(), Some("al1:albtag"));
        assert_eq!(t.artists, vec![artist(None, "A"), artist(None, "B")]);
        assert_eq!(
            t.format,
            AudioFormat {
                container: Some("m4a".into()),
                bit_rate: Some(256.0),
                ..AudioFormat::default()
            }
        );
        let bare = rich(json!({ "ImageTags": {}, "AlbumPrimaryImageTag": null }));
        assert_eq!(map_track("s", &bare).cover, None);
    }

    #[test]
    fn copes_with_sparse_and_odd_input() {
        let t = map_track("s", &item(json!({ "Id": "x" })));
        assert_eq!(
            t,
            Track {
                id: "x".into(),
                server_id: "s".into(),
                ..Track::default()
            }
        );
        let entry = item(json!({ "Id": "x", "PlaylistItemId": "entry-1" }));
        assert_eq!(
            map_track("s", &entry).playlist_entry_id.as_deref(),
            Some("entry-1")
        );
        let silent = item(json!({ "Id": "x", "NormalizationGain": 0 }));
        assert_eq!(
            map_track("s", &silent).replay_gain.unwrap().track_gain,
            Some(0.0)
        );
        // Null lists and values of the wrong type must not lose the item.
        let odd = item(json!({
            "Id": "x",
            "Name": "Odd",
            "Genres": null,
            "MediaSources": null,
            "ImageTags": null,
            "UserData": null,
            "IndexNumber": "three",
            "ArtistItems": [null, { "Name": null }, { "Name": "Solo" }]
        }));
        let t = map_track("s", &odd);
        assert_eq!((t.title.as_str(), t.track_number), ("Odd", None));
        assert_eq!(t.artists, vec![artist(None, "Solo")]);
    }

    #[test]
    fn normalizes_ffmpeg_container_lists() {
        let normalized = normalize_container;
        assert_eq!(
            normalized("mov,mp4,m4a,3gp,3g2,mj2").as_deref(),
            Some("m4a")
        );
        assert_eq!(normalized("FLAC").as_deref(), Some("flac"));
        assert_eq!(normalized("matroska,webm").as_deref(), Some("matroska"));
        assert_eq!(normalized(""), None);
    }

    #[test]
    fn maps_albums_artists_and_playlists() {
        let album = map_album(
            "s",
            &item(json!({
                "Id": "al1",
                "Name": "Alb",
                "AlbumArtist": "A",
                "AlbumArtists": [{ "Id": "ar1", "Name": "A" }],
                "ProductionYear": 2018,
                "Genres": ["Jazz"],
                "ChildCount": 9,
                "RunTimeTicks": 1_760_000_000_u64,
                "DateCreated": "2024-01-01T00:00:00Z",
                "ImageTags": { "Primary": "tg" },
                "UserData": { "IsFavorite": true, "PlayCount": 0 }
            })),
        );
        assert_eq!(
            album,
            Album {
                id: "al1".into(),
                server_id: "s".into(),
                name: "Alb".into(),
                artists: vec![artist(Some("ar1"), "A")],
                artist_line: "A".into(),
                year: Some(2018),
                genres: vec!["Jazz".into()],
                cover: Some("al1:tg".into()),
                track_count: 9,
                duration_ms: 176_000,
                added_at: Some("2024-01-01T00:00:00Z".into()),
                starred: true,
                ..Album::default()
            }
        );
        assert_eq!(
            map_artist(
                "s",
                &item(json!({ "Id": "ar1", "Name": "A", "AlbumCount": 3 }))
            ),
            Artist {
                id: "ar1".into(),
                server_id: "s".into(),
                name: "A".into(),
                album_count: Some(3),
                ..Artist::default()
            }
        );
        let playlist = map_playlist(
            "s",
            &item(json!({ "Id": "p", "Name": "P", "ChildCount": 4, "RunTimeTicks": 10_000 })),
            PlaylistExtra::default(),
        );
        assert_eq!(
            (playlist.public, playlist.read_only, playlist.track_count),
            (false, false, 4)
        );
        assert_eq!(playlist.duration_ms, 1);
    }

    #[test]
    fn cover_refs_round_trip() {
        assert_eq!(make_cover("a", Some("t")), "a:t");
        assert_eq!(make_cover("a", Some("")), "a");
        assert_eq!(parse_cover("a:t"), ("a", Some("t")));
        assert_eq!(parse_cover("a:"), ("a", None));
        assert_eq!(parse_cover("a"), ("a", None));
    }

    #[test]
    fn cue_text_follows_the_next_cue_without_end_positions() {
        let dto: WireLyricDto = serde_json::from_value(json!({
            "Lyrics": [{
                "Text": "ab cd",
                "Start": 10_000,
                "Cues": [
                    { "Position": 0, "Start": 10_000 },
                    { "Position": 3, "Start": 20_000 }
                ]
            }]
        }))
        .unwrap();
        let words = map_lyrics(&dto).unwrap().lines.remove(0).words.unwrap();
        let words: Vec<_> = words
            .iter()
            .map(|w| (w.start_ms, w.end_ms, w.text.as_str()))
            .collect();
        assert_eq!(words, vec![(1, None, "ab "), (2, None, "cd")]);
    }

    #[test]
    fn cue_positions_count_utf16_units() {
        let dto: WireLyricDto = serde_json::from_value(json!({
            "Lyrics": [{
                "Text": "\u{1F3B5} hey",
                "Start": 0,
                "Cues": [{ "Position": 3, "EndPosition": 6, "Start": 0 }]
            }]
        }))
        .unwrap();
        let lines = map_lyrics(&dto).unwrap().lines;
        assert_eq!(lines[0].words.as_ref().unwrap()[0].text, "hey");
    }
}
