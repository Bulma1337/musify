//! What a download of an album, a playlist or the favorites consists of: its tracks and the
//! snapshot that is kept to browse it offline (the same JSON Musify 1.x saved).

use std::cmp::Reverse;
use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDateTime, SecondsFormat};
use serde::{Deserialize, Serialize};

use crate::model::{Album, AlbumDetail, Playlist, PlaylistDetail, Tracks};
use crate::provider::{MusicProvider, Result};

use super::collections::CollectionKind;

/// `item_id` of the favorites collection (there is only one per server).
pub const FAVORITES_ID: &str = "favorites";

/// The album of a downloaded album collection.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AlbumSnapshot {
    #[serde(flatten)]
    pub album: Album,
    /// Disc subtitles by disc number (the number as text: that is how JSON keys are).
    #[serde(
        rename = "discTitles",
        default,
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub disc_titles: BTreeMap<String, String>,
}

impl AlbumSnapshot {
    pub fn disc_titles(&self) -> Vec<(u32, String)> {
        let mut titles: Vec<(u32, String)> = self
            .disc_titles
            .iter()
            .filter_map(|(disc, title)| Some((disc.parse().ok()?, title.clone())))
            .collect();
        titles.sort_by_key(|(disc, _)| *disc);
        titles
    }
}

/// Snapshot kept with a collection so it can be browsed offline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CollectionSnapshot {
    Album {
        album: AlbumSnapshot,
    },
    Playlist {
        playlist: Playlist,
    },
    Favorites {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        username: Option<String>,
    },
}

/// A collection as it is to be downloaded.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionSpec {
    pub kind: CollectionKind,
    pub item_id: String,
    pub name: String,
    pub snapshot: CollectionSnapshot,
    /// In display order.
    pub tracks: Tracks,
}

pub fn album_spec(detail: AlbumDetail) -> CollectionSpec {
    let AlbumDetail {
        album,
        tracks,
        disc_titles,
    } = detail;
    CollectionSpec {
        kind: CollectionKind::Album,
        item_id: album.id.clone(),
        name: album.name.clone(),
        snapshot: CollectionSnapshot::Album {
            album: AlbumSnapshot {
                album,
                disc_titles: disc_titles
                    .into_iter()
                    .map(|(disc, title)| (disc.to_string(), title))
                    .collect(),
            },
        },
        tracks,
    }
}

pub fn playlist_spec(detail: PlaylistDetail) -> CollectionSpec {
    let PlaylistDetail { playlist, tracks } = detail;
    CollectionSpec {
        kind: CollectionKind::Playlist,
        item_id: playlist.id.clone(),
        name: playlist.name.clone(),
        snapshot: CollectionSnapshot::Playlist { playlist },
        tracks,
    }
}

/// `name` is the localized title ("Favoriten") shown in the library and on the downloads page.
pub fn favorites_spec(tracks: Tracks, name: &str, username: Option<&str>) -> CollectionSpec {
    CollectionSpec {
        kind: CollectionKind::Favorites,
        item_id: FAVORITES_ID.into(),
        name: name.into(),
        snapshot: CollectionSnapshot::Favorites {
            username: username.map(str::to_owned),
        },
        tracks,
    }
}

/// Milliseconds of an ISO timestamp; 0 when missing or unreadable.
fn millis(iso: Option<&str>) -> i64 {
    let Some(iso) = iso else {
        return 0;
    };
    DateTime::parse_from_rfc3339(iso)
        .map(|d| d.timestamp_millis())
        .or_else(|_| {
            // Without a zone.
            NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S%.f")
                .map(|d| d.and_utc().timestamp_millis())
        })
        .unwrap_or(0)
}

