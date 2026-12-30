//! A wrapper around a connected provider that reports requests failing because the server cannot
//! be reached, so the app can switch to offline mode, and keeps downloaded playlists and favorites
//! in line after they were changed.

use std::sync::Arc;

use crate::model::*;
use crate::provider::{MusicProvider, PlaylistChanges, Result};

use super::Downloads;
use super::collections::CollectionKind;
use super::specs::FAVORITES_ID;

type NetworkErrorHook = Box<dyn Fn() + Send + Sync>;

struct Hooked {
    inner: Arc<dyn MusicProvider>,
    downloads: Downloads,
    on_network_error: NetworkErrorHook,
}

/// Wraps `inner`; `on_network_error` is called on the I/O thread of the failed request.
pub fn decorate_provider(
    inner: Arc<dyn MusicProvider>,
    downloads: Downloads,
    on_network_error: impl Fn() + Send + Sync + 'static,
) -> Arc<dyn MusicProvider> {
    Arc::new(Hooked {
        inner,
        downloads,
        on_network_error: Box::new(on_network_error),
    })
}

impl Hooked {
    fn watch<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(e) = &result
            && e.is_unreachable()
        {
            (self.on_network_error)();
        }
        result
    }

    /// `watch`, then syncs a downloaded collection if the change succeeded.
    fn changed(&self, result: Result<()>, kind: CollectionKind, item_id: &str) -> Result<()> {
        let result = self.watch(result);
        if result.is_ok() {
            self.downloads
                .schedule_sync(Arc::clone(&self.inner), kind, item_id);
        }
        result
    }
}

impl MusicProvider for Hooked {
    fn server(&self) -> &ServerConfig {
        self.inner.server()
    }

    fn capabilities(&self) -> &Capabilities {
        self.inner.capabilities()
    }

    fn is_offline(&self) -> bool {
        self.inner.is_offline()
    }

    fn ping(&self) -> Result<()> {
        self.watch(self.inner.ping())
    }

    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>> {
        self.watch(self.inner.album_list(kind, options))
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        self.watch(self.inner.album(id))
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        self.watch(self.inner.artists())
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        self.watch(self.inner.artist(id))
    }

    fn artist_info(&self, id: &str) -> Result<Option<ArtistInfo>> {
        self.watch(self.inner.artist_info(id))
    }

    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks> {
        self.watch(self.inner.top_tracks(artist, count))
    }

    fn similar_tracks(&self, track_id: &str, count: u32) -> Result<Tracks> {
        self.watch(self.inner.similar_tracks(track_id, count))
    }

    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks> {
        self.watch(self.inner.random_tracks(options))
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        self.watch(self.inner.track(id))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        self.watch(self.inner.genres())
    }

    fn tracks_by_genre(&self, genre: &str, page: PageOptions) -> Result<Tracks> {
        self.watch(self.inner.tracks_by_genre(genre, page))
    }

    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult> {
        self.watch(self.inner.search(query, limits))
    }

    fn starred(&self) -> Result<Starred> {
        self.watch(self.inner.starred())
    }

    fn set_starred(&self, kind: StarrableKind, id: &str, starred: bool) -> Result<()> {
        let result = self.inner.set_starred(kind, id, starred);
        match kind {
            StarrableKind::Track => self.changed(result, CollectionKind::Favorites, FAVORITES_ID),
            StarrableKind::Album | StarrableKind::Artist => self.watch(result),
        }
    }

    fn set_rating(&self, track_id: &str, rating: Option<u8>) -> Result<()> {
        self.watch(self.inner.set_rating(track_id, rating))
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        self.watch(self.inner.playlists())
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        self.watch(self.inner.playlist(id))
    }

    fn create_playlist(&self, name: &str, track_ids: &[String]) -> Result<Playlist> {
        self.watch(self.inner.create_playlist(name, track_ids))
    }

    fn update_playlist(&self, id: &str, changes: &PlaylistChanges) -> Result<()> {
        let result = self.inner.update_playlist(id, changes);
        self.changed(result, CollectionKind::Playlist, id)
    }

