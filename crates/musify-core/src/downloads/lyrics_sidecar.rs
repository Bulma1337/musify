//! Saves the lyrics of a track next to its file once the download is finished, so that they are
//! there offline, and remembers which `.lrc` files are Musify's: only those are deleted with their
//! track. Finding and writing the file is `crate::lyrics::local`.
//!
//! One thread does this, a track after the other: downloading an album must not send a burst of
//! lookups to the server and LRCLIB.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::thread;

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;

use crate::lyrics::local::save_sidecar;
use crate::model::Track;
use crate::provider::MusicProvider;

use super::manager::Manager;
use super::paths;
use super::store;
use super::{Downloads, Shared};

/// Lyrics missed because Musify was closed first are looked up again for downloads this young. For
/// older ones nothing was found: asking at every start would only burden the servers.
const CATCH_UP_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone)]
struct Source {
    provider: Arc<dyn MusicProvider>,
    /// LRCLIB may be asked as well.
    online: bool,
}

struct Job {
    source: Source,
    track: Arc<Track>,
    audio: PathBuf,
}

#[derive(Default)]
pub(super) struct Sidecars {
    source: Mutex<Option<Source>>,
    /// Created with the thread at the first job; the thread ends when this is dropped.
    queue: Mutex<Option<Sender<Job>>>,
    /// Servers whose missed lyrics were looked up since the start.
    caught_up: Mutex<HashSet<String>>,
}

/// Records a lyrics file Musify wrote next to the download at `audio`.
pub(super) fn remember(manager: &Manager, audio: &Path, file: &Path) -> Result<(), String> {
    let Ok(relative) = file.strip_prefix(manager.dir()) else {
        return Ok(());
    };
    let relative = paths::to_db_path(relative);
    manager
        .db()
        .with(|c| store::add_lyrics_path(c, &relative))?;
    // Removed while the lookup ran: the removal did not know about the file yet.
    if !audio.is_file() {
        let _ = std::fs::remove_file(file);
        manager
            .db()
            .with(|c| store::delete_lyrics_path(c, &relative))?;
    }
    Ok(())
}

fn run(jobs: Receiver<Job>, shared: Weak<Shared>) {
    for job in jobs {
        let provider = job.source.provider.as_ref();
        match save_sidecar(provider, &job.track, &job.audio, job.source.online) {
            Ok(Some(file)) => {
                let Some(shared) = shared.upgrade() else {
                    return;
                };
                if let Err(e) = remember(&shared.manager, &job.audio, &file) {
                    log::warn!("cannot record a saved lyrics file: {e}");
                }
            }
            Ok(None) => {}
            Err(e) => log::info!("lyrics for a download not saved: {e}"),
        }
    }
}

impl Downloads {
    /// The connected server: lyrics are saved next to its tracks as their downloads finish.
    /// `online` also allows asking LRCLIB. `None` stops that.
    pub fn set_lyrics_source(&self, source: Option<(Arc<dyn MusicProvider>, bool)>) {
        *self.shared.sidecars.source.lock() =
            source.map(|(provider, online)| Source { provider, online });
    }

    /// Lyrics of recent downloads that were not saved before Musify was closed. Once per start.
    pub(super) fn save_missed_lyrics(&self, server_id: &str) {
        let mut caught_up = self.shared.sidecars.caught_up.lock();
        if !caught_up.insert(server_id.to_owned()) {
            return;
        }
        drop(caught_up);
        let young = chrono::Utc::now().timestamp_millis() - CATCH_UP_MS;
        for entry in self.done_entries(server_id) {
            if entry.added_at < young {
                continue;
            }
            // A track with a lyrics file is skipped by the thread.
            if let Some(path) = entry.path {
                self.save_lyrics_later(entry.track, path);
            }
        }
    }

    /// Called when a download finishes; returns at once.
    pub(super) fn save_lyrics_later(&self, track: Arc<Track>, audio: PathBuf) {
        let Some(source) = self.shared.sidecars.source.lock().clone() else {
            return;
        };
        if source.provider.server().id != track.server_id {
            return;
        }
        let mut queue = self.shared.sidecars.queue.lock();
        if queue.is_none() {
            let (tx, rx) = unbounded();
            let shared = Arc::downgrade(&self.shared);
            let spawned = thread::Builder::new()
                .name("musify-lyrics-files".into())
                .spawn(move || run(rx, shared));
            match spawned {
                Ok(_) => *queue = Some(tx),
                Err(e) => {
                    log::warn!("cannot save lyrics: {e}");
                    return;
                }
            }
        }
        if let Some(queue) = queue.as_ref() {
            let _ = queue.send(Job {
                source,
                track,
                audio,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::downloads::manager::DownloadUpdate;
    use crate::downloads::testing::{FakeProvider, Fixture};

    #[test]
    fn lyrics_are_saved_next_to_a_download_that_finishes_and_recorded() {
        let f = Fixture::new();
        f.seed_queued(1, true);
        f.downloads.load("srv1").unwrap();
        let provider = FakeProvider::new();
        provider.set_lyrics("la la la");
        f.downloads
            .set_lyrics_source(Some((Arc::new(provider), false)));

        let audio = f.downloads.dir().join("Test Server/x/t1.flac");
        std::fs::create_dir_all(audio.parent().unwrap()).unwrap();
        std::fs::write(&audio, "audio").unwrap();
        f.downloads.apply_updates(&[DownloadUpdate {
            server_id: "srv1".into(),
            track_id: "t1".into(),
            state: "done".into(),
            bytes_done: 5,
            bytes_total: Some(5),
            error: None,
            path: Some(audio.to_string_lossy().into_owned()),
            size_bytes: 5,
        }]);

        let recorded = || {
            f.downloads
                .shared
                .manager
                .db()
                .with(|c| store::is_lyrics_path(c, "Test Server/x/t1.lrc"))
                .unwrap()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !recorded() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(recorded());
        let saved = std::fs::read_to_string(audio.with_extension("lrc")).unwrap();
        assert!(saved.contains("la la la"), "{saved}");
    }

    #[test]
    fn lyrics_missed_before_the_app_was_closed_are_saved_after_connecting() {
        let f = Fixture::new();
        f.seed_done(1, true);
        let audio = f.downloads.dir().join("Test Server/x/t1.flac");
        std::fs::create_dir_all(audio.parent().unwrap()).unwrap();
        std::fs::write(&audio, "audio").unwrap();
        let provider = Arc::new(FakeProvider::new());
        provider.set_lyrics("la la la");
        f.downloads
            .set_lyrics_source(Some((provider.clone(), false)));

        f.downloads.on_connected(&*provider).unwrap();

        let file = audio.with_extension("lrc");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert!(std::fs::read_to_string(file).unwrap().contains("la la la"));
    }

    #[test]
    fn a_file_saved_for_a_download_that_is_gone_meanwhile_is_removed_again() {
        let f = Fixture::new();
        let manager = &f.downloads.shared.manager;
        let audio = f.downloads.dir().join("Test Server/x/t1.flac");
        let file = audio.with_extension("lrc");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "la").unwrap();

        remember(manager, &audio, &file).unwrap();

        assert!(!file.exists());
        assert!(
            !manager
                .db()
                .with(|c| store::is_lyrics_path(c, "Test Server/x/t1.lrc"))
                .unwrap()
        );
    }
}
