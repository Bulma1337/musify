//! The download manager: a queue of jobs worked off by a few threads, with resume, retries,
//! cancellation, pausing, throttled progress events and the bookkeeping in the database. What it
//! does to the files around a download (covers, lyrics, removing, moving) is in `files`.
//!
//! Threads: `PARALLEL` workers (blocking HTTP) plus one ticker that flushes progress updates ten
//! times per second. Nothing here runs on the UI thread or in the audio engine.
//!
//! Lock order: a job's `phase` → `queue`. The `queue` lock is never held while taking a `phase`.

mod files;

#[cfg(test)]
use std::collections::HashSet;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock, Weak};
use std::thread;
use std::time::{Duration, Instant};

use musify_audio::source::{BlockingClient, build_http_client};
use serde::{Deserialize, Serialize};

use super::paths::{self, PARTIAL_DIR, TrackLayout};
use super::storage::MoveProgress;
use super::store::{
    self, CollectionInput, CollectionRow, QueuedTrack, STATE_DONE, STATE_DOWNLOADING, STATE_FAILED,
    STATE_QUEUED, TrackKey, TrackRow,
};
use super::transfer::{self, Source, TransferError};
use crate::db::Db;

/// Simultaneous downloads.
pub const PARALLEL: usize = 3;
/// Progress updates are sent in batches at this interval (≈ 10 per second overall).
const FLUSH_INTERVAL: Duration = Duration::from_millis(100);

/// State of one download as sent to the listener. `removed` means the row is gone.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadUpdate {
    pub server_id: String,
    pub track_id: String,
    /// queued | downloading | done | failed | removed
    pub state: String,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub error: Option<String>,
    /// Absolute path of the finished file.
    pub path: Option<String>,
    pub size_bytes: u64,
}

impl DownloadUpdate {
    fn new(key: &TrackKey, state: &str) -> Self {
        Self {
            server_id: key.server_id.clone(),
            track_id: key.track_id.clone(),
            state: state.to_string(),
            bytes_done: 0,
            bytes_total: None,
            error: None,
            path: None,
            size_bytes: 0,
        }
    }
}

pub type Sink = Arc<dyn Fn(Vec<DownloadUpdate>) + Send + Sync>;

/// Cover image to save next to an album's tracks.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverJob {
    pub cover_ref: String,
    pub source: Source,
}

/// One track to download. Source URL and headers live in memory only.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueJob {
    pub server_id: String,
    pub track_id: String,
    /// Quality preset name ("original", "high", …); part of the partial file's identity.
    pub quality: String,
    /// Track snapshot (JSON) stored for offline browsing.
    pub track_json: String,
    #[serde(default)]
    pub individual: bool,
    pub source: Source,
    #[serde(default)]
    pub layout: TrackLayout,
    /// Container/format the server is expected to send ("flac", "opus", …); decides the file
    /// extension.
    pub container: Option<String>,
    pub cover: Option<CoverJob>,
}

impl EnqueueJob {
    fn key(&self) -> TrackKey {
        TrackKey::new(&self.server_id, &self.track_id)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(20),
        }
    }
}

impl RetryPolicy {
    /// Delay before attempt `attempt + 1` (attempt counts from 1): 1 s, 2 s, 4 s …
    pub fn delay(&self, attempt: u32) -> Duration {
        let factor = 1u32 << attempt.saturating_sub(1).min(16);
        (self.base_delay * factor).min(self.max_delay)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Running,
    Finalizing,
    Finished,
    Cancelled,
}

struct Job {
    key: TrackKey,
    req: EnqueueJob,
    phase: Mutex<Phase>,
    cancel: AtomicBool,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Arc<Job>>,
    jobs: HashMap<TrackKey, Arc<Job>>,
    shutdown: bool,
    /// No further download is started; the running ones finish.
    paused: bool,
    moving: bool,
    /// A move that a quit interrupted is being finished; file operations wait for it.
    recovering: bool,
}

#[derive(Default)]
struct Reporter {
    pending: Mutex<HashMap<TrackKey, DownloadUpdate>>,
    sink: Mutex<Option<Sink>>,
    /// Held while a batch is handed over, so that batches arrive in order.
    delivering: Mutex<()>,
}

impl Reporter {
    fn push(&self, key: &TrackKey, update: DownloadUpdate) {
        lock(&self.pending).insert(key.clone(), update);
    }

