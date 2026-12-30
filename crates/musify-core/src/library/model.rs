//! The entries of the library sidebar and how they are ordered into rows.

use std::collections::HashMap;

use super::store::{LibraryFolder, LibraryPrefs};
use crate::model::CoverRef;

/// The key of the Favorites entry.
pub const LIKED_KEY: &str = "liked";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EntryKind {
    Liked,
    Playlist,
    Album,
    Artist,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryEntry {
    /// `liked`, `p:<id>`, `al:<id>` or `ar:<id>`; also the key used by pins and folders.
    pub key: String,
    pub kind: EntryKind,
    /// None for Favorites.
    pub id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub cover: Option<CoverRef>,
    /// Route of the page this entry opens, e.g. "/playlist/<id>".
    pub to: String,
    /// For sorting by "recently added".
    pub date: Option<String>,
    pub creator: Option<String>,
    /// Read-only playlists (smart or server-owned) cannot receive tracks.
    pub read_only: bool,
}

impl LibraryEntry {
    pub fn playlist_key(id: &str) -> String {
        format!("p:{id}")
    }

    pub fn album_key(id: &str) -> String {
        format!("al:{id}")
    }

    pub fn artist_key(id: &str) -> String {
        format!("ar:{id}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryRow {
    Entry {
        entry: LibraryEntry,
        /// 1 inside a folder.
        depth: u8,
        pinned: bool,
        folder_id: Option<String>,
    },
    Folder {
        folder: LibraryFolder,
        /// Members that exist, whether or not the folder is open.
        count: usize,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMode {
    /// Filtering or searching; matching entries only, pinned ones first.
    Flat,
    /// Favorites, pinned top-level entries, folders with their children, everything else.
    Tree,
    /// Collapsed sidebar; pinned entries first (also those in folders), then folders as icons
    /// (children only while expanded), then the rest.
    Rail,
}

/// Orders already filtered and sorted entries into sidebar rows. Pins win over the sort order; stale
/// keys in the preferences (deleted playlists) are ignored.
pub fn build_rows(
    entries: &[LibraryEntry],
    prefs: &LibraryPrefs,
    mode: RowMode,
) -> Vec<LibraryRow> {
    let by_key: HashMap<&str, &LibraryEntry> =
        entries.iter().map(|e| (e.key.as_str(), e)).collect();
    let pin_order: HashMap<&str, usize> = prefs
        .pinned
        .iter()
        .enumerate()
        .map(|(i, key)| (key.as_str(), i))
        .collect();
    let mut folder_of: HashMap<&str, &str> = HashMap::new();
    if mode != RowMode::Flat {
        for folder in &prefs.folders {
            for key in &folder.entry_keys {
                folder_of.entry(key.as_str()).or_insert(folder.id.as_str());
            }
        }
    }

    let entry_row = |entry: &LibraryEntry, depth: u8, folder_id: Option<&str>| LibraryRow::Entry {
        entry: entry.clone(),
        depth,
        pinned: entry.key == LIKED_KEY || pin_order.contains_key(entry.key.as_str()),
        folder_id: folder_id.map(str::to_owned),
    };

    let mut rows = Vec::with_capacity(entries.len() + prefs.folders.len());
    if let Some(liked) = by_key.get(LIKED_KEY) {
        rows.push(entry_row(liked, 0, None));
    }

    let pinned = prefs
        .pinned
        .iter()
        .filter_map(|key| by_key.get(key.as_str()))
        .filter(|e| e.kind != EntryKind::Liked);
    for entry in pinned {
        let folder = folder_of.get(entry.key.as_str()).copied();
        // In the tree, pinned playlists that live in a folder stay inside it.
        if mode == RowMode::Tree && folder.is_some() {
            continue;
        }
        rows.push(entry_row(entry, 0, folder));
    }

    if mode != RowMode::Flat {
        for folder in &prefs.folders {
            let members: Vec<&LibraryEntry> = entries
                .iter()
                .filter(|e| {
                    e.kind != EntryKind::Liked
                        && folder_of.get(e.key.as_str()) == Some(&folder.id.as_str())
                })
                .collect();
            rows.push(LibraryRow::Folder {
                folder: folder.clone(),
                count: members.len(),
            });
            if folder.collapsed {
                continue;
            }
            let (mut pinned, rest): (Vec<&LibraryEntry>, Vec<&LibraryEntry>) = members
                .into_iter()
                .partition(|e| pin_order.contains_key(e.key.as_str()));
            // The rail already lists pinned entries at the top.
            if mode == RowMode::Rail {
                pinned.clear();
            }
            pinned.sort_by_key(|e| pin_order.get(e.key.as_str()).copied());
            for entry in pinned.into_iter().chain(rest) {
                rows.push(entry_row(entry, 1, Some(folder.id.as_str())));
            }
        }
    }

    for entry in entries {
        let key = entry.key.as_str();
        if entry.kind == EntryKind::Liked
            || pin_order.contains_key(key)
            || folder_of.contains_key(key)
        {
            continue;
        }
        rows.push(entry_row(entry, 0, None));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, kind: EntryKind) -> LibraryEntry {
        LibraryEntry {
            key: key.to_owned(),
            kind,
            id: None,
            title: key.to_owned(),
            subtitle: String::new(),
            cover: None,
            to: format!("/{key}"),
            date: None,
            creator: None,
            read_only: false,
        }
    }

    fn entries() -> Vec<LibraryEntry> {
        vec![
            entry("liked", EntryKind::Liked),
            entry("p:1", EntryKind::Playlist),
            entry("p:2", EntryKind::Playlist),
            entry("p:3", EntryKind::Playlist),
            entry("al:1", EntryKind::Album),
            entry("ar:1", EntryKind::Artist),
        ]
    }

    fn folder(id: &str, name: &str, keys: &[&str], collapsed: bool) -> LibraryFolder {
        LibraryFolder {
            id: id.to_owned(),
            name: name.to_owned(),
            entry_keys: keys.iter().map(|k| (*k).to_owned()).collect(),
            collapsed,
        }
    }

    fn prefs(pinned: &[&str], folders: Vec<LibraryFolder>) -> LibraryPrefs {
        LibraryPrefs {
            pinned: pinned.iter().map(|k| (*k).to_owned()).collect(),
            folders,
        }
    }

    fn label(rows: &[LibraryRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                LibraryRow::Folder { folder, count } => format!("[{} {count}]", folder.name),
                LibraryRow::Entry { entry, depth, .. } => {
                    format!("{}{}", "-".repeat(usize::from(*depth)), entry.key)
                }
            })
            .collect()
    }

    #[test]
    fn puts_favorites_first_then_pins_in_pin_order_then_the_sorted_rest() {
        let prefs = prefs(&["ar:1", "p:3"], Vec::new());
        assert_eq!(
            label(&build_rows(&entries(), &prefs, RowMode::Tree)),
            ["liked", "ar:1", "p:3", "p:1", "p:2", "al:1"]
        );
    }

    #[test]
    fn shows_folders_after_the_pins_with_pinned_children_first() {
        let prefs = prefs(
            &["p:2", "al:1"],
            vec![folder("f", "Trips", &["p:1", "p:2", "gone"], false)],
        );
        assert_eq!(
            label(&build_rows(&entries(), &prefs, RowMode::Tree)),
            ["liked", "al:1", "[Trips 2]", "-p:2", "-p:1", "p:3", "ar:1"]
        );
    }

    #[test]
    fn hides_the_children_of_a_collapsed_folder_but_keeps_the_count() {
        let prefs = prefs(&[], vec![folder("f", "Trips", &["p:1"], true)]);
        assert_eq!(
            label(&build_rows(&entries(), &prefs, RowMode::Tree)),
            ["liked", "[Trips 1]", "p:2", "p:3", "al:1", "ar:1"]
        );
    }

    #[test]
    fn lists_matches_flat_while_filtering_or_searching() {
        let prefs = prefs(&["p:3"], vec![folder("f", "Trips", &["p:1"], false)]);
        let matches = entries()[1..4].to_vec();
        assert_eq!(
            label(&build_rows(&matches, &prefs, RowMode::Flat)),
            ["p:3", "p:1", "p:2"]
        );
    }

    #[test]
    fn orders_the_rail_as_pins_then_folders_then_the_rest() {
        let prefs = prefs(
            &["p:1"],
            vec![
                folder("f", "Trips", &["p:1", "p:2"], false),
                folder("g", "Work", &["p:3"], true),
            ],
        );
        assert_eq!(
            label(&build_rows(&entries(), &prefs, RowMode::Rail)),
            [
                "liked",
                "p:1",
                "[Trips 2]",
                "-p:2",
                "[Work 1]",
                "al:1",
                "ar:1"
            ]
        );
    }

    #[test]
    fn an_entry_in_two_folders_shows_in_the_first_one() {
        let prefs = prefs(
            &[],
            vec![
                folder("f", "A", &["p:1"], false),
                folder("g", "B", &["p:1"], false),
            ],
        );
        assert_eq!(
            label(&build_rows(&entries(), &prefs, RowMode::Tree))[1..4],
            ["[A 1]", "-p:1", "[B 0]"]
        );
    }

    #[test]
    fn favorites_is_pinned_and_rows_know_their_folder() {
        let prefs = prefs(&["p:1"], vec![folder("f", "Trips", &["p:1"], false)]);
        let rows = build_rows(&entries(), &prefs, RowMode::Rail);
        assert!(matches!(
            &rows[0],
            LibraryRow::Entry {
                pinned: true,
                folder_id: None,
                ..
            }
        ));
        assert!(matches!(
            &rows[1],
            LibraryRow::Entry { pinned: true, depth: 0, folder_id: Some(id), .. } if id == "f"
        ));
    }
}
