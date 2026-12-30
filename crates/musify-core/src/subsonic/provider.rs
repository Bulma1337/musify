//! `MusicProvider` for Subsonic / OpenSubsonic servers (Navidrome first).

use std::sync::Arc;

use musify_audio::api::{TimeOffsetParam, TimeOffsetUnit};
use serde_json::Value;

use super::client::{Params, SubsonicClient};
use super::mappers::{
    map_album, map_album_detail, map_artist, map_artist_detail, map_legacy_lyrics, map_playlist,
    map_playlist_detail, map_structured_lyrics, map_track, map_tracks,
};
use super::wire::{count, filled, list, number, object, objects, text};
use crate::model::{
    Album, AlbumDetail, AlbumListOptions, AlbumListType, Artist, ArtistDetail, ArtistInfo,
    ArtistRef, Capabilities, CoverRef, Genre, Lyrics, PageOptions, PlaybackEvent, Playlist,
    PlaylistDetail, PlaylistReorder, RandomOptions, SavedPlayQueue, SearchLimits, SearchResult,
    ServerConfig, StarrableKind, Starred, StreamQuality, StreamSource, Track, Tracks,
};
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

/// Above this many ids an address gets risky; POST is used if the server supports `formPost`.
const POST_ID_THRESHOLD: usize = 200;

fn album_list_type(kind: AlbumListType) -> &'static str {
    match kind {
        AlbumListType::RecentlyPlayed => "recent",
        AlbumListType::RecentlyAdded => "newest",
        AlbumListType::MostPlayed => "frequent",
        AlbumListType::Random => "random",
        AlbumListType::Starred => "starred",
        AlbumListType::AlphabeticalByName => "alphabeticalByName",
        AlbumListType::AlphabeticalByArtist => "alphabeticalByArtist",
        AlbumListType::HighestRated => "highest",
        AlbumListType::ByYear => "byYear",
        AlbumListType::ByGenre => "byGenre",
    }
}

/// Whether a similar artist the server suggests has an album of their own in the library. Navidrome
/// looks the suggestions up by name among everyone credited anywhere: also guests on someone else's
/// track ("feat. …") and people credited only as composer, lyricist or producer. Their pages would
/// show no albums, and the user does not think of them as artists they have. Older servers without
/// roles: the album count decides.
fn has_own_albums(artist: &Value) -> bool {
    if number(artist, "albumCount") == Some(0.0) {
        return false;
    }
    match artist.get("roles").filter(|roles| !roles.is_null()) {
        Some(_) => list(artist, "roles")
            .iter()
            .any(|role| role.as_str() == Some("albumartist")),
        None => true,
    }
}

/// The object a response has to carry.
fn required<'a>(body: &'a Value, key: &str, endpoint: &str) -> Result<&'a Value> {
    object(body, key).ok_or_else(|| {
        let message = format!("{endpoint} returned no {key}");
        ProviderError::new(ErrorKind::InvalidResponse, message)
    })
}

pub(super) struct SubsonicProvider {
    client: SubsonicClient,
    capabilities: Capabilities,
    /// The `formPost` extension: long id lists may be sent as a form.
    form_post: bool,
}

impl SubsonicProvider {
    pub fn new(client: SubsonicClient, capabilities: Capabilities, form_post: bool) -> Self {
        Self {
            client,
            capabilities,
            form_post,
        }
    }

    fn sid(&self) -> &str {
        &self.client.server().id
    }

    fn call(&self, endpoint: &str, params: Params) -> Result<Value> {
        self.client.call(endpoint, params)
    }

    /// A call carrying `ids` ids.
    fn call_with_ids(&self, endpoint: &str, params: Params, ids: usize) -> Result<Value> {
        let post = self.form_post && ids > POST_ID_THRESHOLD;
        self.client.request(endpoint, params, post)
    }

    fn albums_in(&self, parent: &Value) -> Vec<Album> {
        objects(parent, "album")
            .map(|a| map_album(self.sid(), a))
            .collect()
    }

    fn artists_in(&self, parent: &Value) -> Vec<Artist> {
        objects(parent, "artist")
            .map(|a| map_artist(self.sid(), a))
            .collect()
    }