    fn flush(&self) {
        let _in_order = lock(&self.delivering);
        let batch: Vec<DownloadUpdate> = {
            let mut pending = lock(&self.pending);
            if pending.is_empty() {
                return;
            }
            pending.drain().map(|(_, u)| u).collect()
        };
        let sink = lock(&self.sink).clone();
        if let Some(sink) = sink {
            sink(batch);
        }
    }
}

/// Recovers a poisoned mutex: the data (queues, maps) stays consistent across a panicking worker.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Inner {
    db: Arc<Db>,
    dir: RwLock<PathBuf>,
    queue: Mutex<Queue>,
    cond: Condvar,
    /// Signalled when an interrupted folder move is over (`cond` wakes workers only).
    recovered: Condvar,
    reporter: Reporter,
    retry: RetryPolicy,
    clients: Mutex<[Option<BlockingClient>; 2]>,
    /// Serializes choosing a free file name and moving the file there.
    finalize_lock: Mutex<()>,
    /// Serializes saving cover images (several tracks of one album finish at about the same time).
    cover_lock: Mutex<()>,
}

pub struct Manager {
    inner: Arc<Inner>,
}

impl Manager {
    /// Creates the manager and starts its threads. Rows left `downloading` by a crash are queued again
    /// (their sources are handed over once the server is connected).
    pub fn new(db: Arc<Db>, dir: PathBuf, retry: RetryPolicy) -> Self {
        if let Err(e) = db.with(|c| store::reset_interrupted(c)) {
            log::warn!("cannot reset interrupted downloads: {e}");
        }
        let pending_move = db
            .with(|c| store::get_setting(c, store::SETTING_MOVE))
            .ok()
            .flatten();
        let inner = Arc::new(Inner {
            db,
            dir: RwLock::new(dir),
            queue: Mutex::new(Queue {
                moving: pending_move.is_some(),
                recovering: pending_move.is_some(),
                ..Queue::default()
            }),
            cond: Condvar::new(),
            recovered: Condvar::new(),
            reporter: Reporter::default(),
            retry,
            clients: Mutex::new([None, None]),
            finalize_lock: Mutex::new(()),
            cover_lock: Mutex::new(()),
        });
        for n in 0..PARALLEL {
            let inner = Arc::clone(&inner);
            thread::Builder::new()
                .name(format!("musify-download-{n}"))
                .spawn(move || inner.worker())
                .expect("spawn download worker");
        }
        let weak = Arc::downgrade(&inner);
        thread::Builder::new()
            .name("musify-download-events".into())
            .spawn(move || ticker(weak))
            .expect("spawn download event ticker");
        if let Some(record) = pending_move {
            let inner = Arc::clone(&inner);
            thread::Builder::new()
                .name("musify-download-move".into())
                .spawn(move || inner.resume_move(&record))
                .expect("spawn download folder move");
        }
        Self { inner }
    }

    pub fn set_sink(&self, sink: Sink) {
        *lock(&self.inner.reporter.sink) = Some(sink);
    }

    /// Delivers what is pending now, so that a removal has arrived before the caller goes on.
    pub fn flush(&self) {
        self.inner.reporter.flush();
    }

    pub fn dir(&self) -> PathBuf {
        self.inner.dir()
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.inner.db
    }

