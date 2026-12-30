//! The local library preferences (pins and folders) per server, saved in `library.json`.
//!
//! Folders are local only and never sent to the server.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::model::LIKED_KEY;
use crate::persist::Persist;

const FILE: &str = "library.json";
const KEY: &str = "musify.library";
const VERSION: u32 = 1;

/// Longest folder name the rename field accepts.
pub const FOLDER_NAME_MAX: usize = 80;

/// What a server without saved preferences has.
static EMPTY: LibraryPrefs = LibraryPrefs {
    pinned: Vec::new(),
    folders: Vec::new(),
};

/// A user-made folder for playlists in the library sidebar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryFolder {
    pub id: String,
    pub name: String,
    /// Entry keys (`p:<playlistId>`) in the folder. Only playlists can be filed.
    pub entry_keys: Vec<String>,
    pub collapsed: bool,
}

/// Local library preferences of one server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LibraryPrefs {
    /// Entry keys (`p:<id>`, `al:<id>`, `ar:<id>`) in pin order. Favorites is always pinned.
    pub pinned: Vec<String>,
    /// In creation order.
    pub folders: Vec<LibraryFolder>,
}

impl LibraryPrefs {
    pub fn is_pinned(&self, key: &str) -> bool {
        key == LIKED_KEY || self.pinned.iter().any(|k| k == key)
    }

    /// The folder an entry is filed in (the first one, like the sidebar shows it).
    pub fn folder_of(&self, key: &str) -> Option<&LibraryFolder> {
        self.folders
            .iter()
            .find(|f| f.entry_keys.iter().any(|k| k == key))
    }
}

/// The preferences of every server, so switching servers never mixes entries up.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStore {
    pub by_server: BTreeMap<String, LibraryPrefs>,
}

impl LibraryStore {
    pub fn load(persist: &Persist) -> Self {
        // Only version 1 was ever written, so there is nothing to migrate.
        let Some((state, _)) = persist.read_state(FILE, KEY) else {
            return Self::default();
        };
        let Some(servers) = state.get("byServer").and_then(Value::as_object) else {
            return Self::default();
        };
        // Server by server: one damaged entry must not lose the folders of the others.
        let by_server = servers
            .iter()
            .filter_map(|(id, value)| match LibraryPrefs::deserialize(value) {
                Ok(prefs) => Some((id.clone(), prefs)),
                Err(e) => {
                    log::warn!("unreadable library preferences of a server: {e}");
                    None
                }
            })
            .collect();
        Self { by_server }
    }

    pub fn save(&self, persist: &Persist) {
        persist.write_state(FILE, KEY, self, VERSION);
    }

    /// The preferences of one server (empty while nothing is stored).
    pub fn prefs(&self, server_id: &str) -> &LibraryPrefs {
        self.by_server.get(server_id).unwrap_or(&EMPTY)
    }

    fn prefs_mut(&mut self, server_id: &str) -> &mut LibraryPrefs {
        self.by_server.entry(server_id.to_owned()).or_default()
    }

    fn folder_mut(&mut self, server_id: &str, folder_id: &str) -> Option<&mut LibraryFolder> {
        self.by_server
            .get_mut(server_id)?
            .folders
            .iter_mut()
            .find(|f| f.id == folder_id)
    }

    /// Pins or unpins an entry. Favorites is always pinned and stays so.
    pub fn toggle_pin(&mut self, server_id: &str, key: &str) {
        if key == LIKED_KEY {
            return;
        }
        let pinned = &mut self.prefs_mut(server_id).pinned;
        if pinned.iter().any(|k| k == key) {
            pinned.retain(|k| k != key);
        } else {
            pinned.push(key.to_owned());
        }
    }

