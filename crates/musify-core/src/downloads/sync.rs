//! Keeps downloaded playlists, albums and favorites in line with the server: after a change made in
//! the app (debounced), and once the server is connected.

use std::collections::HashMap;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;

use crate::provider::MusicProvider;

use super::collections::CollectionKind;
use super::specs::{CollectionSpec, fetch_collection_spec};
use super::{DownloadError, Downloads};

/// Changes often come in bursts (several tracks added one after the other).
const SYNC_DELAY: Duration = Duration::from_millis(1500);

type SyncKey = (String, CollectionKind, String);

/// The syncs waiting for their delay to pass.
#[derive(Default)]
pub(super) struct Syncs {
    state: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// Latest request per collection; an older one finds a different number and does nothing.
    latest: HashMap<SyncKey, u64>,
    next: u64,
    /// Counts the cancellations, to stop a running round over all collections.
    generation: u64,
}

impl Syncs {
    fn request(&self, key: &SyncKey) -> u64 {
        let mut state = self.state.lock();
        state.next += 1;
        let token = state.next;
        state.latest.insert(key.clone(), token);
        token
    }

    /// True once for the request that is still the latest of its collection.
    fn take(&self, key: &SyncKey, token: u64) -> bool {
        let mut state = self.state.lock();
        let current = state.latest.get(key) == Some(&token);
        if current {
            state.latest.remove(key);
        }
        current
    }

    fn cancel(&self) {
        let mut state = self.state.lock();
        state.latest.clear();
        state.generation += 1;
    }

    fn generation(&self) -> u64 {
        self.state.lock().generation
    }

    /// The collections a sync is waiting for.
    #[cfg(test)]
    pub(super) fn waiting(&self) -> Vec<(String, CollectionKind, String)> {
        self.state.lock().latest.keys().cloned().collect()
    }
}

impl Downloads {
    /// Re-reads one downloaded collection from the server and applies the changes. Blocks.
    pub fn sync_collection(
        &self,
        provider: &dyn MusicProvider,
        kind: CollectionKind,
        item_id: &str,
    ) -> Result<(), DownloadError> {
        let server_id = provider.server().id.clone();
        let Some(existing) = self.collection(&server_id, kind, item_id) else {
            return Ok(());
        };
        let spec = fetch_collection_spec(provider, kind, item_id)?;
        let spec = CollectionSpec {
            // The favorites keep their localized name.
            name: match kind {
                CollectionKind::Favorites => existing.name.clone(),
                CollectionKind::Album | CollectionKind::Playlist => spec.name,
            },
            ..spec
        };
        let same_tracks = existing
            .track_ids
            .iter()
            .map(String::as_str)
            .eq(spec.tracks.iter().map(|t| t.id.as_str()));
        let status = self.collection_status(&server_id, kind, item_id);
        if same_tracks
            && status.done == status.total
            && existing.name == spec.name
            && existing.snapshot == spec.snapshot
        {
            return Ok(());
        }
        let _op = self.shared.ops.lock();
        // Removed while the server was asked: stays removed.
        if self.collection(&server_id, kind, item_id).is_none() {
            return Ok(());
        }
        self.download_collection_locked(provider, &spec)
    }

    /// Syncs every downloaded collection of a server.
    pub fn sync_all(&self, provider: &dyn MusicProvider) -> Result<(), DownloadError> {
        let server_id = &provider.server().id;
        self.load(server_id)?;
        let generation = self.shared.syncs.generation();
        for collection in self.collections(server_id) {
            if self.shared.syncs.generation() != generation {
                break;
            }
            match self.sync_collection(provider, collection.kind, &collection.item_id) {
                Ok(()) => {}
                // The others would fail the same way.
                Err(DownloadError::Provider(e)) if e.is_unreachable() => break,
                Err(e) => log::warn!("syncing a download failed: {e}"),
            }
        }
        Ok(())
    }

    /// Syncs a collection shortly after it changed (a playlist was edited, a favorite toggled).
    /// Returns at once.
    pub fn schedule_sync(
        &self,
        provider: Arc<dyn MusicProvider>,
        kind: CollectionKind,
        item_id: &str,
    ) {
        let server_id = provider.server().id.clone();
        if self.collection(&server_id, kind, item_id).is_none() {
            return;
        }
        let key: SyncKey = (server_id, kind, item_id.to_owned());
        let token = self.shared.syncs.request(&key);
        let downloads = self.clone();
        let spawned = thread::Builder::new()
            .name("musify-download-sync".into())
            .spawn(move || {
                thread::sleep(SYNC_DELAY);
                if !downloads.shared.syncs.take(&key, token) {
                    return;
                }
                if let Err(e) = downloads.sync_collection(provider.as_ref(), key.1, &key.2) {
                    log::warn!("syncing a download failed: {e}");
                }
            });
        if let Err(e) = spawned {
            log::warn!("cannot start the download sync: {e}");
        }
    }

    /// Drops the syncs that are waiting (the server changes, or everything is removed).
    pub fn cancel_scheduled_syncs(&self) {
        self.shared.syncs.cancel();
    }