    fn add_to_playlist(&self, id: &str, track_ids: &[String]) -> Result<()> {
        let result = self.inner.add_to_playlist(id, track_ids);
        self.changed(result, CollectionKind::Playlist, id)
    }

    fn remove_from_playlist(&self, id: &str, indices: &[usize]) -> Result<()> {
        let result = self.inner.remove_from_playlist(id, indices);
        self.changed(result, CollectionKind::Playlist, id)
    }

    fn reorder_playlist(&self, id: &str, tracks: &[Arc<Track>]) -> Result<()> {
        let result = self.inner.reorder_playlist(id, tracks);
        self.changed(result, CollectionKind::Playlist, id)
    }

    fn delete_playlist(&self, id: &str) -> Result<()> {
        self.watch(self.inner.delete_playlist(id))?;
        let server_id = &self.inner.server().id;
        // The playlist is gone on the server; failing to clean up must not look like it is not.
        let removed = self.downloads.load(server_id).and_then(|()| {
            if self
                .downloads
                .collection(server_id, CollectionKind::Playlist, id)
                .is_none()
            {
                return Ok(());
            }
            self.downloads
                .remove_collection_download(server_id, CollectionKind::Playlist, id)
        });
        if let Err(e) = removed {
            log::warn!("could not remove the downloads of a deleted playlist: {e}");
        }
        Ok(())
    }

    fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>> {
        self.watch(self.inner.lyrics(track))
    }

