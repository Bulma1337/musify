//! Drag and drop onto the library sidebar: what is dragged and which rows take it.
//!
//! The drag payloads are typed values here, so the MIME types of the web app have no counterpart.
//! Folder rows take library entries only, entry rows take tracks only.

use super::model::{EntryKind, LibraryEntry};
use crate::reorder::DraggedTracks;

/// Moving a library entry (a playlist) onto a folder in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryDrag {
    pub key: String,
}

/// Only playlists can be filed into folders.
pub fn can_file(key: &str) -> bool {
    key.starts_with("p:")
}

/// The drag an entry row starts; albums, artists and Favorites cannot be dragged.
pub fn entry_drag(entry: &LibraryEntry) -> Option<EntryDrag> {
    (entry.kind == EntryKind::Playlist).then(|| EntryDrag {
        key: entry.key.clone(),
    })
}

/// Whether tracks can be dropped on an entry row: Favorites always, playlists unless read-only.
/// A playlist does not take its own tracks: that drag is a reorder, not an add.
pub fn accepts_tracks(entry: &LibraryEntry, drag: &DraggedTracks) -> bool {
    match entry.kind {
        EntryKind::Liked => true,
        EntryKind::Playlist => {
            !entry.read_only
                && entry
                    .id
                    .as_deref()
                    .is_some_and(|id| drag.origin.strip_prefix("playlist:") != Some(id))
        }
        EntryKind::Album | EntryKind::Artist => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: EntryKind, id: Option<&str>, read_only: bool) -> LibraryEntry {
        LibraryEntry {
            key: id.map_or_else(|| "liked".to_owned(), LibraryEntry::playlist_key),
            kind,
            id: id.map(str::to_owned),
            title: String::new(),
            subtitle: String::new(),
            cover: None,
            to: String::new(),
            date: None,
            creator: None,
            read_only,
        }
    }

    fn from(origin: &str) -> DraggedTracks {
        DraggedTracks {
            origin: origin.to_owned(),
            ..DraggedTracks::default()
        }
    }

    #[test]
    fn favorites_and_editable_playlists_take_tracks() {
        let drag = from("album:1");
        assert!(accepts_tracks(&entry(EntryKind::Liked, None, false), &drag));
        assert!(accepts_tracks(
            &entry(EntryKind::Playlist, Some("1"), false),
            &drag
        ));
        assert!(!accepts_tracks(
            &entry(EntryKind::Playlist, Some("1"), true),
            &drag
        ));
        assert!(!accepts_tracks(
            &entry(EntryKind::Album, Some("1"), false),
            &drag
        ));
        assert!(!accepts_tracks(
            &entry(EntryKind::Artist, Some("1"), false),
            &drag
        ));
    }

    #[test]
    fn a_playlist_does_not_take_its_own_tracks() {
        let drag = from("playlist:1");
        assert!(!accepts_tracks(
            &entry(EntryKind::Playlist, Some("1"), false),
            &drag
        ));
        assert!(accepts_tracks(
            &entry(EntryKind::Playlist, Some("2"), false),
            &drag
        ));
    }

    #[test]
    fn only_playlists_are_dragged() {
        assert_eq!(
            entry_drag(&entry(EntryKind::Playlist, Some("1"), true)),
            Some(EntryDrag {
                key: "p:1".to_owned()
            })
        );
        assert_eq!(entry_drag(&entry(EntryKind::Album, Some("1"), false)), None);
        assert!(can_file("p:1"));
        assert!(!can_file("al:1"));
        assert!(!can_file("liked"));
    }
}