/// `2023-11-14T22:13:20.000Z`, as albums carry the time they were added.
pub(crate) fn iso_date(ms: i64) -> Option<String> {
    DateTime::from_timestamp_millis(ms).map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// Newest favorite first.
pub fn sort_favorites(mut tracks: Tracks) -> Tracks {
    tracks.sort_by_cached_key(|t| Reverse(millis(t.starred_at.as_deref())));
    tracks
}

/// The current content of a collection on the server. The favorites have no name of their own: the
/// caller keeps the localized one.
pub fn fetch_collection_spec(
    provider: &dyn MusicProvider,
    kind: CollectionKind,
    item_id: &str,
) -> Result<CollectionSpec> {
    let mut spec = match kind {
        CollectionKind::Album => album_spec(provider.album(item_id)?),
        CollectionKind::Playlist => playlist_spec(provider.playlist(item_id)?),
        CollectionKind::Favorites => {
            return Ok(favorites_spec(
                sort_favorites(provider.starred()?.tracks),
                FAVORITES_ID,
                Some(&provider.server().username),
            ));
        }
    };
    // The id that was asked for is the one the download is registered under.
    spec.item_id = item_id.into();
    Ok(spec)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::downloads::testing::{albums, track};
    use crate::model::Track;

    #[test]
    fn reads_and_writes_the_snapshots_of_musify_1() {
        let json = r#"{"kind":"album","album":{"id":"al1","serverId":"srv1","name":"Morning Static",
            "artists":[],"artistLine":"Aurora Lane","genres":[],"trackCount":3,"durationMs":1000.4,
            "starred":false,"discTitles":{"1":"First","2":"Second"}}}"#;
        let snapshot: CollectionSnapshot = serde_json::from_str(json).unwrap();
        let CollectionSnapshot::Album { album } = &snapshot else {
            panic!("{snapshot:?}");
        };
        assert_eq!(
            (album.album.name.as_str(), album.album.duration_ms),
            ("Morning Static", 1000)
        );
        assert_eq!(
            album.disc_titles(),
            vec![(1, "First".to_string()), (2, "Second".to_string())]
        );
        let again: CollectionSnapshot =
            serde_json::from_str(&serde_json::to_string(&snapshot).unwrap()).unwrap();
        assert_eq!(again, snapshot);

        let favorites = favorites_spec(Vec::new(), "Favorites", Some("tester"));
        assert_eq!(
            serde_json::to_string(&favorites.snapshot).unwrap(),
            r#"{"kind":"favorites","username":"tester"}"#
        );
        let anonymous: CollectionSnapshot =
            serde_json::from_str(r#"{"kind":"favorites"}"#).unwrap();
        assert_eq!(anonymous, CollectionSnapshot::Favorites { username: None });
    }

    #[test]
    fn an_album_spec_carries_the_album_and_its_disc_titles() {
        let spec = album_spec(AlbumDetail {
            album: albums().remove(0),
            tracks: vec![track(1)],
            disc_titles: vec![(1, "First".into())],
        });
        assert_eq!(
            (spec.kind, spec.item_id.as_str()),
            (CollectionKind::Album, "al1")
        );
        let json = serde_json::to_value(&spec.snapshot).unwrap();
        assert_eq!(json["kind"], "album");
        assert_eq!(json["album"]["id"], "al1");
        assert_eq!(json["album"]["discTitles"]["1"], "First");
    }

    #[test]
    fn favorites_are_newest_first() {
        let starred = |n, at: Option<&str>| {
            Arc::new(Track {
                starred_at: at.map(str::to_owned),
                ..(*track(n)).clone()
            })
        };
        let sorted = sort_favorites(vec![
            starred(1, None),
            starred(2, Some("2026-01-01T00:00:00Z")),
            starred(3, Some("2026-03-01T00:00:00.123456789Z")),
            starred(4, Some("2026-02-01T00:00:00")),
        ]);
        let ids: Vec<&str> = sorted.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["t3", "t4", "t2", "t1"]);
        assert_eq!(
            iso_date(1_700_000_000_000).as_deref(),
            Some("2023-11-14T22:13:20.000Z")
        );
    }
}
