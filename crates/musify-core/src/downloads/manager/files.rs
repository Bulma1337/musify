//! What the manager does to files: putting a finished download into place with its cover, deleting
//! a download with what belongs to it, and moving the downloads folder (also finishing a move that a
//! quit interrupted). Only files Musify wrote are ever moved or deleted.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, MutexGuard};

use serde::{Deserialize, Serialize};

use super::{CoverJob, DownloadUpdate, Inner, Job, Phase, lock};
use crate::downloads::paths::{self, PARTIAL_DIR};
use crate::downloads::storage::{self, MoveProgress};
use crate::downloads::store::{self, STATE_DONE, TrackKey};
use crate::downloads::transfer;

const COVER_LIMIT: u64 = 15 * 1024 * 1024;

/// A folder move in progress, stored so that a quit in the middle can be finished at the next start.
#[derive(Serialize, Deserialize)]
struct PendingMove {
    to: String,
    /// What is being moved, as database paths.
    files: Vec<String>,
}

impl Inner {
    /// Musify's own files below `base`, as relative paths: downloads and their lyrics, the covers and
    /// lyrics it saved, partial files, and `recorded` (files of an interrupted move, which may have
    /// left `base` already). Everything else in the folder belongs to the user.
    fn owned_files(&self, base: &Path, recorded: &[String]) -> Result<Vec<PathBuf>, String> {
        let (rows, covers, lyrics) = self.db.with(|c| {
            Ok((
                store::all_tracks(c)?,
                store::all_cover_paths(c)?,
                store::all_lyrics_paths(c)?,
            ))
        })?;
        let recorded: HashSet<&str> = recorded.iter().map(String::as_str).collect();
        let mut stored: BTreeSet<String> = covers.into_iter().chain(lyrics).collect();
        stored.extend(recorded.iter().map(|p| p.to_string()));
        for path in rows.into_iter().filter_map(|r| r.path) {
            // The lyrics next to a download go where it goes, whoever wrote them.
            stored.insert(paths::lyrics_db_path(&path));
            stored.insert(path);
        }
        if let Ok(entries) = fs::read_dir(base.join(PARTIAL_DIR)) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str()
                    && paths::is_part_file_name(name)
                {
                    stored.insert(format!("{PARTIAL_DIR}/{name}"));
                }
            }
        }
        Ok(stored
            .iter()
            .filter(|p| {
                recorded.contains(p.as_str())
                    || paths::from_db_path(base, p).is_some_and(|f| f.is_file())
            })
            .filter_map(|p| paths::from_db_path(Path::new(""), p))
            .collect())
    }

    /// Moves the folder and remembers it. The move is on record while it runs; `resume` finishes one
    /// from such a record.
    pub(super) fn move_to(
        &self,
        new_dir: &Path,
        resume: bool,
        recorded: &[String],
        progress: &mut dyn FnMut(MoveProgress),
    ) -> Result<(), String> {
        let old = self.dir();
        let files = self.owned_files(&old, recorded)?;
        let record = serde_json::to_string(&PendingMove {
            to: new_dir.to_string_lossy().into_owned(),
            files: files.iter().map(|f| paths::to_db_path(f)).collect(),
        })
        .map_err(|e| e.to_string())?;
        self.db
            .with(|c| store::set_setting(c, store::SETTING_MOVE, &record))?;
        let moved = storage::move_files(&old, new_dir, &files, resume, progress);
        if moved.is_ok() {
            // Gone only when empty.
            let _ = fs::remove_dir(old.join(PARTIAL_DIR));
            // In memory first: the files are there, even if the database cannot note it now (the
            // record of the move then stays and the next start notes it).
            *self.dir.write().unwrap_or_else(|e| e.into_inner()) = new_dir.to_path_buf();
            self.db
                .with(|c| store::set_setting(c, store::SETTING_DIR, &new_dir.to_string_lossy()))?;
        }
        // Only a move that left files on both sides has to be finished later.
        if !moved.as_ref().is_err_and(|e| e.split) {
            self.db
                .with(|c| store::delete_setting(c, store::SETTING_MOVE))?;
        }
        moved.map_err(|e| e.message)
    }

    /// Finishes the folder move that a quit interrupted.
    pub(super) fn resume_move(&self, record: &str) {
        let forget = || {
            let _ = self
                .db
                .with(|c| store::delete_setting(c, store::SETTING_MOVE));
        };
        match serde_json::from_str::<PendingMove>(record) {
            Ok(pending) => {
                let (old, new) = (self.dir(), PathBuf::from(&pending.to));
                if old == new {
                    forget();
                } else if old.is_dir() {
                    // Without the old folder (e.g. an unplugged drive) it is tried again next time.
                    match self.move_to(&new, true, &pending.files, &mut |_| {}) {
                        Ok(()) => self.report_paths(),
                        Err(e) => log::warn!("cannot finish moving the downloads folder: {e}"),
                    }
                }
            }
            Err(e) => {
                log::warn!("unreadable record of a folder move: {e}");
                forget();
            }
        }
        let mut queue: MutexGuard<'_, super::Queue> = lock(&self.queue);
        queue.moving = false;
        queue.recovering = false;
        drop(queue);
        self.recovered.notify_all();
    }

    /// Tells the listener where the finished files are now; it may have listed them before.
    fn report_paths(&self) {
        let Ok(rows) = self.db.with(|c| store::all_tracks(c)) else {
            return;
        };
        let dir = self.dir();
        for row in rows.iter().filter(|r| r.state == STATE_DONE) {
            let Some(path) = row
                .path
                .as_deref()
                .and_then(|p| paths::from_db_path(&dir, p))
            else {
                continue;
            };
            let key = TrackKey::new(&row.server_id, &row.track_id);
            let size = row.size_bytes.max(0) as u64;
            let mut update = DownloadUpdate::new(&key, STATE_DONE);
            update.bytes_done = size;
            update.bytes_total = Some(size);
            update.size_bytes = size;
            update.path = Some(path.to_string_lossy().into_owned());
            self.reporter.push(&key, update);
        }
    }

    /// Moves the finished partial file into the library layout and records it.
    pub(super) fn finish(&self, job: &Job, part: &Path, fetched: &transfer::Fetched) {
        let req = &job.req;
        let key = &job.key;
        let mut phase = lock(&job.phase);
        if *phase != Phase::Running {
            return self.discard_part(job, part);
        }
        *phase = Phase::Finalizing;

        let ext = transfer::extension_for(req.container.as_deref(), fetched)
            .unwrap_or_else(|| "bin".to_string());
        let dir = self.dir();
        let relative = paths::relative_track_path(&req.layout, &ext, &dir);
        let placed = {
            let _guard = lock(&self.finalize_lock);
            let target = paths::unique_path(&dir.join(&relative), |p| p.exists());
            let result = target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| fs::rename(part, &target))
                .map(|()| target.clone());
            result.map_err(|e| format!("cannot save the file: {e}"))
        };
        let target = match placed {
            Ok(target) => target,
            Err(message) => {
                *phase = Phase::Finished;
                drop(phase);
                return self.fail(job, message);
            }
        };
        let relative = target
            .strip_prefix(&dir)
            .map(paths::to_db_path)
            .unwrap_or_else(|_| paths::to_db_path(&relative));
        let stored = self
            .db
            .with(|c| store::mark_done(c, key, &relative, fetched.bytes, &ext));
        *phase = Phase::Finished;
        drop(phase);
        if let Err(message) = stored {
            return self.fail(job, message);
        }
        let mut update = DownloadUpdate::new(key, STATE_DONE);
        update.bytes_done = fetched.bytes;
        update.bytes_total = Some(fetched.bytes);
        update.size_bytes = fetched.bytes;
        update.path = Some(target.to_string_lossy().into_owned());
        self.reporter.push(key, update);

        if let Some(cover) = &req.cover
            && let Some(album_dir) = target.parent()
        {
            self.ensure_cover(&req.server_id, cover, &dir, album_dir);
        }
    }

    /// Saves the album cover once per album folder. Failures are not worth failing a track for.
    fn ensure_cover(&self, server_id: &str, cover: &CoverJob, base: &Path, album_dir: &Path) {
        let _guard = lock(&self.cover_lock);
        let known = self
            .db
            .with(|c| store::get_cover_path(c, server_id, &cover.cover_ref))
            .ok()
            .flatten();
        if let Some(rel) = known
            && paths::from_db_path(base, &rel).is_some_and(|p| p.is_file())
        {
            return;
        }
        let relative_of = |file: &Path| file.strip_prefix(base).map(paths::to_db_path).ok();
        // Another cover reference of the same album already put an image here.
        for ext in ["jpg", "png", "webp"] {
            let existing = album_dir.join(format!("cover.{ext}"));
            if existing.is_file() {
                // Only an image Musify saved is recorded: the records say which files it may move
                // and delete, so a cover of the user's stays out of them.
                let ours = relative_of(&existing).and_then(|rel| {
                    let saved = self.db.with(|c| store::all_cover_paths(c)).ok()?;
                    saved
                        .into_iter()
                        .find(|p| p.to_lowercase() == rel.to_lowercase())
                });
                if let Some(rel) = ours {
                    let _ = self
                        .db
                        .with(|c| store::set_cover_path(c, server_id, &cover.cover_ref, &rel));
                }
                return;
            }
        }
        let Ok(client) = self.client(cover.source.allow_insecure_tls) else {
            return;
        };
        let (bytes, content_type) = match transfer::fetch_small(&client, &cover.source, COVER_LIMIT)
        {
            Ok(v) => v,
            Err(e) => {
                log::info!("cover download failed: {}", e.message());
                return;
            }
        };
        let ext = image_extension(&bytes, content_type.as_deref());
        let target = album_dir.join(format!("cover.{ext}"));
        let tmp = album_dir.join("cover.tmp");
        let written = fs::write(&tmp, &bytes).and_then(|()| fs::rename(&tmp, &target));
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            log::info!("cannot save the cover: {e}");
            return;
        }
        if let Some(rel) = relative_of(&target) {
            let _ = self
                .db
                .with(|c| store::set_cover_path(c, server_id, &cover.cover_ref, &rel));
        }
    }

    /// Cancels a running or queued job (if any) and deletes the track's files and row.
    pub(super) fn remove_track(&self, key: &TrackKey) -> Result<(), String> {
        let job = lock(&self.queue).jobs.get(key).cloned();
        let mut quality = None;
        if let Some(job) = job {
            quality = Some(job.req.quality.clone());
            // Blocks while the worker finalizes this job, then sees `Finished` and does nothing.
            let mut phase = lock(&job.phase);
            match *phase {
                Phase::Queued | Phase::Running => {
                    job.cancel.store(true, Ordering::Relaxed);
                    *phase = Phase::Cancelled;
                    let mut queue = lock(&self.queue);
                    queue.pending.retain(|j| !Arc::ptr_eq(j, &job));
                    if queue.jobs.get(key).is_some_and(|j| Arc::ptr_eq(j, &job)) {
                        queue.jobs.remove(key);
                    }
                }
                Phase::Finalizing | Phase::Finished | Phase::Cancelled => {}
            }
        }
        let row = self.db.with(|c| store::get_track(c, key))?;
        let dir = self.dir();
        if let Some(row) = &row {
            quality = Some(row.quality.clone());
            if let Some(stored) = row.path.as_deref()
                && let Some(path) = paths::from_db_path(&dir, stored)
            {
                match fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => log::warn!("cannot delete a downloaded file: {e}"),
                }
                self.remove_lyrics(key, &dir, stored)?;
                if let Some(parent) = path.parent() {
                    self.prune(parent);
                }
            }
        }
        if let Some(quality) = quality {
            let part = dir.join(PARTIAL_DIR).join(paths::part_file_name(
                &key.server_id,
                &key.track_id,
                &quality,
            ));
            transfer::remove_part(&part);
        }
        self.db.with(|c| store::delete_track(c, key))?;
        self.reporter.push(key, DownloadUpdate::new(key, "removed"));
        Ok(())
    }

    /// Deletes the lyrics Musify saved for a downloaded file, unless another download shares them.
    /// A `.lrc` that is not on record is the user's and stays.
    fn remove_lyrics(&self, key: &TrackKey, dir: &Path, stored: &str) -> Result<(), String> {
        let sidecar = paths::lyrics_db_path(stored);
        if !self.db.with(|c| store::is_lyrics_path(c, &sidecar))? {
            return Ok(());
        }
        // `<folder>/<name>.`: what the other files with this name start with.
        let stem = sidecar.trim_end_matches("lrc");
        let others = self
            .db
            .with(|c| store::other_paths_starting_with(c, key, stem))?;
        if others.iter().any(|p| paths::lyrics_db_path(p) == sidecar) {
            return Ok(());
        }
        if let Some(file) = paths::from_db_path(dir, &sidecar) {
            let _ = fs::remove_file(file);
        }
        self.db.with(|c| store::delete_lyrics_path(c, &sidecar))
    }

    /// Removes `dir` and its parents up to the downloads folder when nothing but Musify's cover
    /// images is left.
    pub(super) fn prune(&self, start: &Path) {
        let base = self.dir();
        let covers = self
            .db
            .with(|c| store::all_cover_paths(c))
            .unwrap_or_default();
        // A saved (or half-saved) cover; anything else keeps the folder, also other `cover.*` files.
        let ours = |p: &Path| {
            p.file_name().is_some_and(|n| n == "cover.tmp")
                || p.strip_prefix(&base)
                    .is_ok_and(|rel| covers.contains(&paths::to_db_path(rel)))
        };
        let mut current = start.to_path_buf();
        while current != base && current.starts_with(&base) {
            let Ok(entries) = fs::read_dir(&current) else {
                break;
            };
            let names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
            if !names.iter().all(|p| ours(p)) {
                break;
            }
            for cover in &names {
                if let Ok(rel) = cover.strip_prefix(&base) {
                    let rel = paths::to_db_path(rel);
                    let _ = self.db.with(|c| store::delete_covers_at(c, &rel));
                }
                let _ = fs::remove_file(cover);
            }
            if fs::remove_dir(&current).is_err() {
                break;
            }
            let Some(parent) = current.parent() else {
                break;
            };
            current = parent.to_path_buf();
        }
    }
}

/// `jpg`, `png` or `webp` from the image bytes (magic numbers), else from the MIME type.
fn image_extension(bytes: &[u8], content_type: Option<&str>) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png"
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "webp"
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        "jpg"
    } else {
        match content_type.unwrap_or("") {
            t if t.starts_with("image/png") => "png",
            t if t.starts_with("image/webp") => "webp",
            _ => "jpg",
        }
    }
}
