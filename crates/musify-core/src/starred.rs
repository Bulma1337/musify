//! Favorite changes made in this session, applied at once everywhere.
//!
//! Server lists catch up when they are refetched; snapshots that are never refetched (queue items,
//! the playing track) would otherwise keep the old state, so these entries win over the `starred`
//! flag of any item. In memory only.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::RwLock;

use crate::model::StarrableKind;

fn key_of(server_id: &str, kind: StarrableKind, id: &str) -> String {
    let kind = match kind {
        StarrableKind::Track => "track",
        StarrableKind::Album => "album",
        StarrableKind::Artist => "artist",
    };
    format!("{server_id}:{kind}:{id}")
}

/// Shared by its clones: the pages read it while I/O threads undo refused changes.
#[derive(Clone, Debug, Default)]
pub struct StarredChanges(Arc<RwLock<HashMap<String, bool>>>);

impl StarredChanges {
    /// Remembers a change and returns the entry it replaces, for `restore`.
    pub fn set(
        &self,
        server_id: &str,
        kind: StarrableKind,
        id: &str,
        starred: bool,
    ) -> Option<bool> {
        self.0.write().insert(key_of(server_id, kind, id), starred)
    }

    /// Restores an entry (failed request): `None` removes it.
    pub fn restore(&self, server_id: &str, kind: StarrableKind, id: &str, previous: Option<bool>) {
        let key = key_of(server_id, kind, id);
        match previous {
            Some(starred) => self.0.write().insert(key, starred),
            None => self.0.write().remove(&key),
        };
    }

    /// The change made here, if there is one.
    pub fn change(&self, server_id: &str, kind: StarrableKind, id: &str) -> Option<bool> {
        self.0.read().get(&key_of(server_id, kind, id)).copied()
    }

    /// An item's favorite state: a change made here wins over the item's own flag (`fallback`).
    pub fn resolve(&self, server_id: &str, kind: StarrableKind, id: &str, fallback: bool) -> bool {
        if server_id.is_empty() || id.is_empty() {
            return fallback;
        }
        self.change(server_id, kind, id).unwrap_or(fallback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::StarrableKind::{Album, Track};

    #[test]
    fn changes_win_over_the_flag_of_a_loaded_item_until_they_are_undone() {
        let changes = StarredChanges::default();
        assert!(!changes.resolve("srv", Track, "t1", false));

        assert_eq!(changes.set("srv", Track, "t1", true), None);
        assert!(changes.resolve("srv", Track, "t1", false));
        // Other servers and kinds are not affected.
        assert!(!changes.resolve("other", Track, "t1", false));
        assert!(!changes.resolve("srv", Album, "t1", false));

        changes.restore("srv", Track, "t1", None);
        assert_eq!(changes.change("srv", Track, "t1"), None);
    }

    #[test]
    fn a_refused_change_brings_back_the_one_before() {
        let changes = StarredChanges::default();
        changes.set("srv", Track, "t1", true);
        let previous = changes.set("srv", Track, "t1", false);
        assert_eq!(previous, Some(true));
        changes.restore("srv", Track, "t1", previous);
        assert_eq!(changes.change("srv", Track, "t1"), Some(true));
        assert!(changes.resolve("", Track, "t1", true));
    }
}
