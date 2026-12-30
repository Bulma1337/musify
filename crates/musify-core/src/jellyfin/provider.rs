//! `MusicProvider` for a signed-in Jellyfin server.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread::{self, ScopedJoinHandle};

use serde_json::{Map, Value, json};

use crate::http::Method;
use crate::model::*;
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

use super::client::{Client, Params, item_path};
use super::mappers::{
    PlaylistExtra, map_album_detail, map_albums, map_artist_detail, map_artists, map_lyrics,
    map_playlist, map_playlist_detail, map_track, map_tracks, ms_to_ticks, parse_cover,
};
use super::media::media_source;
use super::moves::plan_playlist_moves;
use super::wire::{WireCreated, WireItem, WireLyricDto, WirePlaylistDto, WireQueryResult};

/// `fields` requested for tracks: what the track model needs that is not in the default answer.
const TRACK_FIELDS: [&str; 5] = [
    "Genres",
    "DateCreated",
    "MediaSources",
    "ParentId",
    "ProviderIds",
];
const ALBUM_FIELDS: [&str; 4] = ["Genres", "DateCreated", "ChildCount", "ProviderIds"];

/// Ids per request for list parameters (keeps addresses short: a Jellyfin id is 32 characters).
const ID_CHUNK: usize = 100;
/// Played tracks examined to derive "recently/most played" albums (Jellyfin keeps no album-level
/// counts).
const PLAYED_SCAN_LIMIT: u32 = 500;
const MAX_PAGE: u32 = 500;
const ARTIST_PAGE: usize = 1000;

fn sorted(params: Params, by: &[&str], order: &str) -> Params {
    params.list("sortBy", by).set("sortOrder", order)
}

/// Years covered by an inclusive range (`years` is a list parameter). Spans at most 200 years.
fn year_list(from: Option<i32>, to: Option<i32>) -> Vec<i32> {
    let (Some(a), Some(b)) = (from.or(to), to.or(from)) else {
        return Vec::new();
    };
    let low = a.min(b);
    let high = a.max(b).min(low.saturating_add(200));
    (low..=high).collect()
}