    fn stream_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.inner.stream_source(track, quality)
    }

    fn download_source(&self, track: &Track, quality: StreamQuality) -> Result<StreamSource> {
        self.inner.download_source(track, quality)
    }

    fn cover_url(&self, cover: &CoverRef, size: Option<u32>) -> String {
        self.inner.cover_url(cover, size)
    }

    fn report_playback(&self, event: &PlaybackEvent) -> Result<()> {
        self.watch(self.inner.report_playback(event))
    }

    fn save_play_queue(&self, queue: &SavedPlayQueue) -> Result<()> {
        self.watch(self.inner.save_play_queue(queue))
    }

    fn play_queue(&self) -> Result<Option<SavedPlayQueue>> {
        self.watch(self.inner.play_queue())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::downloads::specs::{favorites_spec, playlist_spec};
    use crate::downloads::testing::{FakeProvider, Fixture, playlist, tracks};
    use crate::provider::ErrorKind;

    struct Hooks {
        fixture: Fixture,
        base: Arc<FakeProvider>,
        provider: Arc<dyn MusicProvider>,
        errors: Arc<AtomicUsize>,
    }

    fn hooks() -> Hooks {
        let fixture = Fixture::new();
        let base = Arc::new(FakeProvider::new());
        let errors = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&errors);
        let provider = decorate_provider(
            Arc::clone(&base) as Arc<dyn MusicProvider>,
            fixture.downloads.clone(),
            move || {
                counter.fetch_add(1, Ordering::Relaxed);
            },
        );
        Hooks {
            fixture,
            base,
            provider,
            errors,
        }
    }

    impl Hooks {
        fn errors(&self) -> usize {
            self.errors.load(Ordering::Relaxed)
        }

        /// Downloads the playlist and the favorites.
        fn register(&self) {
            let downloads = &self.fixture.downloads;
            downloads
                .download_collection(self.base.as_ref(), &playlist_spec(playlist()))
                .unwrap();
            downloads
                .download_collection(
                    self.base.as_ref(),
                    &favorites_spec(tracks(&[4]), "Favorites", None),
                )
                .unwrap();
        }

        /// The syncs that are waiting; they are dropped so that the next look is clean.
        fn take_syncs(&self) -> Vec<(CollectionKind, String)> {
            let waiting = self.fixture.downloads.shared.syncs.waiting();
            self.fixture.downloads.cancel_scheduled_syncs();
            waiting
                .into_iter()
                .map(|(_, kind, id)| (kind, id))
                .collect()
        }
    }

    #[test]
    fn behaves_like_the_wrapped_provider() {
        let h = hooks();
        assert_eq!(h.provider.server().id, "srv1");
        assert!(h.provider.capabilities().lyrics);
        assert!(!h.provider.is_offline());
        assert_eq!(
            h.provider.album("al1").unwrap().album.name,
            "Morning Static"
        );
        assert_eq!(
            h.provider.cover_url(&"al1".to_string(), Some(64)),
            "http://test.local/cover/al1?size=64"
        );
        let track = h.provider.track("t1").unwrap();
        let source = h
            .provider
            .stream_source(&track, StreamQuality::default())
            .unwrap();
        assert!(source.url.contains("/stream/t1"));
        assert_eq!(h.errors(), 0);
    }

    #[test]
    fn reports_network_and_timeout_errors_and_still_fails() {
        let h = hooks();
        h.base.fail("album", ErrorKind::Network, None);
        h.base.fail("artist", ErrorKind::Timeout, None);
        assert_eq!(
            h.provider.album("al1").unwrap_err().kind,
            ErrorKind::Network
        );
        assert_eq!(
            h.provider.artist("ar1").unwrap_err().kind,
            ErrorKind::Timeout
        );
        assert_eq!(h.errors(), 2);
    }

    #[test]
    fn reports_a_proxy_in_front_of_a_stopped_server_but_no_error_of_the_server_itself() {
        let h = hooks();
        h.base.fail("album", ErrorKind::Server, Some(502));
        h.base.fail("artist", ErrorKind::Server, Some(500));
        assert_eq!(h.provider.artist("ar1").unwrap_err().code, Some(500));
        assert_eq!(h.errors(), 0);
        assert_eq!(h.provider.album("al1").unwrap_err().code, Some(502));
        assert_eq!(h.errors(), 1);
    }

    #[test]
    fn ignores_other_errors() {
        let h = hooks();
        assert_eq!(
            h.provider.album("missing").unwrap_err().kind,
            ErrorKind::NotFound
        );
        assert_eq!(h.errors(), 0);
    }

    #[test]
    fn syncs_the_favorites_after_a_track_was_starred() {
        let h = hooks();
        h.register();
        h.provider
            .set_starred(StarrableKind::Track, "t1", true)
            .unwrap();
        assert_eq!(
            h.take_syncs(),
            [(CollectionKind::Favorites, FAVORITES_ID.to_string())]
        );
        h.provider
            .set_starred(StarrableKind::Album, "al1", true)
            .unwrap();
        assert!(h.take_syncs().is_empty());
    }

    #[test]
    fn syncs_a_playlist_after_it_was_changed() {
        let h = hooks();
        h.register();
        let playlist = [(CollectionKind::Playlist, "pl1".to_string())];
        h.provider
            .add_to_playlist("pl1", &["t2".to_string()])
            .unwrap();
        assert_eq!(h.take_syncs(), playlist);
        h.provider.remove_from_playlist("pl1", &[0]).unwrap();
        assert_eq!(h.take_syncs(), playlist);
        h.provider
            .update_playlist("pl1", &PlaylistChanges::default())
            .unwrap();
        assert_eq!(h.take_syncs(), playlist);
        h.provider.reorder_playlist("pl1", &[]).unwrap();
        assert_eq!(h.take_syncs(), playlist);
        // Not downloaded: nothing to keep up to date.
        h.provider.add_to_playlist("other", &[]).unwrap();
        assert!(h.take_syncs().is_empty());
    }

    #[test]
    fn drops_the_download_of_a_deleted_playlist() {
        let h = hooks();
        h.register();
        h.provider.delete_playlist("pl1").unwrap();
        let kinds: Vec<CollectionKind> = h
            .fixture
            .downloads
            .collections("srv1")
            .iter()
            .map(|c| c.kind)
            .collect();
        assert_eq!(kinds, [CollectionKind::Favorites]);
    }

    #[test]
    fn does_not_sync_when_the_change_failed() {
        let h = hooks();
        h.register();
        h.base.fail("add_to_playlist", ErrorKind::Server, Some(500));
        assert!(
            h.provider
                .add_to_playlist("pl1", &["t2".to_string()])
                .is_err()
        );
        assert!(h.take_syncs().is_empty());
    }
}
