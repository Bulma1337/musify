//! What the library lists: the entries made from playlists, favorites and downloads, and how they
//! are filtered and sorted.

use std::collections::HashMap;

use musify_core::downloads::{CollectionEntry, CollectionKind, library_item};
use musify_core::i18n::{t, t_with};
use musify_core::library::{EntryKind, LIKED_KEY, LibraryEntry};
use musify_core::model::{Playlist, Starred};

/// The filter chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Filter {
    Playlists,
    Albums,
    Artists,
}

impl Filter {
    fn takes(self, kind: EntryKind) -> bool {
        match self {
            Self::Playlists => matches!(kind, EntryKind::Liked | EntryKind::Playlist),
            Self::Albums => kind == EntryKind::Album,
            Self::Artists => kind == EntryKind::Artist,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Recent,
    Alphabetical,
    Creator,
}

impl Sort {
    pub(super) const ALL: [Self; 3] = [Self::Recent, Self::Alphabetical, Self::Creator];

    pub(super) fn label(self) -> String {
        t(match self {
            Self::Recent => "library.sortRecent",
            Self::Alphabetical => "library.sortAlphabetical",
            Self::Creator => "library.sortCreator",
        })
    }
}

fn favorites(count: usize) -> LibraryEntry {
    LibraryEntry {
        key: LIKED_KEY.to_owned(),
        kind: EntryKind::Liked,
        id: None,
        title: t("library.likedSongs"),
        subtitle: t_with("library.likedSubtitle", &[("count", count.into())]),
        cover: None,
        to: "/liked".to_owned(),
        date: None,
        creator: None,
        read_only: false,
    }
}

fn playlist_subtitle(owner: &str) -> String {
    t_with("library.playlistBy", &[("owner", owner.to_owned().into())])
}

fn album_subtitle(artist: &str) -> String {
    t_with("library.albumBy", &[("artist", artist.to_owned().into())])
}

/// Favorites, the playlists, then saved albums and artists.
pub(super) fn from_server(playlists: &[Playlist], starred: Option<&Starred>) -> Vec<LibraryEntry> {
    let mut entries = vec![favorites(starred.map_or(0, |s| s.tracks.len()))];
    entries.extend(playlists.iter().map(|p| LibraryEntry {
        key: LibraryEntry::playlist_key(&p.id),
        kind: EntryKind::Playlist,
        id: Some(p.id.clone()),
        title: p.name.clone(),
        subtitle: playlist_subtitle(p.owner.as_deref().unwrap_or("")),
        cover: p.cover.clone(),
        to: format!("/playlist/{}", p.id),
        date: p.changed_at.clone().or_else(|| p.created_at.clone()),
        creator: p.owner.clone(),
        read_only: p.read_only,
    }));
    let Some(starred) = starred else {
        return entries;
    };
    entries.extend(starred.albums.iter().map(|a| LibraryEntry {
        key: LibraryEntry::album_key(&a.id),
        kind: EntryKind::Album,
        id: Some(a.id.clone()),
        title: a.name.clone(),
        subtitle: album_subtitle(&a.artist_line),
        cover: a.cover.clone(),
        to: format!("/album/{}", a.id),
        date: a.starred_at.clone(),
        creator: Some(a.artist_line.clone()),
        read_only: false,
    }));
    entries.extend(starred.artists.iter().map(|a| LibraryEntry {
        key: LibraryEntry::artist_key(&a.id),
        kind: EntryKind::Artist,
        id: Some(a.id.clone()),
        title: a.name.clone(),
        subtitle: t("library.artist"),
        cover: a.cover.clone(),
        to: format!("/artist/{}", a.id),
        date: a.starred_at.clone(),
        creator: Some(a.name.clone()),
        read_only: false,
    }));
    entries
}

/// The entry of a downloaded collection, made from what was saved with it (also offline).
fn from_collection(collection: &CollectionEntry) -> LibraryEntry {
    let item = library_item(collection);
    let (kind, id, subtitle, to) = match item.kind {
        CollectionKind::Favorites => return favorites(item.track_count),
        CollectionKind::Playlist => (
            EntryKind::Playlist,
            item.item_id.clone(),
            playlist_subtitle(&item.owner),
            format!("/playlist/{}", item.item_id),
        ),
        CollectionKind::Album => (
            EntryKind::Album,
            item.item_id.clone(),
            album_subtitle(&item.owner),
            format!("/album/{}", item.item_id),
        ),
    };
    LibraryEntry {
        key: item.key,
        kind,
        id: Some(id),
        title: item.title,
        subtitle,
        cover: item.cover,
        to,
        date: item.date,
        creator: Some(item.owner),
        read_only: item.read_only,
    }
}

/// Only what is stored on this computer, with the server's data where there is some.
pub(super) fn downloaded(
    collections: &[CollectionEntry],
    known: &[LibraryEntry],
) -> Vec<LibraryEntry> {
    let by_key: HashMap<&str, &LibraryEntry> = known.iter().map(|e| (e.key.as_str(), e)).collect();
    collections
        .iter()
        .map(|collection| {
            let entry = from_collection(collection);
            match by_key.get(entry.key.as_str()) {
                Some(&known) => known.clone(),
                None => entry,
            }
        })
        .collect()
}

/// The letter without its accent, so that "Ärger" sorts beside "Arger" and not after "Zebra".
fn base_letter(letter: char) -> char {
    match letter {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' | 'ţ' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

/// Orders names about like the browser's `localeCompare`: letters first, then accents.
fn collation_key(text: &str) -> (String, String) {
    let lower = text.to_lowercase();
    let mut base = String::with_capacity(lower.len());
    for letter in lower.chars() {
        match letter {
            'ß' => base.push_str("ss"),
            'æ' => base.push_str("ae"),
            'œ' => base.push_str("oe"),
            other => base.push(base_letter(other)),
        }
    }
    (base, lower)
}

/// The matching entries in the chosen order; Favorites stays first.
pub(super) fn arrange(
    entries: &[LibraryEntry],
    filter: Option<Filter>,
    query: &str,
    sort: Sort,
) -> Vec<LibraryEntry> {
    let query = query.trim().to_lowercase();
    let (mut liked, mut rest): (Vec<LibraryEntry>, Vec<LibraryEntry>) = entries
        .iter()
        .filter(|e| filter.is_none_or(|filter| filter.takes(e.kind)))
        .filter(|e| {
            query.is_empty()
                || e.title.to_lowercase().contains(&query)
                || e.subtitle.to_lowercase().contains(&query)
        })
        .cloned()
        .partition(|e| e.kind == EntryKind::Liked);
    match sort {
        Sort::Recent => rest.sort_by(|a, b| {
            let date = |e: &LibraryEntry| e.date.clone().unwrap_or_default();
            date(b).cmp(&date(a))
        }),
        Sort::Alphabetical => rest.sort_by_cached_key(|e| collation_key(&e.title)),
        Sort::Creator => {
            rest.sort_by_cached_key(|e| collation_key(e.creator.as_deref().unwrap_or("")));
        }
    }
    liked.append(&mut rest);
    liked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, kind: EntryKind, title: &str, date: Option<&str>) -> LibraryEntry {
        LibraryEntry {
            key: key.to_owned(),
            kind,
            id: None,
            title: title.to_owned(),
            subtitle: format!("sub of {key}"),
            cover: None,
            to: String::new(),
            date: date.map(str::to_owned),
            creator: Some(title.chars().rev().collect()),
            read_only: false,
        }
    }

    fn keys(entries: &[LibraryEntry]) -> Vec<&str> {
        entries.iter().map(|e| e.key.as_str()).collect()
    }

    fn entries() -> Vec<LibraryEntry> {
        vec![
            entry("al:1", EntryKind::Album, "zebra", Some("2024-01-01")),
            entry("liked", EntryKind::Liked, "Favorites", None),
            entry("p:1", EntryKind::Playlist, "Ärger", None),
            entry("ar:1", EntryKind::Artist, "arm", Some("2025-01-01")),
        ]
    }

    #[test]
    fn favorites_first_then_the_chosen_order() {
        let all = entries();
        let order = |sort| arrange(&all, None, "", sort);
        assert_eq!(keys(&order(Sort::Recent)), ["liked", "ar:1", "al:1", "p:1"]);
        assert_eq!(
            keys(&order(Sort::Alphabetical)),
            ["liked", "p:1", "ar:1", "al:1"]
        );
        // Creators are the titles backwards: "arbez", "mra", "regrÄ".
        assert_eq!(
            keys(&order(Sort::Creator)),
            ["liked", "al:1", "ar:1", "p:1"]
        );
    }

    #[test]
    fn filters_and_searches() {
        let all = entries();
        let find = |filter, query| arrange(&all, filter, query, Sort::Recent);
        assert_eq!(keys(&find(Some(Filter::Playlists), "")), ["liked", "p:1"]);
        assert_eq!(keys(&find(Some(Filter::Albums), "")), ["al:1"]);
        assert_eq!(keys(&find(None, "  ZEB ")), ["al:1"]);
        // The second line counts too.
        assert_eq!(keys(&find(None, "of ar:")), ["ar:1"]);
        assert!(find(Some(Filter::Artists), "zebra").is_empty());
    }
}