    /// To be called once a server is connected (also offline): shows its downloads, hands the
    /// unfinished ones back to the manager and syncs the collections. Blocks.
    pub fn on_connected(&self, provider: &dyn MusicProvider) -> Result<(), DownloadError> {
        self.cancel_scheduled_syncs();
        let generation = self.shared.syncs.generation();
        self.load(&provider.server().id)?;
        if provider.is_offline() {
            return Ok(());
        }
        if let Err(e) = self.resume_pending(provider) {
            log::warn!("resuming the downloads failed: {e}");
        }
        // Another server was connected meanwhile.
        if self.shared.syncs.generation() != generation {
            return Ok(());
        }
        self.sync_all(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::FAVORITES_ID;
    use crate::downloads::specs::{favorites_spec, playlist_spec};
    use crate::downloads::testing::{Fixture, playlist, tracks};
    use crate::provider::ErrorKind;

    /// The playlist is downloaded completely and was last synced long ago.
    fn downloaded_playlist() -> Fixture {
        let f = Fixture::new();
        for n in [1, 5, 7, 9] {
            f.seed_done(n, false);
        }
        let spec = playlist_spec(playlist());
        f.downloads.download_collection(&f.provider, &spec).unwrap();
        f.sql("UPDATE download_collections SET synced_at = 1");
        f.downloads.reload("srv1").unwrap();
        f
    }

    fn synced_at(f: &Fixture, kind: CollectionKind, item_id: &str) -> Option<i64> {
        f.downloads
            .collection("srv1", kind, item_id)
            .and_then(|c| c.synced_at)
    }

    #[test]
    fn an_unchanged_fully_downloaded_collection_is_not_written_again() {
        let f = downloaded_playlist();
        f.downloads
            .sync_collection(&f.provider, CollectionKind::Playlist, "pl1")
            .unwrap();
        assert_eq!(synced_at(&f, CollectionKind::Playlist, "pl1"), Some(1));
        assert!(f.waiting().is_empty());
    }

    #[test]
    fn a_changed_playlist_is_applied() {
        let f = downloaded_playlist();
        let mut changed = playlist();
        changed.tracks = tracks(&[5, 2]);
        f.provider.set_playlist(changed);
        f.downloads
            .sync_collection(&f.provider, CollectionKind::Playlist, "pl1")
            .unwrap();
        let collection = f
            .downloads
            .collection("srv1", CollectionKind::Playlist, "pl1")
            .unwrap();
        assert_eq!(collection.track_ids, ["t5", "t2"]);
        assert_ne!(collection.synced_at, Some(1));
        let queued: Vec<String> = f.waiting().into_iter().map(|j| j.track_id).collect();
        assert_eq!(queued, ["t2"]);
        // What dropped out and was not downloaded on its own is gone.
        assert!(f.downloads.entry("srv1", "t1").is_none());
        assert!(f.downloads.entry("srv1", "t5").is_some());
    }

    #[test]
    fn unfinished_tracks_make_a_sync_run_even_without_changes() {
        let f = downloaded_playlist();
        f.sql("UPDATE downloads SET state = 'failed' WHERE track_id = 't1'");
        f.downloads.reload("srv1").unwrap();
        f.downloads
            .sync_collection(&f.provider, CollectionKind::Playlist, "pl1")
            .unwrap();
        let queued: Vec<String> = f.waiting().into_iter().map(|j| j.track_id).collect();
        assert_eq!(queued, ["t1"]);
    }

    #[test]
    fn a_collection_that_is_not_downloaded_is_ignored() {
        let f = Fixture::new();
        f.downloads.load("srv1").unwrap();
        f.downloads
            .sync_collection(&f.provider, CollectionKind::Playlist, "pl1")
            .unwrap();
        assert!(f.downloads.collections("srv1").is_empty());
        assert!(f.provider.calls().is_empty());
    }

    #[test]
    fn the_favorites_are_synced_newest_first_and_keep_their_name() {
        let f = Fixture::new();
        let spec = favorites_spec(tracks(&[4]), "Favoriten", Some("tester"));
        f.downloads.download_collection(&f.provider, &spec).unwrap();
        f.provider.star(4, "2026-01-01T00:00:00Z");
        f.provider.star(8, "2026-02-01T00:00:00Z");
        f.downloads
            .sync_collection(&f.provider, CollectionKind::Favorites, FAVORITES_ID)
            .unwrap();
        let collection = f
            .downloads
            .collection("srv1", CollectionKind::Favorites, FAVORITES_ID)
            .unwrap();
        assert_eq!(collection.name, "Favoriten");
        assert_eq!(collection.track_ids, ["t8", "t4"]);
    }

    #[test]
    fn syncing_everything_stops_when_the_server_is_unreachable() {
        let f = downloaded_playlist();
        f.provider.fail("playlist", ErrorKind::Network, None);
        f.provider.fail("starred", ErrorKind::Network, None);
        f.downloads
            .download_collection(
                &f.provider,
                &favorites_spec(tracks(&[1]), "Favorites", None),
            )
            .unwrap();
        f.provider.clear_calls();
        f.downloads.sync_all(&f.provider).unwrap();
        assert_eq!(f.provider.calls().len(), 1);
    }

    #[test]
    fn only_the_latest_request_of_a_collection_runs() {
        let syncs = Syncs::default();
        let key: SyncKey = ("srv1".into(), CollectionKind::Playlist, "pl1".into());
        let first = syncs.request(&key);
        let second = syncs.request(&key);
        assert!(!syncs.take(&key, first));
        assert!(syncs.take(&key, second));
        let third = syncs.request(&key);
        let generation = syncs.generation();
        syncs.cancel();
        assert!(!syncs.take(&key, third));
        assert_ne!(syncs.generation(), generation);
    }
}