fn join<T>(handle: ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

/// Runs two requests side by side; some pages need several and should not wait for each in turn.
fn both<A: Send, B>(a: impl FnOnce() -> A + Send, b: impl FnOnce() -> B) -> (A, B) {
    thread::scope(|scope| {
        let a = scope.spawn(a);
        let b = b();
        (join(a), b)
    })
}

pub struct JellyfinProvider {
    client: Client,
    capabilities: Capabilities,
}

impl JellyfinProvider {
    pub fn new(client: Client, capabilities: Capabilities) -> Self {
        Self {
            client,
            capabilities,
        }
    }

    fn sid(&self) -> &str {
        &self.client.server.id
    }

    /// Parameters that start with the current user.
    fn for_user(&self) -> Result<Params> {
        Ok(Params::new().set("userId", self.client.user_id()?))
    }

    /// `GET /Items` with the common query defaults (current user, recursive, no total count).
    fn items(&self, params: Params) -> Result<Vec<WireItem>> {
        let query = self
            .for_user()?
            .set("recursive", true)
            .set("enableTotalRecordCount", false)
            .and(params);
        let result: WireQueryResult = self.client.get_json("/Items", &query)?;
        Ok(result.items)
    }

    fn track_items(&self, params: Params) -> Result<Vec<WireItem>> {
        let query = Params::new()
            .set("includeItemTypes", "Audio")
            .list("fields", &TRACK_FIELDS)
            .and(params);
        self.items(query)
    }

    fn tracks_query(&self, params: Params) -> Result<Tracks> {
        Ok(map_tracks(self.sid(), &self.track_items(params)?))
    }

    fn album_items(&self, params: Params) -> Result<Vec<WireItem>> {
        let query = Params::new()
            .set("includeItemTypes", "MusicAlbum")
            .list("fields", &ALBUM_FIELDS)
            .and(params);
        self.items(query)
    }

    fn get_item(&self, id: &str) -> Result<WireItem> {
        let path = item_path("/Items", id, "");
        self.client.get_json(&path, &self.for_user()?)
    }

    fn query(&self, path: &str, params: Params) -> Result<Vec<WireItem>> {
        let result: WireQueryResult = self.client.get_json(path, &self.for_user()?.and(params))?;
        Ok(result.items)
    }

    /// Jellyfin stores play data per track only (album items always report 0 plays), so these lists
    /// are derived from the played tracks: grouped by album, ordered by last play or by summed play
    /// count.
    fn albums_from_plays(&self, most: bool, limit: u32, offset: u32) -> Result<Vec<Album>> {
        let sort_by = if most { "PlayCount" } else { "DatePlayed" };
        let tracks = self.items(
            Params::new()
                .set("includeItemTypes", "Audio")
                .set("filters", "IsPlayed")
                .set("sortBy", sort_by)
                .set("sortOrder", "Descending")
                .set("limit", PLAYED_SCAN_LIMIT),
        )?;
        // In the order of each album's first (most recent) play.
        let mut scores: Vec<(&str, f64)> = Vec::new();
        let mut places: HashMap<&str, usize> = HashMap::new();
        for track in &tracks {
            let Some(album) = track.album_id.as_deref().filter(|id| !id.is_empty()) else {
                continue;
            };
            let plays = track.user_data.as_ref().and_then(|u| u.play_count);
            let place = *places.entry(album).or_insert_with(|| {
                scores.push((album, 0.0));
                scores.len() - 1
            });
            scores[place].1 += plays.unwrap_or(1.0);
        }
        if most {
            scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        let ids: Vec<&str> = scores
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .map(|(id, _)| *id)
            .collect();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut albums = self.album_items(Params::new().list("ids", &ids))?;
        // The server answers in its own order.
        albums.sort_by_key(|a| ids.iter().position(|id| *id == a.id).unwrap_or(0));
        Ok(map_albums(self.sid(), &albums))
    }

    fn resolve_artist_id(&self, artist: &ArtistRef) -> Result<Option<String>> {
        if let Some(id) = artist.id.as_ref().filter(|id| !id.is_empty()) {
            return Ok(Some(id.clone()));
        }
        let found = self.query(
            "/Artists",
            Params::new()
                .set("searchTerm", &artist.name)
                .set("limit", 10)
                .set("enableTotalRecordCount", false),
        )?;
        let wanted = artist.name.to_lowercase();
        Ok(found
            .into_iter()
            .find(|a| a.name.as_ref().is_some_and(|n| n.to_lowercase() == wanted))
            .map(|a| a.id)
            .filter(|id| !id.is_empty()))
    }

    /// Entry ids of a playlist in their current order.
    fn playlist_entries(&self, id: &str) -> Result<Vec<String>> {
        let items = self.query(
            &item_path("/Playlists", id, "/Items"),
            Params::new()
                .set("enableImages", false)
                .set("enableUserData", false),
        )?;
        Ok(items
            .into_iter()
            .map(|item| {
                item.playlist_item_id
                    .filter(|entry| !entry.is_empty())
                    .unwrap_or(item.id)
            })
            .collect())
    }

    /// A JSON call whose answer is not read.
    fn post(&self, path: &str, body: Value) -> Result<()> {
        self.client
            .send(Method::Post, path, &Params::new(), Some(body))
    }
}

impl MusicProvider for JellyfinProvider {
    fn server(&self) -> &ServerConfig {
        &self.client.server
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn ping(&self) -> Result<()> {
        self.client
            .send(Method::Get, "/Users/Me", &Params::new(), None)
    }

    // --- Browsing --------------------------------------------------------------------------------

    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>> {
        let limit = options.size.unwrap_or(50).clamp(1, MAX_PAGE);
        let offset = options.offset.unwrap_or(0);
        let page = Params::new().set("limit", limit).set("startIndex", offset);
        let params = match kind {
            AlbumListType::RecentlyPlayed => return self.albums_from_plays(false, limit, offset),
            AlbumListType::MostPlayed => return self.albums_from_plays(true, limit, offset),
            AlbumListType::RecentlyAdded => {
                sorted(page, &["DateCreated", "SortName"], "Descending")
            }
            AlbumListType::Random => sorted(page, &["Random"], "Ascending"),
            AlbumListType::AlphabeticalByName => sorted(page, &["SortName"], "Ascending"),
            AlbumListType::AlphabeticalByArtist => {
                sorted(page, &["AlbumArtist", "SortName"], "Ascending")
            }
            AlbumListType::HighestRated => {
                sorted(page, &["CommunityRating", "SortName"], "Descending")
            }
            AlbumListType::Starred => {
                sorted(page.set("isFavorite", true), &["SortName"], "Ascending")
            }
            AlbumListType::ByGenre => {
                let page = page.maybe("genres", options.genre.as_deref());
                sorted(page, &["SortName"], "Ascending")
            }
            AlbumListType::ByYear => {
                let years = year_list(options.from_year, options.to_year);
                let descending =
                    options.from_year.unwrap_or(0) > options.to_year.unwrap_or(i32::MAX);
                let order = if descending {
                    "Descending"
                } else {
                    "Ascending"
                };
                sorted(
                    page.list("years", &years),
                    &["ProductionYear", "SortName"],
                    order,
                )
            }
        };
        Ok(map_albums(self.sid(), &self.album_items(params)?))
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        let (item, tracks) = both(
            || self.get_item(id),
            || {
                let by = ["ParentIndexNumber", "IndexNumber", "SortName"];
                let params = Params::new().set("parentId", id);
                self.track_items(sorted(params, &by, "Ascending"))
            },
        );
        Ok(map_album_detail(self.sid(), &item?, &tracks?))
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        let mut artists = Vec::new();
        let mut start = 0_usize;
        loop {
            let params = self.for_user()?.set("fields", "ItemCounts");
            let params = sorted(params, &["SortName"], "Ascending")
                .set("startIndex", start)
                .set("limit", ARTIST_PAGE);
            let result: WireQueryResult = self.client.get_json("/Artists/AlbumArtists", &params)?;
            let count = result.items.len();
            artists.extend(map_artists(self.sid(), &result.items));
            let total = result.total_record_count.unwrap_or(0.0);
            if count < ARTIST_PAGE || (start + count) as f64 >= total {
                return Ok(artists);
            }
            start += ARTIST_PAGE;
        }
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let (item, albums) = both(
            || self.get_item(id),
            || self.album_items(Params::new().set("albumArtistIds", id)),
        );
        Ok(map_artist_detail(self.sid(), &item?, &albums?))
    }

    fn artist_info(&self, id: &str) -> Result<Option<ArtistInfo>> {
        let (item, similar) = both(
            || self.get_item(id),
            || {
                let path = item_path("/Artists", id, "/Similar");
                match self.query(&path, Params::new().set("limit", 20)) {
                    Err(e) if e.kind == ErrorKind::NotFound => Ok(Vec::new()),
                    other => other,
                }
            },
        );
        let (item, similar) = (item?, similar?);
        let image_url = item
            .image_tags
            .get("Primary")
            .filter(|tag| !tag.is_empty())
            .map(|tag| {
                let params = Params::new()
                    .set("maxWidth", 1200)
                    .set("quality", 90)
                    .set("tag", tag);
                let path = item_path("/Items", &item.id, "/Images/Primary");
                self.client.url(&path, &params)
            });
        let info = ArtistInfo {
            biography: item.overview.clone().filter(|o| !o.trim().is_empty()),
            image_url,
            similar_artists: map_artists(self.sid(), &similar),
            external_url: item
                .external_urls
                .iter()
                .filter_map(|u| u.url.clone())
                .find(|u| !u.is_empty()),
        };
        Ok((info != ArtistInfo::default()).then_some(info))
    }

    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks> {
        let Some(artist_id) = self.resolve_artist_id(artist)? else {
            return Ok(Vec::new());
        };
        let params = Params::new().set("artistIds", artist_id);
        let params = sorted(params, &["PlayCount", "SortName"], "Descending");
        self.tracks_query(params.set("limit", count))
    }

    fn similar_tracks(&self, track_id: &str, count: u32) -> Result<Tracks> {
        // One more than asked for, because the mix starts with the track itself.
        let items = self.query(
            &item_path("/Items", track_id, "/InstantMix"),
            Params::new()
                .set("limit", count.saturating_add(1))
                .list("fields", &TRACK_FIELDS),
        )?;
        Ok(items
            .iter()
            .filter(|item| item.id != track_id)
            .take(count as usize)
            .map(|item| Arc::new(map_track(self.sid(), item)))
            .collect())
    }

    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks> {
        let years = year_list(options.from_year, options.to_year);
        self.tracks_query(
            Params::new()
                .set("sortBy", "Random")
                .set("limit", options.size.unwrap_or(20))
                .maybe("genres", options.genre.as_deref())
                .list("years", &years),
        )
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        Ok(Arc::new(map_track(self.sid(), &self.get_item(id)?)))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        let params = Params::new().set("fields", "ItemCounts");
        let params = sorted(params, &["SortName"], "Ascending").set("enableImages", false);
        let items = self.query("/MusicGenres", params)?;
        let count = |value: Option<f64>| value.map(|v| v.max(0.0) as u32);
        Ok(items
            .into_iter()
            .filter_map(|item| {
                Some(Genre {
                    name: item.name.filter(|n| !n.is_empty())?,
                    track_count: count(item.song_count),
                    album_count: count(item.album_count),
                })
            })
            .collect())
    }

    fn tracks_by_genre(&self, genre: &str, page: PageOptions) -> Result<Tracks> {
        let params = Params::new().set("genres", genre);
        let params = sorted(params, &["SortName"], "Ascending")
            .set("limit", page.size.unwrap_or(50))
            .maybe("startIndex", page.offset);
        self.tracks_query(params)
    }

    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult> {
        let start = limits.offset.unwrap_or(0);
        let artist_limit = limits.artists.unwrap_or(20);
        let album_limit = limits.albums.unwrap_or(20);
        let track_limit = limits.tracks.unwrap_or(20);
        let common = || {
            Params::new()
                .set("searchTerm", query)
                .set("startIndex", start)
        };
        // A limit of 0 skips that kind.
        let (artists, (albums, tracks)) = both(
            || {
                if artist_limit == 0 {
                    return Ok(Vec::new());
                }
                let params = Params::new()
                    .set("enableTotalRecordCount", false)
                    .and(common())
                    .set("limit", artist_limit);
                self.query("/Artists", params)
            },
            || {
                both(
                    || {
                        if album_limit == 0 {
                            return Ok(Vec::new());
                        }
                        self.album_items(common().set("limit", album_limit))
                    },
                    || {
                        if track_limit == 0 {
                            return Ok(Vec::new());
                        }
                        self.tracks_query(common().set("limit", track_limit))
                    },
                )
            },
        );
        Ok(SearchResult {
            artists: map_artists(self.sid(), &artists?),
            albums: map_albums(self.sid(), &albums?),
            tracks: tracks?,
        })
    }

    // --- Favorites -------------------------------------------------------------------------------

    fn starred(&self) -> Result<Starred> {
        let favorites = || {
            let params = Params::new().set("isFavorite", true);
            sorted(params, &["SortName"], "Ascending")
        };
        let (tracks, (albums, artists)) = both(
            || self.tracks_query(favorites()),
            || {
                both(
                    || self.album_items(favorites()),
                    || {
                        let params = favorites().set("enableTotalRecordCount", false);
                        self.query("/Artists", params)
                    },
                )
            },
        );
        Ok(Starred {
            tracks: tracks?,
            albums: map_albums(self.sid(), &albums?),
            artists: map_artists(self.sid(), &artists?),
        })
    }

    fn set_starred(&self, _kind: StarrableKind, id: &str, starred: bool) -> Result<()> {
        let method = if starred {
            Method::Post
        } else {
            Method::Delete
        };
        let path = item_path("/UserFavoriteItems", id, "");
        self.client.send(method, &path, &self.for_user()?, None)
    }

    // --- Playlists -------------------------------------------------------------------------------

    fn playlists(&self) -> Result<Vec<Playlist>> {
        // The list carries neither the public flag nor sharing info; `playlist` has both.
        let params = Params::new()
            .set("includeItemTypes", "Playlist")
            .list("fields", &["DateCreated", "ChildCount", "Overview"]);
        let items = self.items(sorted(params, &["SortName"], "Ascending"))?;
        Ok(items
            .iter()
            .map(|item| map_playlist(self.sid(), item, PlaylistExtra::default()))
            .collect())
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let user_id = self.client.user_id()?;
        let (item, (entries, sharing)) = both(
            || self.get_item(id),
            || {
                both(
                    || {
                        let path = item_path("/Playlists", id, "/Items");
                        self.query(&path, Params::new().list("fields", &TRACK_FIELDS))
                    },
                    || {
                        let path = item_path("/Playlists", id, "");
                        let sharing: Result<WirePlaylistDto> =
                            self.client.get_json(&path, &Params::new());
                        match sharing {
                            // Not allowed to see the sharing info = not the owner.
                            Err(e) if e.kind == ErrorKind::Auth => Ok(None),
                            other => other.map(Some),
                        }
                    },
                )
            },
        );
        let (item, entries, sharing) = (item?, entries?, sharing?);
        let read_only = match &sharing {
            None => true,
            Some(dto) => {
                let mine = dto
                    .shares
                    .iter()
                    .find(|s| s.user_id.as_deref() == Some(user_id));
                item.can_delete == Some(false) || mine.and_then(|s| s.can_edit) == Some(false)
            }
        };
        let extra = PlaylistExtra {
            public: sharing.and_then(|dto| dto.open_access),
            read_only: Some(read_only),
            track_count: None,
        };
        Ok(map_playlist_detail(self.sid(), &item, &entries, extra))
    }

    fn create_playlist(&self, name: &str, track_ids: &[String]) -> Result<Playlist> {
        let body = json!({
            "Name": name,
            "Ids": track_ids,
            "UserId": self.client.user_id()?,
            "MediaType": "Audio",
            "IsPublic": false,
        });
        let created: WireCreated = self.client.post_json("/Playlists", body)?;
        let Some(id) = created.id.filter(|id| !id.is_empty()) else {
            let message = "Playlist creation returned no id";
            return Err(ProviderError::new(ErrorKind::InvalidResponse, message));
        };
        let item = self.get_item(&id)?;
        let extra = PlaylistExtra {
            public: Some(false),
            read_only: Some(false),
            // A server that has not counted the new entries yet leaves the field out.
            track_count: item
                .child_count
                .is_none()
                .then(|| u32::try_from(track_ids.len()).unwrap_or(u32::MAX)),
        };
        Ok(map_playlist(self.sid(), &item, extra))
    }

    /// Jellyfin playlists have a name and a public flag; there is no description to change.
    fn update_playlist(&self, id: &str, changes: &PlaylistChanges) -> Result<()> {
        let mut body = Map::new();
        if let Some(name) = &changes.name {
            body.insert("Name".to_owned(), Value::from(name.as_str()));
        }
        if let Some(public) = changes.public {
            body.insert("IsPublic".to_owned(), Value::from(public));
        }
        if body.is_empty() {
            return match changes.comment {
                Some(_) => Err(ProviderError::new(
                    ErrorKind::Unsupported,
                    "Jellyfin playlists have no description",
                )),
                None => Ok(()),
            };
        }
        let path = item_path("/Playlists", id, "");
        self.post(&path, Value::Object(body))
    }

    fn add_to_playlist(&self, id: &str, track_ids: &[String]) -> Result<()> {
        let path = item_path("/Playlists", id, "/Items");
        for ids in track_ids.chunks(ID_CHUNK) {
            let params = Params::new()
                .list("ids", ids)
                .set("userId", self.client.user_id()?);
            self.client.send(Method::Post, &path, &params, None)?;
        }
        Ok(())
    }

    fn remove_from_playlist(&self, id: &str, indices: &[usize]) -> Result<()> {
        if indices.is_empty() {
            return Ok(());
        }
        let entries = self.playlist_entries(id)?;
        let mut seen = HashSet::new();
        let wanted: Vec<&str> = indices
            .iter()
            .filter_map(|&i| entries.get(i))
            .map(String::as_str)
            .filter(|&entry| seen.insert(entry))
            .collect();
        let path = item_path("/Playlists", id, "/Items");
        for ids in wanted.chunks(ID_CHUNK) {
            let params = Params::new().list("entryIds", ids);
            self.client.send(Method::Delete, &path, &params, None)?;
        }
        Ok(())
    }

    fn reorder_playlist(&self, id: &str, tracks: &[Arc<Track>]) -> Result<()> {
        let current = self.playlist_entries(id)?;
        let target: Vec<&str> = tracks
            .iter()
            .filter_map(|t| t.playlist_entry_id.as_deref())
            .collect();
        let known: HashSet<&str> = current.iter().map(String::as_str).collect();
        let wanted: HashSet<&str> = target.iter().copied().collect();
        let same_entries = known.len() == current.len()
            && tracks.len() == current.len()
            && target.len() == current.len()
            && wanted == known;

        // Never rebuild the list by removing and re-adding it: a failure in between would leave it
        // empty or cut off, and entries added elsewhere would be lost. Report, the caller reloads.
        if !same_entries {
            let message = "The playlist entries do not match the new order";
            return Err(ProviderError::new(ErrorKind::InvalidResponse, message));
        }
        let entries = item_path("/Playlists", id, "/Items");
        for step in plan_playlist_moves(&current, &target) {
            let place = format!("/Move/{}", step.new_index);
            let path = item_path(&entries, &step.entry_id, &place);
            self.client
                .send(Method::Post, &path, &Params::new(), None)?;
        }
        Ok(())
    }

    fn delete_playlist(&self, id: &str) -> Result<()> {
        let path = item_path("/Items", id, "");
        self.client
            .send(Method::Delete, &path, &Params::new(), None)
    }

    // --- Lyrics ----------------------------------------------------------------------------------

    fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>> {
        let path = item_path("/Audio", &track.id, "/Lyrics");
        let answer: Result<WireLyricDto> = self.client.get_json(&path, &Params::new());
        match answer {
            Ok(dto) => Ok(map_lyrics(&dto)),
            Err(e) if e.kind == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    // --- Media -----------------------------------------------------------------------------------

    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        media_source(&self.client, false, track, quality)
    }

    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        media_source(&self.client, true, track, quality)
    }

    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        // A picture the user picked is its own address.
        if cover.starts_with("data:") {
            return cover.clone();
        }
        let (id, tag) = parse_cover(cover);
        let params = Params::new()
            .maybe("fillWidth", size)
            .maybe("fillHeight", size)
            .set("quality", 90)
            .maybe("tag", tag);
        self.client
            .url(&item_path("/Items", id, "/Images/Primary"), &params)
    }

    // --- Reporting -------------------------------------------------------------------------------

    /// Jellyfin counts a play when the "stopped" report arrives, so the player must always send it.
    fn report_playback(&self, event: &PlaybackEvent) -> Result<()> {
        match event {
            PlaybackEvent::Start {
                track_id,
                position_ms,
            } => self.post(
                "/Sessions/Playing",
                json!({
                    "ItemId": track_id,
                    "MediaSourceId": track_id,
                    "PositionTicks": ms_to_ticks(*position_ms),
                    "CanSeek": true,
                }),
            ),
            PlaybackEvent::Progress {
                track_id,
                position_ms,
                paused,
            } => self.post(
                "/Sessions/Playing/Progress",
                json!({
                    "ItemId": track_id,
                    "MediaSourceId": track_id,
                    "PositionTicks": ms_to_ticks(*position_ms),
                    "IsPaused": paused,
                    "CanSeek": true,
                }),
            ),
            PlaybackEvent::Stop {
                track_id,
                position_ms,
            } => self.post(
                "/Sessions/Playing/Stopped",
                json!({
                    "ItemId": track_id,
                    "MediaSourceId": track_id,
                    "PositionTicks": ms_to_ticks(*position_ms),
                }),
            ),
            // The server derives plays from the reports above.
            PlaybackEvent::Scrobble { .. } => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_ranges_are_ordered_and_capped() {
        assert_eq!(year_list(None, None), Vec::<i32>::new());
        assert_eq!(year_list(Some(1999), None), vec![1999]);
        assert_eq!(year_list(Some(2001), Some(1999)), vec![1999, 2000, 2001]);
        assert_eq!(year_list(Some(1), Some(3000)).len(), 201);
    }
}