    /// Stops or continues starting downloads. Those already running are not interrupted.
    pub fn set_paused(&self, paused: bool) {
        lock(&self.inner.queue).paused = paused;
        self.inner.cond.notify_all();
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.inner.queue).paused
    }

    /// Queues tracks. Tracks that are already downloaded (and still on disk) or already queued are
    /// left alone; a failed or interrupted one is started again.
    pub fn enqueue(&self, jobs: Vec<EnqueueJob>) -> Result<(), String> {
        let inner = &self.inner;
        drop(inner.settled_queue());
        let dir = inner.dir();
        for req in jobs {
            let key = req.key();
            let existing = inner.db.with(|c| store::get_track(c, &key))?;
            if let Some(row) = &existing
                && row.state == STATE_DONE
                && row
                    .path
                    .as_deref()
                    .and_then(|p| paths::from_db_path(&dir, p))
                    .is_some_and(|p| p.is_file())
            {
                if req.individual && !row.individual {
                    inner.db.with(|c| store::set_individual(c, &key, true))?;
                }
                continue;
            }
            let mut queue = lock(&inner.queue);
            if queue.moving {
                return Err("the downloads folder is being moved".into());
            }
            if queue.jobs.contains_key(&key) {
                drop(queue);
                if req.individual {
                    inner.db.with(|c| store::set_individual(c, &key, true))?;
                }
                continue;
            }
            inner.db.with(|c| {
                store::upsert_queued(
                    c,
                    &QueuedTrack {
                        key: &key,
                        quality: &req.quality,
                        container: req.container.as_deref(),
                        track_json: &req.track_json,
                        individual: req.individual,
                    },
                )
            })?;
            let job = Arc::new(Job {
                key: key.clone(),
                req,
                phase: Mutex::new(Phase::Queued),
                cancel: AtomicBool::new(false),
            });
            queue.jobs.insert(key.clone(), Arc::clone(&job));
            queue.pending.push_back(job);
            drop(queue);
            inner
                .reporter
                .push(&key, DownloadUpdate::new(&key, STATE_QUEUED));
            inner.cond.notify_one();
        }
        Ok(())
    }

    /// Stops the given downloads and deletes their files and rows.
    pub fn remove_tracks(&self, keys: &[TrackKey]) -> Result<(), String> {
        if self.inner.settled_queue().moving {
            return Err("the downloads folder is being moved".into());
        }
        for key in keys {
            self.inner.remove_track(key)?;
        }
        Ok(())
    }

    /// Drops the individual flag of a track and deletes it unless a collection still lists it.
    /// Returns true when the track was removed.
    pub fn remove_individual(&self, key: &TrackKey) -> Result<bool, String> {
        self.inner
            .db
            .with(|c| store::set_individual(c, key, false))?;
        let kept = self.inner.db.with(|c| store::in_any_collection(c, key))?;
        if kept {
            return Ok(false);
        }
        self.remove_tracks(std::slice::from_ref(key))?;
        Ok(true)
    }

    /// Registers (or updates) a collection, queues its tracks and deletes tracks that no collection
    /// lists any more.
    pub fn set_collection(
        &self,
        collection: CollectionInput,
        jobs: Vec<EnqueueJob>,
    ) -> Result<(), String> {
        let server_id = collection.server_id.clone();
        self.inner
            .db
            .with(|c| store::upsert_collection(c, &collection))?;
        self.enqueue(jobs)?;
        self.collect_garbage(&server_id)
    }

    pub fn remove_collection(
        &self,
        server_id: &str,
        kind: &str,
        item_id: &str,
    ) -> Result<(), String> {
        self.inner
            .db
            .with(|c| store::delete_collection(c, server_id, kind, item_id))?;
        self.collect_garbage(server_id)
    }

    /// Deletes tracks that are in no collection and were not downloaded individually.
    pub fn collect_garbage(&self, server_id: &str) -> Result<(), String> {
        let orphans = self
            .inner
            .db
            .with(|c| store::orphaned_tracks(c, server_id))?;
        let keys: Vec<TrackKey> = orphans
            .iter()
            .map(|r| TrackKey::new(&r.server_id, &r.track_id))
            .collect();
        self.remove_tracks(&keys)
    }

    /// Deletes every download and collection of every server.
    pub fn remove_all(&self) -> Result<(), String> {
        let inner = &self.inner;
        if inner.settled_queue().moving {
            return Err("the downloads folder is being moved".into());
        }
        let rows = inner.db.with(|c| store::all_tracks(c))?;
        for row in &rows {
            inner.remove_track(&TrackKey::new(&row.server_id, &row.track_id))?;
        }
        // Collections, and what was saved next to the tracks: covers and any lyrics left over.
        let covers = inner.db.with(|c| store::all_cover_paths(c))?;
        let lyrics = inner.db.with(|c| store::all_lyrics_paths(c))?;
        let dir = inner.dir();
        let saved: Vec<PathBuf> = covers
            .iter()
            .chain(&lyrics)
            .filter_map(|rel| paths::from_db_path(&dir, rel))
            .collect();
        for path in &saved {
            let _ = fs::remove_file(path);
        }
        for parent in saved.iter().filter_map(|p| p.parent()) {
            inner.prune(parent);
        }
        inner.db.with(|c| {
            c.execute_batch(
                "DELETE FROM download_collections; DELETE FROM download_covers;
                 DELETE FROM download_lyrics;",
            )
        })?;
        // Partial files by name: whatever else is in that folder is not ours.
        let partial = dir.join(PARTIAL_DIR);
        if let Ok(entries) = fs::read_dir(&partial) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(paths::is_part_file_name)
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
            let _ = fs::remove_dir(&partial);
        }
        Ok(())
    }

    /// Everything needed to show the downloads of one server.
    pub fn list(&self, server_id: &str) -> Result<Listing, String> {
        let dir = self.dir();
        let (tracks, collections) = self.inner.db.with(|c| {
            Ok((
                store::list_tracks(c, server_id)?,
                store::list_collections(c, server_id)?,
            ))
        })?;
        let tracks = tracks
            .into_iter()
            .map(|row| ListedTrack {
                absolute_path: row
                    .path
                    .as_deref()
                    .and_then(|p| paths::from_db_path(&dir, p))
                    .map(|p| p.to_string_lossy().into_owned()),
                row,
            })
            .collect();
        Ok(Listing {
            dir: dir.to_string_lossy().into_owned(),
            tracks,
            collections,
        })
    }

    /// Moves the downloads folder, with Musify's files, to `new_dir`. Fails while downloads are
    /// running or waiting. Other files in the old folder stay where they are.
    pub fn move_folder(
        &self,
        new_dir: &Path,
        progress: &mut dyn FnMut(MoveProgress),
    ) -> Result<(), String> {
        let inner = &self.inner;
        {
            let mut queue = inner.settled_queue();
            if queue.moving || !queue.jobs.is_empty() {
                return Err("busy".into());
            }
            queue.moving = true;
        }
        let result = inner.move_to(new_dir, false, &[], progress);
        lock(&inner.queue).moving = false;
        result
    }

    /// True while any download is queued or running.
    pub fn is_busy(&self) -> bool {
        !lock(&self.inner.queue).jobs.is_empty()
    }

    /// The jobs still waiting for a worker, in order.
    #[cfg(test)]
    pub fn waiting_jobs(&self) -> Vec<EnqueueJob> {
        lock(&self.inner.queue)
            .pending
            .iter()
            .map(|j| j.req.clone())
            .collect()
    }

    /// Makes the manager refuse changes as it does during a folder move.
    #[cfg(test)]
    pub fn hold_as_moving(&self, moving: bool) {
        lock(&self.inner.queue).moving = moving;
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        {
            let mut queue = lock(&self.inner.queue);
            queue.shutdown = true;
            for job in queue.jobs.values() {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.inner.cond.notify_all();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListedTrack {
    #[serde(flatten)]
    pub row: TrackRow,
    pub absolute_path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    pub dir: String,
    pub tracks: Vec<ListedTrack>,
    pub collections: Vec<CollectionRow>,
}

fn ticker(inner: Weak<Inner>) {
    loop {
        thread::sleep(FLUSH_INTERVAL);
        let Some(inner) = inner.upgrade() else { return };
        if lock(&inner.queue).shutdown {
            inner.reporter.flush();
            return;
        }
        inner.reporter.flush();
    }
}

impl Inner {
    fn dir(&self) -> PathBuf {
        self.dir.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn client(&self, insecure: bool) -> Result<BlockingClient, String> {
        let mut clients = lock(&self.clients);
        let slot = &mut clients[usize::from(insecure)];
        if let Some(client) = slot {
            return Ok(client.clone());
        }
        let client = build_http_client(insecure).map_err(|e| e.to_string())?;
        *slot = Some(client.clone());
        Ok(client)
    }

    fn worker(self: Arc<Self>) {
        loop {
            let job = {
                let mut queue = lock(&self.queue);
                loop {
                    if queue.shutdown {
                        return;
                    }
                    if !queue.paused
                        && let Some(job) = queue.pending.pop_front()
                    {
                        break job;
                    }
                    queue = self.cond.wait(queue).unwrap_or_else(|e| e.into_inner());
                }
            };
            {
                let mut phase = lock(&job.phase);
                if *phase != Phase::Queued {
                    continue;
                }
                *phase = Phase::Running;
            }
            self.run_job(&job);
            let mut queue = lock(&self.queue);
            if queue
                .jobs
                .get(&job.key)
                .is_some_and(|j| Arc::ptr_eq(j, &job))
            {
                queue.jobs.remove(&job.key);
            }
        }
    }

    fn report_state(&self, key: &TrackKey, state: &str, error: Option<String>) {
        let mut update = DownloadUpdate::new(key, state);
        update.error = error;
        self.reporter.push(key, update);
    }

    fn set_row_state(&self, key: &TrackKey, state: &str, error: Option<&str>) {
        if let Err(e) = self.db.with(|c| store::set_state(c, key, state, error)) {
            log::warn!("cannot update the download state: {e}");
        }
    }

    /// The queue, once a folder move that a quit had interrupted is finished.
    fn settled_queue(&self) -> MutexGuard<'_, Queue> {
        let mut queue = lock(&self.queue);
        while queue.recovering {
            queue = self
                .recovered
                .wait(queue)
                .unwrap_or_else(|e| e.into_inner());
        }
        queue
    }

    /// Deletes the partial file of a job that is over, unless a newer download of the same track and
    /// quality writes to it by now.
    fn discard_part(&self, job: &Job, part: &Path) {
        // Held while deleting, so that no new job can start in between.
        let queue = lock(&self.queue);
        // Quitting cancels every job; the partial files stay so that they resume next time.
        if queue.shutdown {
            return;
        }
        let reused = queue.jobs.get(&job.key).is_some_and(|j| {
            !std::ptr::eq(Arc::as_ptr(j), job) && j.req.quality == job.req.quality
        });
        if !reused {
            transfer::remove_part(part);
        }
    }

    fn part_path(&self, req: &EnqueueJob) -> PathBuf {
        self.dir().join(PARTIAL_DIR).join(paths::part_file_name(
            &req.server_id,
            &req.track_id,
            &req.quality,
        ))
    }

    fn run_job(&self, job: &Job) {
        let key = &job.key;
        let req = &job.req;
        self.set_row_state(key, STATE_DOWNLOADING, None);
        self.report_state(key, STATE_DOWNLOADING, None);

        let part = self.part_path(req);
        if let Some(parent) = part.parent()
            && let Err(e) = fs::create_dir_all(parent)
        {
            return self.fail(job, format!("cannot create the downloads folder: {e}"));
        }
        let client = match self.client(req.source.allow_insecure_tls) {
            Ok(c) => c,
            Err(e) => return self.fail(job, e),
        };

        let mut attempt = 1;
        let mut last_report = Instant::now() - FLUSH_INTERVAL;
        let fetched = loop {
            let result = transfer::fetch_to_part(
                &client,
                &req.source,
                &part,
                &job.cancel,
                &mut |done, total| {
                    // The reporter coalesces; skip most calls to keep the mutex quiet.
                    if last_report.elapsed() < Duration::from_millis(40) && total != Some(done) {
                        return;
                    }
                    last_report = Instant::now();
                    let mut update = DownloadUpdate::new(key, STATE_DOWNLOADING);
                    update.bytes_done = done;
                    update.bytes_total = total;
                    self.reporter.push(key, update);
                },
            );
            match result {
                Ok(fetched) => break fetched,
                // A cancelled request may also end in an error, long after the job is gone.
                Err(e) if e == TransferError::Cancelled || job.cancel.load(Ordering::Relaxed) => {
                    return self.discard_part(job, &part);
                }
                Err(e) if e.retryable() && attempt < self.retry.max_attempts => {
                    if !self.sleep_unless_cancelled(job, self.retry.delay(attempt)) {
                        return self.discard_part(job, &part);
                    }
                    attempt += 1;
                }
                Err(e) => {
                    // A damaged partial file would only fail again: start over next time.
                    if matches!(
                        e,
                        TransferError::Http(_) | TransferError::Server(_) | TransferError::Io(_)
                    ) {
                        self.discard_part(job, &part);
                    }
                    return self.fail(job, e.message());
                }
            }
        };
        self.finish(job, &part, &fetched);
    }

    /// Waits `delay`; false if the job was cancelled meanwhile.
    fn sleep_unless_cancelled(&self, job: &Job, delay: Duration) -> bool {
        let end = Instant::now() + delay;
        while Instant::now() < end {
            if job.cancel.load(Ordering::Relaxed) {
                return false;
            }
            thread::sleep(
                Duration::from_millis(20).min(end.saturating_duration_since(Instant::now())),
            );
        }
        !job.cancel.load(Ordering::Relaxed)
    }

    fn fail(&self, job: &Job, message: String) {
        // A cancelled job's row is being deleted; don't resurrect it as "failed".
        if job.cancel.load(Ordering::Relaxed) {
            return;
        }
        log::warn!("download of track {} failed: {message}", job.key.track_id);
        self.set_row_state(&job.key, STATE_FAILED, Some(&message));
        self.report_state(&job.key, STATE_FAILED, Some(message));
    }
}

/// Paths (relative, `/`-separated) of all files below `dir`, for diagnostics and tests.
#[cfg(test)]
pub fn files_below(dir: &Path) -> HashSet<String> {
    fn walk(base: &Path, dir: &Path, out: &mut HashSet<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.insert(paths::to_db_path(rel));
            }
        }
    }
    let mut out = HashSet::new();
    walk(dir, dir, &mut out);
    out
}
