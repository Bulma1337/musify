//! Small JSON files with app state: settings, server list, queue, library folders. Never secrets.
//!
//! The files and keys are the ones Musify 1.x wrote (tauri-plugin-store: one JSON object per file in
//! the app data folder), so an update keeps everything. Stores that went through zustand's `persist`
//! hold a JSON *string* with `{"state": …, "version": n}`; `read_state`/`write_state` handle those.
//!
//! Writes are collected and saved by a background thread, atomically (temp file, then rename).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Changes within this time are written together.
const SAVE_DELAY: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub struct Persist {
    inner: Arc<Inner>,
}

struct Inner {
    dir: PathBuf,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    files: HashMap<String, Map<String, Value>>,
    dirty: BTreeMap<String, ()>,
    closed: bool,
}

impl Persist {
    /// `dir` is the app data folder (`crate::paths::data_dir`).
    pub fn new(dir: PathBuf) -> Self {
        let inner = Arc::new(Inner {
            dir,
            state: Mutex::default(),
            wake: Condvar::new(),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("musify-persist".into())
            .spawn(move || {
                while let Some(inner) = weak.upgrade() {
                    let mut state = inner.state.lock();
                    if state.closed {
                        return;
                    }
                    if state.dirty.is_empty() {
                        // Wakes up now and then to notice that the store is gone.
                        inner.wake.wait_for(&mut state, Duration::from_secs(5));
                        continue;
                    }
                    drop(state);
                    std::thread::sleep(SAVE_DELAY);
                    inner.flush();
                }
            })
            .expect("spawn persist thread");
        Self { inner }
    }

    pub fn dir(&self) -> &Path {
        &self.inner.dir
    }

    /// The value of `key`; `None` when missing, null or of another shape.
    pub fn read<T: DeserializeOwned>(&self, file: &str, key: &str) -> Option<T> {
        let mut state = self.inner.state.lock();
        let values = self.inner.file(&mut state, file);
        let mut value = values.get(key).cloned();
        if value.is_none() && key.contains("musify.") {
            // Saved before the rename (Navify → Musify).
            value = values.get(&key.replace("musify.", "navify.")).cloned();
        }
        let value = value.filter(|v| !v.is_null())?;
        serde_json::from_value(value)
            .map_err(|e| log::warn!("unreadable {key} in {file}: {e}"))
            .ok()
    }

    pub fn write<T: Serialize>(&self, file: &str, key: &str, value: &T) {
        let value = match serde_json::to_value(value) {
            Ok(value) => value,
            Err(e) => return log::error!("cannot save {key} in {file}: {e}"),
        };
        let mut state = self.inner.state.lock();
        let values = self.inner.file(&mut state, file);
        if values.get(key) == Some(&value) {
            return;
        }
        values.insert(key.to_owned(), value);
        state.dirty.insert(file.to_owned(), ());
        self.inner.wake.notify_one();
    }

    /// State saved by zustand's `persist`, with its version, before any migration.
    pub fn read_state(&self, file: &str, key: &str) -> Option<(Value, u32)> {
        let raw: String = self.read(file, key)?;
        let mut envelope: Map<String, Value> = serde_json::from_str(&raw)
            .map_err(|e| log::warn!("unreadable {key} in {file}: {e}"))
            .ok()?;
        let version = envelope.get("version").and_then(Value::as_u64).unwrap_or(0);
        Some((envelope.remove("state")?, version as u32))
    }

    pub fn write_state<T: Serialize>(&self, file: &str, key: &str, state: &T, version: u32) {
        match serde_json::to_string(&serde_json::json!({ "state": state, "version": version })) {
            Ok(raw) => self.write(file, key, &raw),
            Err(e) => log::error!("cannot save {key} in {file}: {e}"),
        }
    }

    /// Saves everything now (before the app closes).
    pub fn flush(&self) {
        self.inner.flush();
    }
}

impl Inner {
    fn file<'a>(&self, state: &'a mut State, file: &str) -> &'a mut Map<String, Value> {
        state.files.entry(file.to_owned()).or_insert_with(|| {
            let path = self.dir.join(file);
            match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                    log::error!("{} is damaged: {e}", path.display());
                    // Kept for a look by hand; the next save writes a new file.
                    let _ = fs::copy(&path, path.with_extension("json.damaged"));
                    Map::new()
                }),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Map::new(),
                Err(e) => {
                    log::error!("cannot read {}: {e}", path.display());
                    Map::new()
                }
            }
        })
    }

    fn flush(&self) {
        // The files are written while the lock is held: two flushes must not overtake each other.
        let mut state = self.state.lock();
        let dirty = std::mem::take(&mut state.dirty);
        for (file, ()) in dirty {
            let values = &state.files[&file];
            if let Err(e) = write_atomically(&self.dir.join(&file), values) {
                log::error!("cannot save {file}: {e}");
                state.dirty.insert(file, ());
            }
        }
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.state.lock().closed = true;
        self.flush();
    }
}

fn write_atomically(path: &Path, values: &Map<String, Value>) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(&serde_json::to_vec(values)?)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Persist::new(dir.path().into());
        store.write("servers.json", "activeServerId", &"a");
        store.write_state(
            "settings.json",
            "musify.settings",
            &serde_json::json!({"x": 1}),
            4,
        );
        store.flush();
        let store = Persist::new(dir.path().into());
        assert_eq!(
            store
                .read::<String>("servers.json", "activeServerId")
                .as_deref(),
            Some("a")
        );
        assert_eq!(
            store.read_state("settings.json", "musify.settings"),
            Some((serde_json::json!({"x": 1}), 4))
        );
        assert_eq!(store.read::<String>("servers.json", "missing"), None);
    }

    #[test]
    fn reads_what_musify_1_saved() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("player.json"),
            r#"{"navify.player":"{\"state\":{\"volume\":0.4},\"version\":1}","activeServerId":null}"#,
        )
        .unwrap();
        let store = Persist::new(dir.path().into());
        let (state, version) = store.read_state("player.json", "musify.player").unwrap();
        assert_eq!((state["volume"].as_f64(), version), (Some(0.4), 1));
        assert_eq!(store.read::<String>("player.json", "activeServerId"), None);
    }

    #[test]
    fn a_damaged_file_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("library.json"), "{ nope").unwrap();
        let store = Persist::new(dir.path().into());
        assert_eq!(store.read::<Value>("library.json", "musify.library"), None);
        store.write("library.json", "a", &1);
        store.flush();
        assert_eq!(
            fs::read_to_string(dir.path().join("library.json.damaged")).unwrap(),
            "{ nope"
        );
    }
}
