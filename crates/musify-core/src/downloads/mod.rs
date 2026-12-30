//! Offline downloads: a queue with resume and retries, the file layout, the database bookkeeping
//! and [`Downloads`], the one object the app talks to.
//!
//! `Downloads` keeps the downloads of each server in memory, so the UI thread can ask about them
//! without waiting; everything that touches the database, the disk or a server blocks and belongs
//! on the I/O threads (`crate::io`). Changes are announced on the channels of [`Downloads::subscribe`].
//!
//! Stream URLs and headers (which carry credentials) come from the server adapter per job and live
//! in memory only. After a restart unfinished rows stay `queued`; [`Downloads::on_connected`] builds
//! their sources again.

mod actions;
mod catalog;
mod collections;
mod lyrics_sidecar;
pub mod manager;
mod offline_provider;
mod paths;
mod specs;
mod storage;
mod store;
mod sync;
mod transfer;

#[cfg(test)]
mod testing;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;

use crate::db::Db;
use crate::model::Track;
use crate::provider::ProviderError;
use crate::settings::QualityPreset;

pub use actions::{Removed, build_job};
pub use catalog::{CollectionEntry, DownloadEntry, DownloadState};
pub use collections::{
    CollectionKind, CollectionStatus, DownloadSummary, LibraryItem, format_bytes, library_item,
    percent, summarize,
};
pub use offline_provider::OfflineProvider;
pub use paths::TrackLayout;
pub use specs::{
    AlbumSnapshot, CollectionSnapshot, CollectionSpec, FAVORITES_ID, album_spec, favorites_spec,
    fetch_collection_spec, playlist_spec, sort_favorites,
};
pub use storage::MoveProgress;
pub use store::{CollectionInput, TrackKey};
pub use transfer::Source;

use catalog::{Applied, Catalog};
use manager::{DownloadUpdate, Manager, RetryPolicy};