    fn media_source(&self, endpoint: &str, track: &Track, quality: StreamQuality) -> StreamSource {
        let transcode = quality
            .max_bit_rate_kbps
            .filter(|kbps| *kbps > 0)
            .map(|kbps| (kbps, quality.format.unwrap_or("mp3")));
        let params = Params::new().set("id", &track.id);
        let params = match transcode {
            Some((kbps, format)) => params
                .set("format", format)
                .set("maxBitRate", kbps)
                .set("estimateContentLength", true),
            None => params.opt("format", (endpoint == "stream").then_some("raw")),
        };
        let (kbps, format) = transcode.unwrap_or((0, "raw"));
        StreamSource {
            url: self.client.media_url(endpoint, params),
            headers: Vec::new(),
            cache_key: format!("{}:{}:{format}:{kbps}", self.sid(), track.id),
            transcoded: transcode.is_some(),
            container: match transcode {
                Some((_, format)) => Some(format.to_owned()),
                None => track.format.container.clone(),
            },
            time_offset: (transcode.is_some() && self.capabilities.transcode_offset).then(|| {
                TimeOffsetParam {
                    param: "timeOffset".to_owned(),
                    unit: TimeOffsetUnit::Seconds,
                }
            }),
        }
    }
}

impl MusicProvider for SubsonicProvider {
    fn server(&self) -> &ServerConfig {
        self.client.server()
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn ping(&self) -> Result<()> {
        self.call("ping", Params::new())?;
        Ok(())
    }

    // --- Browsing --------------------------------------------------------------------------------

    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>> {
        let by_year = kind == AlbumListType::ByYear;
        let genre = options
            .genre
            .as_ref()
            .filter(|_| kind == AlbumListType::ByGenre);
        let params = Params::new()
            .set("type", album_list_type(kind))
            .set("size", options.size.unwrap_or(50).clamp(1, 500))
            .opt("offset", options.offset)
            .opt("genre", genre)
            .opt("fromYear", by_year.then(|| options.from_year.unwrap_or(0)))
            .opt("toYear", by_year.then(|| options.to_year.unwrap_or(9999)));
        let body = self.call("getAlbumList2", params)?;
        Ok(self.albums_in(&body["albumList2"]))
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        let body = self.call("getAlbum", Params::new().set("id", id))?;
        let album = required(&body, "album", "getAlbum")?;
        Ok(map_album_detail(self.sid(), album))
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        let body = self.call("getArtists", Params::new())?;
        Ok(objects(&body["artists"], "index")
            .flat_map(|index| self.artists_in(index))
            .collect())
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let body = self.call("getArtist", Params::new().set("id", id))?;
        let artist = required(&body, "artist", "getArtist")?;
        Ok(map_artist_detail(self.sid(), artist))
    }

    fn artist_info(&self, id: &str) -> Result<Option<ArtistInfo>> {
        let body = self.call("getArtistInfo2", Params::new().set("id", id))?;
        let Some(info) = object(&body, "artistInfo2") else {
            return Ok(None);
        };
        let result = ArtistInfo {
            biography: text(info, "biography").filter(|b| !b.trim().is_empty()),
            image_url: filled(info, "largeImageUrl"),
            similar_artists: objects(info, "similarArtist")
                .filter(|a| has_own_albums(a))
                .map(|a| map_artist(self.sid(), a))
                .collect(),
            external_url: filled(info, "lastFmUrl"),
        };
        Ok((result != ArtistInfo::default()).then_some(result))
    }

    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks> {
        // The endpoint looks the artist up by name, not by id.
        let params = Params::new()
            .set("artist", &artist.name)
            .set("count", count);
        let body = self.call("getTopSongs", params)?;
        Ok(map_tracks(self.sid(), &body["topSongs"], "song"))
    }

    fn similar_tracks(&self, track_id: &str, count: u32) -> Result<Tracks> {
        let params = Params::new().set("id", track_id).set("count", count);
        let body = self.call("getSimilarSongs2", params)?;
        Ok(map_tracks(self.sid(), &body["similarSongs2"], "song"))
    }

    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks> {
        let params = Params::new()
            .set("size", options.size.unwrap_or(20))
            .opt("genre", options.genre.as_ref())
            .opt("fromYear", options.from_year)
            .opt("toYear", options.to_year);
        let body = self.call("getRandomSongs", params)?;
        Ok(map_tracks(self.sid(), &body["randomSongs"], "song"))
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        let body = self.call("getSong", Params::new().set("id", id))?;
        let song = required(&body, "song", "getSong")?;
        Ok(Arc::new(map_track(self.sid(), song)))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        let body = self.call("getGenres", Params::new())?;
        Ok(objects(&body["genres"], "genre")
            .filter_map(|g| {
                Some(Genre {
                    name: text(g, "value")?,
                    track_count: count(g, "songCount"),
                    album_count: count(g, "albumCount"),
                })
            })
            .collect())
    }

    fn tracks_by_genre(&self, genre: &str, page: PageOptions) -> Result<Tracks> {
        let params = Params::new()
            .set("genre", genre)
            .set("count", page.size.unwrap_or(50))
            .opt("offset", page.offset);
        let body = self.call("getSongsByGenre", params)?;
        Ok(map_tracks(self.sid(), &body["songsByGenre"], "song"))
    }

    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult> {
        let offset = limits.offset.unwrap_or(0);
        let params = Params::new()
            .set("query", query)
            .set("artistCount", limits.artists.unwrap_or(20))
            .set("albumCount", limits.albums.unwrap_or(20))
            .set("songCount", limits.tracks.unwrap_or(20))
            .set("artistOffset", offset)
            .set("albumOffset", offset)
            .set("songOffset", offset);
        let body = self.call("search3", params)?;
        let found = &body["searchResult3"];
        Ok(SearchResult {
            artists: self.artists_in(found),
            albums: self.albums_in(found),
            tracks: map_tracks(self.sid(), found, "song"),
        })
    }

    // --- Favorites -------------------------------------------------------------------------------

    fn starred(&self) -> Result<Starred> {
        let body = self.call("getStarred2", Params::new())?;
        let starred = &body["starred2"];
        Ok(Starred {
            tracks: map_tracks(self.sid(), starred, "song"),
            albums: self.albums_in(starred),
            artists: self.artists_in(starred),
        })
    }

    fn set_starred(&self, kind: StarrableKind, id: &str, starred: bool) -> Result<()> {
        let key = match kind {
            StarrableKind::Track => "id",
            StarrableKind::Album => "albumId",
            StarrableKind::Artist => "artistId",
        };
        let endpoint = if starred { "star" } else { "unstar" };
        self.call(endpoint, Params::new().set(key, id))?;
        Ok(())
    }

    fn set_rating(&self, track_id: &str, rating: Option<u8>) -> Result<()> {
        // 0 removes the rating.
        let params = Params::new()
            .set("id", track_id)
            .set("rating", rating.map_or(0, |r| r.min(5)));
        self.call("setRating", params)?;
        Ok(())
    }

    // --- Playlists -------------------------------------------------------------------------------

    fn playlists(&self) -> Result<Vec<Playlist>> {
        let body = self.call("getPlaylists", Params::new())?;
        let username = &self.client.server().username;
        Ok(objects(&body["playlists"], "playlist")
            .map(|p| map_playlist(self.sid(), p, username))
            .collect())
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let body = self.call("getPlaylist", Params::new().set("id", id))?;
        let playlist = required(&body, "playlist", "getPlaylist")?;
        let username = &self.client.server().username;
        Ok(map_playlist_detail(self.sid(), playlist, username))
    }

    fn create_playlist(&self, name: &str, track_ids: &[String]) -> Result<Playlist> {
        let params = Params::new().set("name", name).each("songId", track_ids);
        let body = self.call_with_ids("createPlaylist", params, track_ids.len())?;
        let playlist = required(&body, "playlist", "createPlaylist")?;
        let username = &self.client.server().username;
        Ok(map_playlist(self.sid(), playlist, username))
    }

    fn update_playlist(&self, id: &str, changes: &PlaylistChanges) -> Result<()> {
        let params = Params::new()
            .set("playlistId", id)
            .opt("name", changes.name.as_ref())
            .opt("comment", changes.comment.as_ref())
            .opt("public", changes.public);
        self.call("updatePlaylist", params)?;
        Ok(())
    }

    fn add_to_playlist(&self, id: &str, track_ids: &[String]) -> Result<()> {
        if track_ids.is_empty() {
            return Ok(());
        }
        let params = Params::new()
            .set("playlistId", id)
            .each("songIdToAdd", track_ids);
        self.call_with_ids("updatePlaylist", params, track_ids.len())?;
        Ok(())
    }

    fn remove_from_playlist(&self, id: &str, indices: &[usize]) -> Result<()> {
        if indices.is_empty() {
            return Ok(());
        }
        let params = Params::new()
            .set("playlistId", id)
            .each("songIndexToRemove", indices);
        self.call_with_ids("updatePlaylist", params, indices.len())?;
        Ok(())
    }

    fn reorder_playlist(&self, id: &str, tracks: &[Arc<Track>]) -> Result<()> {
        let ids = tracks.iter().map(|t| &t.id);
        let params = Params::new().set("playlistId", id);
        if self.capabilities.playlist_reorder == PlaylistReorder::Replace {
            // Navidrome replaces all tracks of an existing playlist in one transaction.
            let params = params.each("songId", ids);
            self.call_with_ids("createPlaylist", params, tracks.len())?;
        } else {
            let params = params
                .each("songIndexToRemove", 0..tracks.len())
                .each("songIdToAdd", ids);
            self.call_with_ids("updatePlaylist", params, tracks.len())?;
        }
        Ok(())
    }

    fn delete_playlist(&self, id: &str) -> Result<()> {
        self.call("deletePlaylist", Params::new().set("id", id))?;
        Ok(())
    }

    // --- Lyrics ----------------------------------------------------------------------------------

    fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>> {
        if self.capabilities.synced_lyrics {
            let enhanced = self.capabilities.word_synced_lyrics.then_some(true);
            let params = Params::new().set("id", &track.id).opt("enhanced", enhanced);
            return match self.call("getLyricsBySongId", params) {
                Ok(body) => Ok(map_structured_lyrics(list(
                    &body["lyricsList"],
                    "structuredLyrics",
                ))),
                Err(error) if error.kind == ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            };
        }
        let artist = track
            .artists
            .first()
            .map_or(&track.artist_line, |a| &a.name);
        let params = Params::new()
            .set("artist", artist)
            .set("title", &track.title);
        let body = self.call("getLyrics", params)?;
        Ok(map_legacy_lyrics(body["lyrics"]["value"].as_str()))
    }

    // --- Media -----------------------------------------------------------------------------------

    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        Ok(self.media_source("stream", track, quality))
    }

    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        let transcode = quality.max_bit_rate_kbps.is_some_and(|kbps| kbps > 0);
        let endpoint = if transcode { "stream" } else { "download" };
        Ok(self.media_source(endpoint, track, quality))
    }

    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        let params = Params::new().set("id", cover).opt("size", size);
        self.client.media_url("getCoverArt", params)
    }

    // --- Reporting -------------------------------------------------------------------------------

    fn report_playback(&self, event: &PlaybackEvent) -> Result<()> {
        let params = match event {
            PlaybackEvent::Start { track_id, .. } => {
                Params::new().set("id", track_id).set("submission", false)
            }
            PlaybackEvent::Scrobble {
                track_id,
                played_at,
            } => Params::new()
                .set("id", track_id)
                .set("time", played_at)
                .set("submission", true),
            // The protocol has no notion of these.
            PlaybackEvent::Progress { .. } | PlaybackEvent::Stop { .. } => return Ok(()),
        };
        self.call("scrobble", params)?;
        Ok(())
    }

    // --- Play queue ------------------------------------------------------------------------------

    fn save_play_queue(&self, queue: &SavedPlayQueue) -> Result<()> {
        let params = Params::new()
            .each("id", &queue.track_ids)
            .opt("current", queue.current_id.as_ref())
            .set("position", queue.position_ms);
        self.call_with_ids("savePlayQueue", params, queue.track_ids.len())?;
        Ok(())
    }

    fn play_queue(&self) -> Result<Option<SavedPlayQueue>> {
        let body = self.call("getPlayQueue", Params::new())?;
        let queue = &body["playQueue"];
        let tracks = map_tracks(self.sid(), queue, "entry");
        if tracks.is_empty() {
            return Ok(None);
        }
        Ok(Some(SavedPlayQueue {
            track_ids: tracks.iter().map(|t| t.id.clone()).collect(),
            tracks,
            current_id: filled(queue, "current"),
            position_ms: count(queue, "position").unwrap_or(0),
            changed_at: filled(queue, "changed"),
            changed_by: filled(queue, "changedBy"),
        }))
    }
}
