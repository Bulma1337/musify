//! Wraps a connected provider without changing the `MusicProvider` interface: reports requests
//! that find the server unreachable, so the app can switch to offline mode, and successful changes
//! of favorites and playlists, so downloaded copies can follow.

use std::sync::Arc;

use crate::model::*;
use crate::provider::{MusicProvider, PlaylistChanges, ProviderError, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryEdit {
    /// A favorite was added or removed.
    Starred {
        kind: StarrableKind,
        id: String,
        starred: bool,
    },
    PlaylistCreated(String),
    /// Name, description, visibility or tracks of this playlist.
    PlaylistChanged(String),
    PlaylistDeleted(String),
}

/// A change the user made on the server.
#[derive(Clone)]
pub struct LibraryChange {
    /// The connection the change was made on, for loading the new content.
    pub provider: Arc<dyn MusicProvider>,
    pub edit: LibraryEdit,
}

pub(super) struct Hooks {
    /// A request failed because the server could not be reached.
    pub unreachable: Box<dyn Fn() + Send + Sync>,
    pub library_changed: Box<dyn Fn(LibraryChange) + Send + Sync>,
}

pub(super) fn watch(inner: Arc<dyn MusicProvider>, hooks: Hooks) -> Arc<dyn MusicProvider> {
    Arc::new(Watched { inner, hooks })
}

struct Watched {
    inner: Arc<dyn MusicProvider>,
    hooks: Hooks,
}

impl Watched {
    fn seen<T>(&self, result: Result<T>) -> Result<T> {
        if result
            .as_ref()
            .is_err_and(|e: &ProviderError| e.is_unreachable())
        {
            (self.hooks.unreachable)();
        }
        result
    }

    /// `seen`, and reports the change if the server accepted it.
    fn edited<T>(&self, result: Result<T>, edit: impl FnOnce(&T) -> LibraryEdit) -> Result<T> {
        let result = self.seen(result);
        if let Ok(value) = &result {
            (self.hooks.library_changed)(LibraryChange {
                provider: Arc::clone(&self.inner),
                edit: edit(value),
            });
        }
        result
    }
}

impl MusicProvider for Watched {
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
        self.seen(self.inner.ping())
    }

    fn album_list(&self, kind: AlbumListType, options: &AlbumListOptions) -> Result<Vec<Album>> {
        self.seen(self.inner.album_list(kind, options))
    }

    fn album(&self, id: &str) -> Result<AlbumDetail> {
        self.seen(self.inner.album(id))
    }

    fn artists(&self) -> Result<Vec<Artist>> {
        self.seen(self.inner.artists())
    }

    fn artist(&self, id: &str) -> Result<ArtistDetail> {
        self.seen(self.inner.artist(id))
    }

    fn artist_info(&self, id: &str) -> Result<Option<ArtistInfo>> {
        self.seen(self.inner.artist_info(id))
    }

    fn top_tracks(&self, artist: &ArtistRef, count: u32) -> Result<Tracks> {
        self.seen(self.inner.top_tracks(artist, count))
    }

    fn similar_tracks(&self, track_id: &str, count: u32) -> Result<Tracks> {
        self.seen(self.inner.similar_tracks(track_id, count))
    }

    fn random_tracks(&self, options: &RandomOptions) -> Result<Tracks> {
        self.seen(self.inner.random_tracks(options))
    }

    fn track(&self, id: &str) -> Result<Arc<Track>> {
        self.seen(self.inner.track(id))
    }

    fn genres(&self) -> Result<Vec<Genre>> {
        self.seen(self.inner.genres())
    }

    fn tracks_by_genre(&self, genre: &str, page: PageOptions) -> Result<Tracks> {
        self.seen(self.inner.tracks_by_genre(genre, page))
    }

    fn search(&self, query: &str, limits: SearchLimits) -> Result<SearchResult> {
        self.seen(self.inner.search(query, limits))
    }

    fn starred(&self) -> Result<Starred> {
        self.seen(self.inner.starred())
    }

    fn set_starred(&self, kind: StarrableKind, id: &str, starred: bool) -> Result<()> {
        self.edited(self.inner.set_starred(kind, id, starred), |_| {
            LibraryEdit::Starred {
                kind,
                id: id.to_owned(),
                starred,
            }
        })
    }

    fn set_rating(&self, track_id: &str, rating: Option<u8>) -> Result<()> {
        self.seen(self.inner.set_rating(track_id, rating))
    }

    fn playlists(&self) -> Result<Vec<Playlist>> {
        self.seen(self.inner.playlists())
    }

    fn playlist(&self, id: &str) -> Result<PlaylistDetail> {
        self.seen(self.inner.playlist(id))
    }

    fn create_playlist(&self, name: &str, track_ids: &[String]) -> Result<Playlist> {
        self.edited(self.inner.create_playlist(name, track_ids), |playlist| {
            LibraryEdit::PlaylistCreated(playlist.id.clone())
        })
    }

    fn update_playlist(&self, id: &str, changes: &PlaylistChanges) -> Result<()> {
        self.edited(self.inner.update_playlist(id, changes), |_| {
            LibraryEdit::PlaylistChanged(id.to_owned())
        })
    }

    fn add_to_playlist(&self, id: &str, track_ids: &[String]) -> Result<()> {
        self.edited(self.inner.add_to_playlist(id, track_ids), |_| {
            LibraryEdit::PlaylistChanged(id.to_owned())
        })
    }

    fn remove_from_playlist(&self, id: &str, indices: &[usize]) -> Result<()> {
        self.edited(self.inner.remove_from_playlist(id, indices), |_| {
            LibraryEdit::PlaylistChanged(id.to_owned())
        })
    }

    fn reorder_playlist(&self, id: &str, tracks: &[Arc<Track>]) -> Result<()> {
        self.edited(self.inner.reorder_playlist(id, tracks), |_| {
            LibraryEdit::PlaylistChanged(id.to_owned())
        })
    }

    fn delete_playlist(&self, id: &str) -> Result<()> {
        self.edited(self.inner.delete_playlist(id), |_| {
            LibraryEdit::PlaylistDeleted(id.to_owned())
        })
    }

    fn lyrics(&self, track: &Track) -> Result<Option<Lyrics>> {
        self.seen(self.inner.lyrics(track))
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
        self.seen(self.inner.report_playback(event))
    }

    fn save_play_queue(&self, queue: &SavedPlayQueue) -> Result<()> {
        self.seen(self.inner.save_play_queue(queue))
    }

    fn play_queue(&self) -> Result<Option<SavedPlayQueue>> {
        self.seen(self.inner.play_queue())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use parking_lot::Mutex;

    use super::*;
    use crate::provider::ErrorKind;
    use crate::session::fake::{FakeProvider, test_server};

    struct Rig {
        raw: Arc<FakeProvider>,
        provider: Arc<dyn MusicProvider>,
        unreachable: Arc<AtomicUsize>,
        edits: Arc<Mutex<Vec<(String, LibraryEdit)>>>,
    }

    fn rig() -> Rig {
        let raw = FakeProvider::new(test_server("srv1"));
        let unreachable = Arc::new(AtomicUsize::new(0));
        let edits = Arc::new(Mutex::new(Vec::new()));
        let (count, list) = (unreachable.clone(), edits.clone());
        let hooks = Hooks {
            unreachable: Box::new(move || {
                count.fetch_add(1, Ordering::SeqCst);
            }),
            library_changed: Box::new(move |change: LibraryChange| {
                let server = change.provider.server().id.clone();
                list.lock().push((server, change.edit));
            }),
        };
        Rig {
            provider: watch(raw.clone(), hooks),
            raw,
            unreachable,
            edits,
        }
    }

    fn fail(rig: &Rig, kind: ErrorKind, code: Option<i64>) {
        rig.raw.fail_requests(Some(ProviderError {
            code,
            ..ProviderError::new(kind, "test")
        }));
    }

    #[test]
    fn behaves_like_the_wrapped_provider() {
        let rig = rig();
        assert_eq!(rig.provider.server().id, "srv1");
        assert!(!rig.provider.is_offline());
        assert!(rig.provider.album("al1").is_ok());
        assert_eq!(
            rig.provider.cover_url(&"al1".to_owned(), Some(64)),
            "http://test.local/cover/al1?size=64"
        );
        let track = rig.provider.track("t1").unwrap();
        let source = rig.provider.stream_source(&track, StreamQuality::default());
        assert!(source.unwrap().url.contains("/stream/"));
        assert_eq!(rig.unreachable.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reports_network_and_timeout_errors_and_still_fails() {
        let rig = rig();
        fail(&rig, ErrorKind::Network, None);
        let error = rig.provider.album("al1").unwrap_err();
        assert_eq!(error.kind, ErrorKind::Network);
        fail(&rig, ErrorKind::Timeout, None);
        let error = rig.provider.artist("ar1").unwrap_err();
        assert_eq!(error.kind, ErrorKind::Timeout);
        assert_eq!(rig.unreachable.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn reports_a_proxy_in_front_of_a_stopped_server_but_no_error_of_the_server_itself() {
        let rig = rig();
        fail(&rig, ErrorKind::Server, Some(500));
        assert_eq!(rig.provider.artist("ar1").unwrap_err().code, Some(500));
        assert_eq!(rig.unreachable.load(Ordering::SeqCst), 0);
        fail(&rig, ErrorKind::Server, Some(502));
        assert_eq!(rig.provider.album("al1").unwrap_err().code, Some(502));
        assert_eq!(rig.unreachable.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn ignores_other_errors() {
        let rig = rig();
        let error = rig.provider.album("missing").unwrap_err();
        assert_eq!(error.kind, ErrorKind::NotFound);
        assert_eq!(rig.unreachable.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn reports_favorites_and_playlist_changes() {
        let rig = rig();
        let provider = &rig.provider;
        let ids = ["t2".to_owned()];
        provider
            .set_starred(StarrableKind::Track, "t1", true)
            .unwrap();
        provider.add_to_playlist("pl1", &ids).unwrap();
        provider.remove_from_playlist("pl1", &[0]).unwrap();
        provider
            .update_playlist("pl1", &PlaylistChanges::default())
            .unwrap();
        provider.reorder_playlist("pl1", &[]).unwrap();
        provider.delete_playlist("pl1").unwrap();

        let changed = || LibraryEdit::PlaylistChanged("pl1".into());
        let expected = [
            LibraryEdit::Starred {
                kind: StarrableKind::Track,
                id: "t1".into(),
                starred: true,
            },
            changed(),
            changed(),
            changed(),
            changed(),
            LibraryEdit::PlaylistDeleted("pl1".into()),
        ]
        .map(|edit| ("srv1".to_owned(), edit));
        assert_eq!(*rig.edits.lock(), expected);
    }

    #[test]
    fn reports_no_change_that_failed() {
        let rig = rig();
        fail(&rig, ErrorKind::Server, Some(500));
        assert!(rig.provider.add_to_playlist("pl1", &[]).is_err());
        assert!(rig.edits.lock().is_empty());
    }
}