/// Move progress is passed on at most this often (the final message always is).
const MOVE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DownloadError {
    /// The folder cannot be moved while downloads are running or waiting.
    #[error("busy")]
    Busy,
    /// Nothing can be changed while the folder is being moved.
    #[error("the downloads folder is being moved")]
    Moving,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// The manager and the database report plain texts.
impl From<String> for DownloadError {
    fn from(message: String) -> Self {
        match message.as_str() {
            "busy" => Self::Busy,
            "the downloads folder is being moved" => Self::Moving,
            _ => Self::Failed(message),
        }
    }
}

/// A small note that something changed; the new state is read from [`Downloads`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadEvent {
    /// State or progress of these tracks changed, or they are gone. About ten per second while
    /// downloading.
    Tracks {
        server_id: String,
        track_ids: Vec<String>,
    },
    /// The downloads of a server changed as a whole: loaded, or collections added or removed.
    Listing { server_id: String },
    /// Downloading was paused or continued.
    Paused(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageInfo {
    pub dir: PathBuf,
    /// Size of finished downloads plus partial files.
    pub downloads_bytes: u64,
    pub track_count: u64,
    pub busy: bool,
}

/// The downloads of the app. Cheap to clone; all clones are the same.
#[derive(Clone)]
pub struct Downloads {
    shared: Arc<Shared>,
}

struct Shared {
    manager: Manager,
    /// Server id → its downloads. Locked only to read or change memory.
    servers: Mutex<HashMap<String, Catalog>>,
    /// One change at a time: the listed state and the database change together. Held by I/O
    /// threads only.
    ops: Mutex<()>,
    /// Keeps the manager's updates out while a listing replaces the state they apply to.
    applying: Mutex<()>,
    listeners: Mutex<Vec<Sender<DownloadEvent>>>,
    /// Quality of new downloads (settings).
    quality: Mutex<QualityPreset>,
    syncs: sync::Syncs,
    sidecars: lyrics_sidecar::Sidecars,
}

impl Downloads {
    /// Opens the downloads in the folder the user chose, else in
    /// `%LOCALAPPDATA%\<identifier>\downloads`.
    pub fn open(db: Arc<Db>) -> Self {
        let default_dir = crate::paths::cache_dir().join("downloads");
        let dir = db
            .with(|c| store::get_setting(c, store::SETTING_DIR))
            .ok()
            .flatten()
            .filter(|d| !d.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or(default_dir);
        Self::with_manager(Manager::new(db, dir, RetryPolicy::default()))
    }

    fn with_manager(manager: Manager) -> Self {
        let shared = Arc::new(Shared {
            manager,
            servers: Mutex::default(),
            ops: Mutex::default(),
            applying: Mutex::default(),
            listeners: Mutex::default(),
            quality: Mutex::default(),
            syncs: sync::Syncs::default(),
            sidecars: lyrics_sidecar::Sidecars::default(),
        });
        // Weak: the manager is part of what its updates go to.
        let weak: Weak<Shared> = Arc::downgrade(&shared);
        shared
            .manager
            .set_sink(Arc::new(move |batch: Vec<DownloadUpdate>| {
                if let Some(shared) = weak.upgrade() {
                    Downloads { shared }.apply_updates(&batch);
                }
            }));
        Self { shared }
    }

    /// Every change from now on arrives on the returned channel.
    pub fn subscribe(&self) -> Receiver<DownloadEvent> {
        let (tx, rx) = unbounded();
        self.shared.listeners.lock().push(tx);
        rx
    }

    fn emit(&self, event: DownloadEvent) {
        self.shared
            .listeners
            .lock()
            .retain(|tx| tx.send(event.clone()).is_ok());
    }

    /// The quality new downloads are fetched in (the download quality of the settings).
    pub fn set_download_quality(&self, quality: QualityPreset) {
        *self.shared.quality.lock() = quality;
    }

    pub fn download_quality(&self) -> QualityPreset {
        *self.shared.quality.lock()
    }

    // --- Loading -----------------------------------------------------------------------------------

    pub fn is_loaded(&self, server_id: &str) -> bool {
        self.shared.servers.lock().contains_key(server_id)
    }

    /// Reads the downloads of a server from the database, once. Blocks.
    pub fn load(&self, server_id: &str) -> Result<(), DownloadError> {
        if self.is_loaded(server_id) {
            return Ok(());
        }
        let _op = self.shared.ops.lock();
        self.load_locked(server_id, false)
    }

    /// Reads them again. Blocks.
    pub fn reload(&self, server_id: &str) -> Result<(), DownloadError> {
        let _op = self.shared.ops.lock();
        self.load_locked(server_id, true)
    }

    /// `load` for callers that hold `ops`.
    fn load_locked(&self, server_id: &str, force: bool) -> Result<(), DownloadError> {
        if !force && self.is_loaded(server_id) {
            return Ok(());
        }
        let mut finished = Vec::new();
        {
            let _applying = self.shared.applying.lock();
            let listing = self.shared.manager.list(server_id).map_err(|e| {
                log::error!("could not load the downloads: {e}");
                DownloadError::from(e)
            })?;
            let catalog = Catalog::from_listing(listing);
            let mut servers = self.shared.servers.lock();
            if let Some(before) = servers.get(server_id) {
                // Downloads that finished since the last look; their updates would find them done.
                for entry in catalog.done_entries() {
                    let running = before
                        .get(&entry.track.id)
                        .is_some_and(|e| e.state != DownloadState::Done);
                    if running && let Some(path) = &entry.path {
                        finished.push((Arc::clone(&entry.track), path.clone()));
                    }
                }
            }
            servers.insert(server_id.to_owned(), catalog);
        }
        self.emit(DownloadEvent::Listing {
            server_id: server_id.to_owned(),
        });
        for (track, path) in finished {
            self.save_lyrics_later(track, path);
        }
        Ok(())
    }

    fn reload_loaded(&self) {
        let servers: Vec<String> = self.shared.servers.lock().keys().cloned().collect();
        for server_id in servers {
            // A failure is logged by `load_locked`; the old listing stays.
            let _ = self.load_locked(&server_id, true);
        }
    }

    // --- Updates -----------------------------------------------------------------------------------

    fn apply_updates(&self, batch: &[DownloadUpdate]) {
        let mut changed: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut finished: Vec<(Arc<Track>, PathBuf)> = Vec::new();
        {
            let _applying = self.shared.applying.lock();
            let mut servers = self.shared.servers.lock();
            for update in batch {
                let Some(catalog) = servers.get_mut(&update.server_id) else {
                    continue;
                };
                match catalog.apply(update) {
                    Applied::Ignored => continue,
                    Applied::Changed => {}
                    Applied::Finished(track, path) => finished.push((track, path)),
                }
                changed
                    .entry(&update.server_id)
                    .or_default()
                    .push(update.track_id.clone());
            }
        }
        for (server_id, track_ids) in changed {
            self.emit(DownloadEvent::Tracks {
                server_id: server_id.to_owned(),
                track_ids,
            });
        }
        for (track, path) in finished {
            self.save_lyrics_later(track, path);
        }
    }

    /// Changes the listed state of a loaded server.
    fn edit<T>(&self, server_id: &str, f: impl FnOnce(&mut Catalog) -> T) -> Option<T> {
        self.shared.servers.lock().get_mut(server_id).map(f)
    }

    /// Reads the listed state of a loaded server.
    fn look<T>(&self, server_id: &str, f: impl FnOnce(&Catalog) -> T) -> Option<T> {
        self.shared.servers.lock().get(server_id).map(f)
    }

    // --- Questions (from memory, safe on the UI thread) ---------------------------------------------

    /// Path of the finished file of a track, or `None` when it is not downloaded (or the downloads
    /// of its server are not loaded). Never touches the disk.
    pub fn local_path(&self, server_id: &str, track_id: &str) -> Option<PathBuf> {
        self.look(server_id, |c| {
            c.get(track_id)
                .filter(|e| e.state == DownloadState::Done)
                .and_then(|e| e.path.clone())
        })?
    }

    pub fn state_of(&self, server_id: &str, track_id: &str) -> Option<DownloadState> {
        self.look(server_id, |c| c.get(track_id).map(|e| e.state))?
    }

    pub fn entry(&self, server_id: &str, track_id: &str) -> Option<DownloadEntry> {
        self.look(server_id, |c| c.get(track_id).cloned())?
    }

    /// All downloads of a server in the order they were added.
    pub fn entries(&self, server_id: &str) -> Vec<DownloadEntry> {
        self.look(server_id, |c| c.entries().into_iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Finished downloads of a server, oldest first.
    pub fn done_entries(&self, server_id: &str) -> Vec<DownloadEntry> {
        self.look(server_id, |c| {
            c.done_entries().into_iter().cloned().collect()
        })
        .unwrap_or_default()
    }

    /// Downloaded albums, playlists and favorites of a server.
    pub fn collections(&self, server_id: &str) -> Vec<CollectionEntry> {
        self.read_collections(server_id, <[_]>::to_vec)
    }

    /// Like `collections`, without copying them. `read` must be short and not call this object.
    pub fn read_collections<T: Default>(
        &self,
        server_id: &str,
        read: impl FnOnce(&[CollectionEntry]) -> T,
    ) -> T {
        self.look(server_id, |c| read(c.collections()))
            .unwrap_or_default()
    }

    pub fn collection(
        &self,
        server_id: &str,
        kind: CollectionKind,
        item_id: &str,
    ) -> Option<CollectionEntry> {
        self.look(server_id, |c| c.collection(kind, item_id).cloned())?
    }

    pub fn collection_status(
        &self,
        server_id: &str,
        kind: CollectionKind,
        item_id: &str,
    ) -> CollectionStatus {
        self.look(server_id, |c| {
            collections::collection_status(c, kind, item_id)
        })
        .unwrap_or_default()
    }

    pub fn summary(&self, server_id: &str) -> DownloadSummary {
        self.look(server_id, |c| summarize(c.entries()))
            .unwrap_or_default()
    }

    /// The downloads folder.
    pub fn dir(&self) -> PathBuf {
        self.shared.manager.dir()
    }

    /// True while any download is queued or running.
    pub fn is_busy(&self) -> bool {
        self.shared.manager.is_busy()
    }

    // --- Pausing -----------------------------------------------------------------------------------

    /// Starts no further downloads until [`Self::resume`]; those running finish.
    pub fn pause(&self) {
        self.shared.manager.set_paused(true);
        self.emit(DownloadEvent::Paused(true));
    }

    pub fn resume(&self) {
        self.shared.manager.set_paused(false);
        self.emit(DownloadEvent::Paused(false));
    }

    pub fn is_paused(&self) -> bool {
        self.shared.manager.is_paused()
    }

    // --- Storage -----------------------------------------------------------------------------------

    /// Sizes of the downloads of all servers. Blocks.
    pub fn storage_info(&self) -> Result<StorageInfo, DownloadError> {
        let (done_bytes, track_count) = self
            .shared
            .manager
            .db()
            .with(|c| Ok((store::downloaded_bytes(c)?, store::count_done(c)?)))?;
        let dir = self.dir();
        let partial = storage::dir_size(&dir.join(paths::PARTIAL_DIR));
        Ok(StorageInfo {
            downloads_bytes: done_bytes + partial,
            track_count,
            busy: self.is_busy(),
            dir,
        })
    }

    /// Moves the downloads folder. Blocks until it is done; `progress` is called on this thread.
    pub fn move_folder(
        &self,
        new_dir: &Path,
        progress: &mut dyn FnMut(MoveProgress),
    ) -> Result<(), DownloadError> {
        if new_dir == self.dir() {
            return Ok(());
        }
        let mut last: Option<Instant> = None;
        self.shared.manager.move_folder(new_dir, &mut |step| {
            if step.done || last.is_none_or(|t| t.elapsed() >= MOVE_PROGRESS_INTERVAL) {
                last = Some(Instant::now());
                progress(step);
            }
        })?;
        // The files are somewhere else now: read their paths again.
        let _op = self.shared.ops.lock();
        self.reload_loaded();
        Ok(())
    }

    /// The cover saved with downloaded tracks, if there is one. Blocks.
    pub fn cover_path(&self, server_id: &str, cover_ref: &str) -> Option<PathBuf> {
        let stored = self
            .shared
            .manager
            .db()
            .with(|c| store::get_cover_path(c, server_id, cover_ref))
            .ok()
            .flatten()?;
        paths::from_db_path(&self.dir(), &stored).filter(|p| p.is_file())
    }
}
