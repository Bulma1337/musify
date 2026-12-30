//! The library as far as it is downloaded, served through `MusicProvider`, so that every page works
//! offline without knowing about it. Anything that needs the server fails with a network error.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::model::*;
use crate::player_shuffle::Random;
use crate::provider::{ErrorKind, MusicProvider, PlaylistChanges, ProviderError, Result};

use super::catalog::CollectionEntry;
use super::collections::CollectionKind;
use super::paths;
use super::specs::{CollectionSnapshot, FAVORITES_ID, iso_date};
use super::store;
use super::{DownloadError, Downloads};

fn offline_error() -> ProviderError {
    ProviderError::new(
        ErrorKind::Network,
        "The server is not reachable (offline mode)",
    )
}

fn not_found(what: &str) -> ProviderError {
    ProviderError::new(ErrorKind::NotFound, format!("{what} is not downloaded"))
}

/// Sorting key for names: case and accents do not separate neighbours.
fn name_key(name: &str) -> String {
    name.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn shuffle<T>(items: &mut [T]) {
    let mut random = Random::from_entropy();
    for i in (1..items.len()).rev() {
        let j = (random.next_f64() * (i + 1) as f64) as usize;
        items.swap(i, j);
    }
}

fn page<T>(items: Vec<T>, offset: Option<u32>, size: Option<u32>) -> Vec<T> {
    items
        .into_iter()
        .skip(offset.unwrap_or(0) as usize)
        .take(size.map_or(usize::MAX, |s| s as usize))
        .collect()
}

fn total_duration(tracks: &[Arc<Track>]) -> u64 {
    tracks.iter().map(|t| t.duration_ms).sum()
}

fn album_artists_of(track: &Track) -> &[ArtistRef] {
    if track.album_artists.is_empty() {
        &track.artists
    } else {
        &track.album_artists
    }
}

/// All artists a track names: those of its album first.
fn artists_of(track: &Track) -> impl Iterator<Item = &ArtistRef> {
    track.album_artists.iter().chain(&track.artists)
}

/// An album assembled from downloaded tracks that carry its id. `tracks` must not be empty.
fn album_from_tracks(id: &str, tracks: &[Arc<Track>]) -> Album {
    let Some(first) = tracks.first() else {
        return Album::default();
    };
    let artists = album_artists_of(first).to_vec();
    let mut genres: Vec<String> = Vec::new();
    for genre in tracks.iter().flat_map(|t| &t.genres) {
        if !genres.contains(genre) {
            genres.push(genre.clone());
        }
    }
    Album {
        id: id.to_owned(),
        server_id: first.server_id.clone(),
        name: first
            .album
            .as_ref()
            .map_or_else(|| first.title.clone(), |a| a.name.clone()),
        artist_line: artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        artists,
        year: tracks.iter().filter_map(|t| t.year).min(),
        genres,
        cover: first.cover.clone(),
        track_count: tracks.len() as u32,
        duration_ms: total_duration(tracks),
        ..Album::default()
    }
}

/// What is downloaded at one moment.
#[derive(Default)]
struct Library {
    /// Finished downloads, oldest first.
    tracks: Tracks,
    by_id: HashMap<String, Arc<Track>>,
    collections: Vec<CollectionEntry>,
}

impl Library {
    fn collection(&self, kind: CollectionKind, item_id: &str) -> Option<&CollectionEntry> {
        self.collections
            .iter()
            .find(|c| c.kind == kind && c.item_id == item_id)
    }

    /// The downloaded tracks of a collection, in its order.
    fn tracks_of(&self, collection: &CollectionEntry) -> Tracks {
        collection
            .track_ids
            .iter()
            .filter_map(|id| self.by_id.get(id).cloned())
            .collect()
    }

    /// An album that was downloaded as a whole, from its snapshot.
    fn album_collection(&self, collection: &CollectionEntry) -> Option<(Album, Tracks)> {
        let CollectionSnapshot::Album { album } = &collection.snapshot else {
            return None;
        };
        let tracks = self.tracks_of(collection);
        if tracks.is_empty() {
            return None;
        }
        let album = Album {
            starred: true,
            track_count: tracks.len() as u32,
            duration_ms: total_duration(&tracks),
            ..album.album.clone()
        };
        Some((album, tracks))
    }

    /// Downloaded album collections plus albums assembled from single tracks.
    fn albums(&self) -> Vec<Album> {
        let mut albums = Vec::new();
        let mut taken: HashSet<&str> = HashSet::new();
        for collection in &self.collections {
            if let Some((mut album, _)) = self.album_collection(collection) {
                album.added_at = iso_date(collection.added_at);
                taken.insert(&collection.item_id);
                albums.push(album);
            }
        }
        let mut order: Vec<&str> = Vec::new();
        let mut loose: HashMap<&str, Tracks> = HashMap::new();
        for track in &self.tracks {
            let Some(album) = &track.album else {
                continue;
            };
            if album.id.is_empty() || taken.contains(album.id.as_str()) {
                continue;
            }
            loose
                .entry(&album.id)
                .or_insert_with(|| {
                    order.push(&album.id);
                    Vec::new()
                })
                .push(Arc::clone(track));
        }
        for id in order {
            if let Some(tracks) = loose.get(id) {
                albums.push(album_from_tracks(id, tracks));
            }
        }
        albums
    }
}

/// Serves the downloads of one server.
pub struct OfflineProvider {
    server: ServerConfig,
    capabilities: Capabilities,
    downloads: Downloads,
    /// Cover reference → the image saved with the downloads, relative to their folder.
    covers: HashMap<String, String>,
}

impl OfflineProvider {
    /// Loads what is downloaded for the server. Blocks.
    pub fn create(
        server: ServerConfig,
        downloads: Downloads,
    ) -> std::result::Result<Self, DownloadError> {
        downloads.load(&server.id)?;
        let covers = downloads
            .shared
            .manager
            .db()
            .with(|c| store::server_covers(c, &server.id))?;
        Ok(Self {
            covers,
            ..Self::empty(server, downloads)
        })
    }

    /// Without the saved covers, and with nothing in it if the downloads could not be loaded.
    pub fn empty(server: ServerConfig, downloads: Downloads) -> Self {
        Self {
            server,
            capabilities: Capabilities {
                top_tracks: true,
                ..Capabilities::default()
            },
            downloads,
            covers: HashMap::new(),
        }
    }

    fn library(&self) -> Library {
        self.downloads
            .look(&self.server.id, |catalog| {
                let tracks: Tracks = catalog
                    .done_entries()
                    .iter()
                    .map(|e| Arc::clone(&e.track))
                    .collect();
                Library {
                    by_id: tracks
                        .iter()
                        .map(|t| (t.id.clone(), Arc::clone(t)))
                        .collect(),
                    tracks,
                    collections: catalog.collections().to_vec(),
                }
            })
            .unwrap_or_default()
    }

    fn artist_of(&self, id: &str, name: &str) -> Artist {
        Artist {
            id: id.to_owned(),
            server_id: self.server.id.clone(),
            name: name.to_owned(),
            ..Artist::default()
        }
    }

    fn artists_in(&self, library: &Library) -> Vec<Artist> {
        let mut seen = HashSet::new();
        let mut artists = Vec::new();
        for artist in library.tracks.iter().flat_map(|t| artists_of(t)) {
            if let Some(id) = artist.id.as_deref()
                && !id.is_empty()
                && seen.insert(id)
            {
                artists.push(self.artist_of(id, &artist.name));
            }
        }
        artists.sort_by_cached_key(|a| name_key(&a.name));
        artists
    }

    fn playlist_of(library: &Library, collection: &CollectionEntry) -> Option<(Playlist, Tracks)> {
        let CollectionSnapshot::Playlist { playlist } = &collection.snapshot else {
            return None;
        };
        let tracks = library.tracks_of(collection);
        let playlist = Playlist {
            track_count: tracks.len() as u32,
            duration_ms: total_duration(&tracks),
            read_only: true,
            ..playlist.clone()
        };
        Some((playlist, tracks))
    }
}

impl MusicProvider for OfflineProvider {
    fn server(&self) -> &ServerConfig {
        &self.server
    }

    fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }

    fn is_offline(&self) -> bool {
        true
    }

    fn ping(&self) -> Result<()> {
        Err(offline_error())
    }

    // --- Browsing --------------------------------------------------------------------------------

    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>> {
        let mut albums = self.library().albums();
        match kind {
            AlbumListType::AlphabeticalByName => {
                albums.sort_by_cached_key(|a| name_key(&a.name));
            }
            AlbumListType::AlphabeticalByArtist => {
                albums.sort_by_cached_key(|a| name_key(&a.artist_line));
            }
            AlbumListType::ByYear => {
                let from = options.from_year.unwrap_or(0);
                let to = options.to_year.unwrap_or(i32::MAX);
                albums.retain(|a| a.year.is_some_and(|y| y >= from && y <= to));
            }
            AlbumListType::ByGenre => {
                albums.retain(|a| options.genre.as_ref().is_some_and(|g| a.genres.contains(g)))
            }
            AlbumListType::Random => shuffle(&mut albums),
            // Newest download first (recently added or played, most played, starred …).
            AlbumListType::RecentlyPlayed
            | AlbumListType::RecentlyAdded
            | AlbumListType::MostPlayed
            | AlbumListType::Starred
            | AlbumListType::HighestRated => albums.sort_by(|a, b| b.added_at.cmp(&a.added_at)),
        }
        Ok(page(
            albums,
            options.offset,
            Some(options.size.unwrap_or(50)),
        ))
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        let library = self.library();
        if let Some(collection) = library.collection(CollectionKind::Album, id)
            && let Some((album, tracks)) = library.album_collection(collection)
        {
            let disc_titles = match &collection.snapshot {
                CollectionSnapshot::Album { album } => album.disc_titles(),
                _ => Vec::new(),
            };
            return Ok(AlbumDetail {
                album,
                tracks,
                disc_titles,
            });
        }
        let mut tracks: Tracks = library
            .tracks
            .iter()
            .filter(|t| t.album.as_ref().is_some_and(|a| a.id == id))
            .cloned()
            .collect();
        if tracks.is_empty() {
            return Err(not_found("album"));
        }
        tracks.sort_by_key(|t| (t.disc_number.unwrap_or(1), t.track_number.unwrap_or(0)));
        Ok(AlbumDetail {
            album: album_from_tracks(id, &tracks),
            tracks,
            disc_titles: Vec::new(),
        })
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        Ok(self.artists_in(&self.library()))
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        let library = self.library();
        let name = library
            .tracks
            .iter()
            .flat_map(|t| artists_of(t))
            .find(|a| a.id.as_deref() == Some(id))
            .map(|a| a.name.clone())
            .ok_or_else(|| not_found("artist"))?;
        let mut albums = library.albums();
        albums.retain(|a| a.artists.iter().any(|x| x.id.as_deref() == Some(id)));
        albums.sort_by_key(|a| Reverse(a.year.unwrap_or(0)));
        let artist = Artist {
            album_count: Some(albums.len() as u32),
            ..self.artist_of(id, &name)
        };
        Ok(ArtistDetail { artist, albums })
    }

    fn artist_info(&self, _id: &str) -> Result<Option<ArtistInfo>> {
        Ok(None)
    }

    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks> {
        let mut tracks = self.library().tracks;
        tracks.retain(|t| {
            t.artists.iter().any(|a| match &artist.id {
                Some(id) => a.id.as_ref() == Some(id),
                None => a.name == artist.name,
            })
        });
        tracks.sort_by_key(|t| Reverse(t.play_count.unwrap_or(0)));
        tracks.truncate(count as usize);
        Ok(tracks)
    }

    fn similar_tracks(&self, _track_id: &str, _count: u32) -> Result<Tracks> {
        Ok(Vec::new())
    }

    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks> {
        let genre = options.genre.as_ref().filter(|g| !g.is_empty());
        let mut pool = self.library().tracks;
        pool.retain(|t| {
            genre.is_none_or(|g| t.genres.contains(g))
                && options
                    .from_year
                    .is_none_or(|from| t.year.is_some_and(|y| y >= from))
                && options
                    .to_year
                    .is_none_or(|to| t.year.is_some_and(|y| y <= to))
        });
        shuffle(&mut pool);
        pool.truncate(options.size.unwrap_or(20) as usize);
        Ok(pool)
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        self.library()
            .by_id
            .get(id)
            .cloned()
            .ok_or_else(|| not_found("track"))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        let library = self.library();
        let mut genres: HashMap<&str, (u32, HashSet<&str>)> = HashMap::new();
        for track in &library.tracks {
            for name in &track.genres {
                let (tracks, albums) = genres.entry(name).or_default();
                *tracks += 1;
                if let Some(album) = &track.album {
                    albums.insert(&album.id);
                }
            }
        }
        let mut genres: Vec<Genre> = genres
            .into_iter()
            .map(|(name, (tracks, albums))| Genre {
                name: name.to_owned(),
                track_count: Some(tracks),
                album_count: Some(albums.len() as u32),
            })
            .collect();
        genres.sort_by_cached_key(|g| (name_key(&g.name), g.name.clone()));
        Ok(genres)
    }

    fn tracks_by_genre(&self, genre: &str, options: PageOptions) -> Result<Tracks> {
        let mut tracks = self.library().tracks;
        tracks.retain(|t| t.genres.iter().any(|g| g == genre));
        Ok(page(tracks, options.offset, options.size))
    }

    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult> {
        let q = query.trim().to_lowercase();
        let matches = |text: &str| text.to_lowercase().contains(&q);
        let library = self.library();
        let mut artists = self.artists_in(&library);
        artists.retain(|a| matches(&a.name));
        let mut albums = library.albums();
        albums.retain(|a| matches(&a.name) || matches(&a.artist_line));
        let mut tracks = library.tracks;
        tracks.retain(|t| {
            matches(&t.title)
                || matches(&t.artist_line)
                || t.album.as_ref().is_some_and(|a| matches(&a.name))
        });
        Ok(SearchResult {
            artists: page(artists, limits.offset, Some(limits.artists.unwrap_or(20))),
            albums: page(albums, limits.offset, Some(limits.albums.unwrap_or(20))),
            tracks: page(tracks, limits.offset, Some(limits.tracks.unwrap_or(50))),
        })
    }

    // --- Favorites and playlists (from the downloaded collections) -------------------------------

    fn starred(&self) -> Result<Starred> {
        let library = self.library();
        let tracks = library
            .collection(CollectionKind::Favorites, FAVORITES_ID)
            .map(|c| library.tracks_of(c))
            .unwrap_or_default();
        let mut albums = library.albums();
        albums.retain(|a| library.collection(CollectionKind::Album, &a.id).is_some());
        Ok(Starred {
            tracks,
            albums,
            artists: Vec::new(),
        })
    }

    fn set_starred(&self, _kind: StarrableKind, _id: &str, _starred: bool) -> Result<()> {
        Err(offline_error())
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        let library = self.library();
        Ok(library
            .collections
            .iter()
            .filter_map(|c| Self::playlist_of(&library, c))
            .map(|(playlist, _)| playlist)
            .collect())
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        let library = self.library();
        library
            .collection(CollectionKind::Playlist, id)
            .and_then(|c| Self::playlist_of(&library, c))
            .map(|(playlist, tracks)| PlaylistDetail { playlist, tracks })
            .ok_or_else(|| not_found("playlist"))
    }

    fn create_playlist(&self, _name: &str, _track_ids: &[String]) -> Result<Playlist> {
        Err(offline_error())
    }

    fn update_playlist(&self, _id: &str, _changes: &PlaylistChanges) -> Result<()> {
        Err(offline_error())
    }

    fn add_to_playlist(&self, _id: &str, _track_ids: &[String]) -> Result<()> {
        Err(offline_error())
    }

    fn remove_from_playlist(&self, _id: &str, _indices: &[usize]) -> Result<()> {
        Err(offline_error())
    }

    fn reorder_playlist(&self, _id: &str, _tracks: &[Arc<Track>]) -> Result<()> {
        Err(offline_error())
    }

    fn delete_playlist(&self, _id: &str) -> Result<()> {
        Err(offline_error())
    }

    fn lyrics(&self, _track: &Track) -> Result<Option<Lyrics>> {
        Ok(None)
    }

    // --- Media -----------------------------------------------------------------------------------

    fn stream_source(&self, _track: &Track, _quality: StreamQuality) -> Result<StreamSource> {
        Err(offline_error())
    }

    fn download_source(&self, _track: &Track, _quality: StreamQuality) -> Result<StreamSource> {
        Err(offline_error())
    }

    /// Covers saved with downloaded albums, as `file:` URLs; everything else has none. A cover the
    /// user picked (`data:`) is its own address.
    fn cover_url(&self, cover: &CoverRef, _size: Option<u32>) -> String {
        if cover.starts_with("data:") {
            return cover.clone();
        }
        self.covers
            .get(cover)
            .and_then(|stored| paths::from_db_path(&self.downloads.dir(), stored))
            .and_then(|path| url::Url::from_file_path(path).ok())
            .map(String::from)
            .unwrap_or_default()
    }

    fn report_playback(&self, _event: &PlaybackEvent) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::manager::DownloadUpdate;
    use crate::downloads::testing::{Fixture, fake_server, track};

    fn ids(tracks: &[Arc<Track>]) -> Vec<&str> {
        tracks.iter().map(|t| t.id.as_str()).collect()
    }

    /// Album al1 and the playlist are downloaded as collections; t7 (Nordlicht) on its own; t8 is
    /// still queued.
    fn library() -> (Fixture, OfflineProvider) {
        let f = Fixture::new();
        for n in [1, 2, 3, 5] {
            f.seed_done(n, false);
        }
        f.seed_done(7, true);
        f.seed_queued(8, false);
        f.seed_done(9, false);
        f.seed_collection("album", "al1", &["t1", "t2", "t3"]);
        f.seed_collection("playlist", "pl1", &["t1", "t5", "t7", "t9"]);
        f.seed_collection("favorites", FAVORITES_ID, &["t3", "t9"]);
        let offline = OfflineProvider::create(fake_server(), f.downloads.clone()).unwrap();
        (f, offline)
    }

    #[test]
    fn serves_an_album_from_its_snapshot_with_the_downloaded_tracks_only() {
        let (_f, offline) = library();
        let album = offline.album("al1").unwrap();
        assert_eq!(album.album.name, "Morning Static");
        assert_eq!(ids(&album.tracks), ["t1", "t2", "t3"]);
        assert_eq!(album.album.track_count, 3);
    }

    #[test]
    fn assembles_an_album_from_single_downloaded_tracks() {
        let (_f, offline) = library();
        let album = offline.album("al3").unwrap();
        assert_eq!(
            (album.album.name.as_str(), album.album.artist_line.as_str()),
            ("Nordlicht", "Kollektiv Nord")
        );
        assert_eq!(ids(&album.tracks), ["t7", "t9"]);
    }

    #[test]
    fn answers_not_found_for_albums_that_are_not_downloaded() {
        let (_f, offline) = library();
        assert_eq!(
            offline.album("al-missing").unwrap_err().kind,
            ErrorKind::NotFound
        );
    }

    #[test]
    fn serves_playlists_and_favorites_from_the_stored_collections() {
        let (_f, offline) = library();
        let playlists = offline.playlists().unwrap();
        assert_eq!(playlists.len(), 1);
        // Only t1, t5, t7 and t9 of the playlist are on disk.
        let playlist = &playlists[0];
        assert_eq!(
            (
                playlist.id.as_str(),
                playlist.name.as_str(),
                playlist.track_count,
                playlist.read_only
            ),
            ("pl1", "Road Trip", 4, true)
        );
        let detail = offline.playlist("pl1").unwrap();
        assert_eq!(ids(&detail.tracks), ["t1", "t5", "t7", "t9"]);

        let starred = offline.starred().unwrap();
        assert_eq!(ids(&starred.tracks), ["t3", "t9"]);
        let albums: Vec<&str> = starred.albums.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(albums, ["al1"]);
    }

    #[test]
    fn lists_downloaded_albums_for_the_home_page() {
        let (_f, offline) = library();
        let list = |size| {
            let options = AlbumListOptions {
                size: Some(size),
                ..AlbumListOptions::default()
            };
            offline
                .album_list(AlbumListType::RecentlyAdded, &options)
                .unwrap()
        };
        let mut all: Vec<String> = list(10).into_iter().map(|a| a.id).collect();
        all.sort();
        assert_eq!(all, ["al1", "al2", "al3"]);
        assert_eq!(list(1).len(), 1);
    }

    #[test]
    fn searches_inside_the_downloaded_music() {
        let (_f, offline) = library();
        let result = offline.search("nord", SearchLimits::default()).unwrap();
        let albums: Vec<&str> = result.albums.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(albums, ["Nordlicht"]);
        assert_eq!(ids(&result.tracks), ["t7", "t9"]);
        let nothing = offline.search("zzz", SearchLimits::default()).unwrap();
        assert!(nothing.tracks.is_empty());
    }

    #[test]
    fn knows_artists_genres_and_top_tracks_of_the_downloads() {
        let (_f, offline) = library();
        let names: Vec<String> = offline
            .artists()
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect();
        assert_eq!(names, ["Aurora Lane", "Kollektiv Nord"]);
        let mut albums: Vec<String> = offline
            .artist("ar1")
            .unwrap()
            .albums
            .into_iter()
            .map(|a| a.id)
            .collect();
        albums.sort();
        assert_eq!(albums, ["al1", "al2"]);
        assert_eq!(
            offline.genres().unwrap(),
            [Genre {
                name: "Electronic".into(),
                track_count: Some(6),
                album_count: Some(3),
            }]
        );
        let artist = ArtistRef {
            id: Some("ar1".into()),
            name: "Aurora Lane".into(),
        };
        assert_eq!(ids(&offline.top_tracks(&artist, 2).unwrap()), ["t5", "t3"]);
    }

    #[test]
    fn stays_in_step_while_downloads_finish() {
        let (f, offline) = library();
        let electronic = || {
            offline
                .tracks_by_genre("Electronic", PageOptions::default())
                .unwrap()
        };
        assert!(!ids(&electronic()).contains(&"t8"));
        f.downloads.apply_updates(&[DownloadUpdate {
            server_id: "srv1".into(),
            track_id: "t8".into(),
            state: "done".into(),
            bytes_done: 5,
            bytes_total: Some(5),
            error: None,
            path: Some("D:/x/t8.flac".into()),
            size_bytes: 5,
        }]);
        assert!(ids(&electronic()).contains(&"t8"));
    }

    #[test]
    fn refuses_everything_that_needs_the_server_with_a_network_error() {
        let (_f, offline) = library();
        let quality = StreamQuality::default();
        let errors = [
            offline.ping().err(),
            offline.set_starred(StarrableKind::Track, "t1", true).err(),
            offline.create_playlist("x", &[]).err(),
            offline.add_to_playlist("pl1", &["t1".into()]).err(),
            offline.delete_playlist("pl1").err(),
            offline.stream_source(&track(1), quality).err(),
            offline.download_source(&track(1), quality).err(),
        ];
        for error in errors {
            assert_eq!(error.unwrap().kind, ErrorKind::Network);
        }
        assert!(offline.is_offline());
    }

    #[test]
    fn points_covers_at_the_images_saved_with_downloads() {
        let f = Fixture::new();
        f.sql(
            "INSERT INTO download_covers (server_id, cover_ref, path)
             VALUES ('srv1', 'al1', 'Test Server/x/cover.jpg')",
        );
        let offline = OfflineProvider::create(fake_server(), f.downloads.clone()).unwrap();
        let url = offline.cover_url(&"al1".to_string(), Some(300));
        assert!(url.starts_with("file:"), "{url}");
        assert!(url.ends_with("/Test%20Server/x/cover.jpg"), "{url}");
        assert_eq!(offline.cover_url(&"al9".to_string(), None), "");
        let picked = "data:image/png;base64,AA==".to_string();
        assert_eq!(offline.cover_url(&picked, None), picked);
    }

    #[test]
    fn is_empty_not_broken_when_nothing_is_downloaded() {
        let f = Fixture::new();
        let offline = OfflineProvider::create(fake_server(), f.downloads.clone()).unwrap();
        assert!(offline.playlists().unwrap().is_empty());
        let options = AlbumListOptions::default();
        assert!(
            offline
                .album_list(AlbumListType::RecentlyAdded, &options)
                .unwrap()
                .is_empty()
        );
        assert!(offline.starred().unwrap().tracks.is_empty());
        assert!(
            offline
                .search("a", SearchLimits::default())
                .unwrap()
                .tracks
                .is_empty()
        );
    }

    #[test]
    fn sorts_names_without_regard_to_case_and_accents() {
        let mut names = ["zebra", "Éclair", "apple", "Österreich", "ocean"];
        names.sort_by_cached_key(|n| name_key(n));
        assert_eq!(names, ["apple", "Éclair", "ocean", "Österreich", "zebra"]);
    }
}