    /// Creates an expanded, empty folder at the end of the list and returns its id.
    pub fn create_folder(&mut self, server_id: &str, name: &str) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        self.prefs_mut(server_id).folders.push(LibraryFolder {
            id: id.clone(),
            name: name.trim().to_owned(),
            entry_keys: Vec::new(),
            collapsed: false,
        });
        id
    }

    /// An empty name keeps the old one.
    pub fn rename_folder(&mut self, server_id: &str, folder_id: &str, name: &str) {
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        if let Some(folder) = self.folder_mut(server_id, folder_id) {
            folder.name = name.to_owned();
        }
    }

    /// Removes the folder; its playlists are back on the top level.
    pub fn delete_folder(&mut self, server_id: &str, folder_id: &str) {
        if let Some(prefs) = self.by_server.get_mut(server_id) {
            prefs.folders.retain(|f| f.id != folder_id);
        }
    }

    pub fn toggle_folder(&mut self, server_id: &str, folder_id: &str) {
        if let Some(folder) = self.folder_mut(server_id, folder_id) {
            folder.collapsed = !folder.collapsed;
        }
    }

    /// Files a playlist into a folder (`None` = back to the top level). Only `p:` keys can be filed.
    pub fn move_to_folder(&mut self, server_id: &str, key: &str, folder_id: Option<&str>) {
        if !super::dnd::can_file(key) {
            return;
        }
        let Some(prefs) = self.by_server.get_mut(server_id) else {
            return;
        };
        if let Some(id) = folder_id
            && !prefs.folders.iter().any(|f| f.id == id)
        {
            return;
        }
        for folder in &mut prefs.folders {
            folder.entry_keys.retain(|k| k != key);
            if folder_id == Some(folder.id.as_str()) {
                folder.entry_keys.push(key.to_owned());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(store: &LibraryStore) -> Vec<&str> {
        store
            .prefs("s1")
            .folders
            .iter()
            .map(|f| f.name.as_str())
            .collect()
    }

    fn keys(store: &LibraryStore) -> Vec<Vec<String>> {
        store
            .prefs("s1")
            .folders
            .iter()
            .map(|f| f.entry_keys.clone())
            .collect()
    }

    #[test]
    fn keeps_pins_in_pin_order_and_unpins_on_the_second_toggle() {
        let mut store = LibraryStore::default();
        store.toggle_pin("s1", "ar:2");
        store.toggle_pin("s1", "p:1");
        store.toggle_pin("s1", "al:3");
        assert_eq!(store.prefs("s1").pinned, ["ar:2", "p:1", "al:3"]);
        store.toggle_pin("s1", "p:1");
        assert_eq!(store.prefs("s1").pinned, ["ar:2", "al:3"]);
    }

    #[test]
    fn never_pins_or_unpins_favorites() {
        let mut store = LibraryStore::default();
        store.toggle_pin("s1", "liked");
        assert!(store.prefs("s1").pinned.is_empty());
        assert!(store.prefs("s1").is_pinned("liked"));
    }

    #[test]
    fn stores_preferences_per_server() {
        let mut store = LibraryStore::default();
        store.toggle_pin("s1", "p:1");
        assert!(!store.by_server.contains_key("s2"));
        assert_eq!(store.prefs("s2"), &LibraryPrefs::default());
    }

    #[test]
    fn creates_renames_and_deletes_folders() {
        let mut store = LibraryStore::default();
        let a = store.create_folder("s1", " Road ");
        let b = store.create_folder("s1", "Work");
        assert_ne!(a, b);
        assert_eq!(names(&store), ["Road", "Work"]);

        store.rename_folder("s1", &a, "Trips");
        store.rename_folder("s1", &b, "   ");
        assert_eq!(names(&store), ["Trips", "Work"]);

        store.move_to_folder("s1", "p:1", Some(&a));
        store.move_to_folder("s1", "p:2", Some(&a));
        assert_eq!(store.prefs("s1").folders[0].entry_keys, ["p:1", "p:2"]);

        store.delete_folder("s1", &a);
        assert_eq!(store.prefs("s1").folders.len(), 1);
        assert_eq!(store.prefs("s1").folders[0].id, b);
        // The playlists are in no folder any more.
        assert!(store.prefs("s1").folder_of("p:1").is_none());
    }

    #[test]
    fn files_an_entry_into_one_folder_at_a_time_and_only_accepts_playlists() {
        let mut store = LibraryStore::default();
        let a = store.create_folder("s1", "A");
        let b = store.create_folder("s1", "B");
        store.move_to_folder("s1", "p:1", Some(&a));
        store.move_to_folder("s1", "p:1", Some(&b));
        store.move_to_folder("s1", "al:9", Some(&a));
        store.move_to_folder("s1", "p:2", Some("missing"));
        assert_eq!(keys(&store), [vec![], vec!["p:1".to_owned()]]);
        store.move_to_folder("s1", "p:1", None);
        assert_eq!(keys(&store), [Vec::<String>::new(), Vec::new()]);
    }

    #[test]
    fn toggles_the_collapsed_state_of_a_folder() {
        let mut store = LibraryStore::default();
        let id = store.create_folder("s1", "A");
        assert!(!store.prefs("s1").folders[0].collapsed);
        store.toggle_folder("s1", &id);
        assert!(store.prefs("s1").folders[0].collapsed);
    }

    #[test]
    fn reads_what_musify_1_saved_and_writes_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let persist = Persist::new(dir.path().into());
        let saved = serde_json::json!({
            "byServer": {
                "s1": {
                    "pinned": ["p:1"],
                    "folders": [{ "id": "f", "name": "Trips", "entryKeys": ["p:1"], "collapsed": true }],
                },
                "broken": { "pinned": 5 },
            }
        });
        persist.write_state(FILE, KEY, &saved, VERSION);

        let store = LibraryStore::load(&persist);
        assert_eq!(store.prefs("s1").pinned, ["p:1"]);
        assert_eq!(store.prefs("s1").folders[0].entry_keys, ["p:1"]);
        assert!(store.prefs("s1").folders[0].collapsed);
        assert!(!store.by_server.contains_key("broken"));

        store.save(&persist);
        assert_eq!(LibraryStore::load(&persist), store);
        let (state, version) = persist.read_state(FILE, KEY).unwrap();
        assert_eq!(version, 1);
        assert_eq!(state["byServer"]["s1"]["folders"][0]["entryKeys"][0], "p:1");
    }
}
