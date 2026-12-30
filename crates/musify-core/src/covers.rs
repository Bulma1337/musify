//! Cover images from the server, kept on disk so that they are there at once after a restart.
//!
//! Entries are named by server id, cover id and size, never by an address: that one can carry the
//! login. The least recently used ones go when the cache has reached its size.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};

/// Room for a few thousand covers.
pub const DEFAULT_LIMIT: u64 = 256 << 20;
/// Asked for again after this time, for servers that keep a cover's id when the picture changes.
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How exact "last used" is: files are not touched on every use.
const TOUCH_AFTER: Duration = Duration::from_secs(24 * 60 * 60);
/// Each file starts with the time it was fetched (seconds since 1970, little endian).
const HEADER: usize = 8;

pub struct CoverCache {
    dir: PathBuf,
    limit: u64,
    /// Bytes on disk; counted when the first new file is written.
    used: Mutex<Option<u64>>,
}

struct Cached {
    bytes: Vec<u8>,
    fresh: bool,
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl CoverCache {
    pub fn new(dir: PathBuf, limit: u64) -> Self {
        Self {
            dir,
            limit,
            used: Mutex::new(None),
        }
    }

    /// The image called `key`, from the disk or from `fetch`. An old copy is replaced if `fetch` has
    /// a new one, and used otherwise. Blocks.
    pub fn load(&self, key: &str, fetch: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
        let path = self.path(key);
        let cached = read(&path);
        if let Some(cached) = &cached
            && cached.fresh
        {
            return cached.bytes.clone().into();
        }
        match fetch() {
            // Servers also answer with an error text and status 200.
            Some(bytes) if image::guess_format(&bytes).is_ok() => {
                if let Err(e) = self.store(&path, &bytes) {
                    log::warn!("a cover could not be saved: {e}");
                }
                Some(bytes)
            }
            _ => cached.map(|c| c.bytes),
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        let mut name = String::with_capacity(64);
        for byte in Sha256::digest(key.as_bytes()) {
            name.push_str(&format!("{byte:02x}"));
        }
        self.dir.join(&name[..2]).join(&name[2..40])
    }

    fn store(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Written beside and renamed, so that nobody reads half a picture.
        let part = path.with_extension(format!("part{:?}", std::thread::current().id()));
        let mut file = fs::File::create(&part)?;
        file.write_all(&seconds_now().to_le_bytes())?;
        file.write_all(bytes)?;
        drop(file);
        fs::rename(&part, path)?;
        let mut used = self.used.lock();
        let total = match *used {
            Some(before) => before + (HEADER + bytes.len()) as u64,
            None => self.files().iter().map(|f| f.size).sum(),
        };
        *used = Some(if total > self.limit {
            self.trim()
        } else {
            total
        });
        Ok(())
    }

    fn files(&self) -> Vec<CachedFile> {
        let folders = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        folders
            .filter_map(|folder| fs::read_dir(folder.path()).ok())
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                Some(CachedFile {
                    path: entry.path(),
                    size: meta.len(),
                    used: meta.modified().unwrap_or(UNIX_EPOCH),
                })
            })
            .collect()
    }

    /// Deletes the least recently used files down to four fifths of the limit; returns what is left.
    fn trim(&self) -> u64 {
        let mut files = self.files();
        files.sort_by_key(|f| f.used);
        let mut left: u64 = files.iter().map(|f| f.size).sum();
        for file in files {
            if left <= self.limit / 5 * 4 {
                break;
            }
            if fs::remove_file(&file.path).is_ok() {
                left -= file.size;
            }
        }
        left
    }
}

struct CachedFile {
    path: PathBuf,
    size: u64,
    used: SystemTime,
}

fn read(path: &Path) -> Option<Cached> {
    let mut bytes = fs::read(path).ok()?;
    let fetched = u64::from_le_bytes(bytes.get(..HEADER)?.try_into().ok()?);
    bytes.drain(..HEADER);
    let modified = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if modified.elapsed().is_ok_and(|age| age > TOUCH_AFTER)
        && let Ok(file) = fs::File::options().write(true).open(path)
    {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(Cached {
        bytes,
        fresh: seconds_now().saturating_sub(fetched) < FRESH.as_secs(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn png(size: usize) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.resize(size, 7);
        bytes
    }

    fn cache(limit: u64) -> (tempfile::TempDir, CoverCache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = CoverCache::new(dir.path().join("covers"), limit);
        (dir, cache)
    }

    #[test]
    fn asks_the_server_once() {
        let (_dir, cache) = cache(1 << 20);
        let asked = Cell::new(0);
        for _ in 0..3 {
            let bytes = cache.load("s1/al-1/320", || {
                asked.set(asked.get() + 1);
                Some(png(100))
            });
            assert_eq!(bytes, Some(png(100)));
        }
        assert_eq!(asked.get(), 1);
        assert_eq!(cache.load("s1/al-1/640", || None), None);
    }

    #[test]
    fn does_not_keep_error_answers() {
        let (_dir, cache) = cache(1 << 20);
        let error = || Some(b"<subsonic-response status=\"failed\"/>".to_vec());
        assert_eq!(cache.load("k", error), None);
        assert_eq!(cache.load("k", || Some(png(20))), Some(png(20)));
    }

    #[test]
    fn replaces_old_copies_and_keeps_them_while_the_server_is_away() {
        let (_dir, cache) = cache(1 << 20);
        cache.load("k", || Some(png(20)));
        let path = cache.path("k");
        let mut file = fs::read(&path).unwrap();
        file[..HEADER].copy_from_slice(&1u64.to_le_bytes());
        fs::write(&path, file).unwrap();
        assert_eq!(cache.load("k", || None), Some(png(20)));
        assert_eq!(cache.load("k", || Some(png(30))), Some(png(30)));
        assert_eq!(cache.load("k", || None), Some(png(30)));
    }

    #[test]
    fn stays_below_its_limit_and_drops_the_oldest_first() {
        let (_dir, cache) = cache(1000);
        for i in 0..20u64 {
            let key = format!("k{i}");
            cache.load(&key, || Some(png(92)));
            let used = UNIX_EPOCH + Duration::from_secs(1_000_000 + i);
            let file = fs::File::options()
                .write(true)
                .open(cache.path(&key))
                .unwrap();
            file.set_modified(used).unwrap();
        }
        let left: u64 = cache.files().iter().map(|f| f.size).sum();
        assert!(left <= 1000, "{left}");
        assert!(!cache.path("k0").exists());
        assert!(cache.path("k19").exists());
    }
}
