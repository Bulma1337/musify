//! The rules of the search page: the top result, the filter chips and the genre order.

use std::cmp::Reverse;
use std::sync::Arc;

use crate::model::{Album, Artist, Genre, SearchResult, Track};

/// Tracks shown next to the top result while no filter is chosen.
pub const TOP_TRACK_ROWS: usize = 4;

/// The best match, shown as the "Top result" card.
#[derive(Clone, Debug, PartialEq)]
pub enum TopResult {
    Artist(Artist),
    Album(Album),
    Track(Arc<Track>),
}

fn norm(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Picks the best match for the "Top result" card: an exact artist/album name first, then a name
/// that starts with the query (artists before albums), otherwise the first track, then whatever else
/// exists.
pub fn pick_top_result(result: &SearchResult, query: &str) -> Option<TopResult> {
    let q = norm(query);
    if !q.is_empty() {
        let artist = |matches: &dyn Fn(&str) -> bool| {
            let found = result.artists.iter().find(|a| matches(&norm(&a.name)));
            found.cloned().map(TopResult::Artist)
        };
        let album = |matches: &dyn Fn(&str) -> bool| {
            let found = result.albums.iter().find(|a| matches(&norm(&a.name)));
            found.cloned().map(TopResult::Album)
        };
        let exact = |name: &str| name == q;
        let prefix = |name: &str| name.starts_with(&q);
        let named = artist(&exact)
            .or_else(|| album(&exact))
            .or_else(|| artist(&prefix))
            .or_else(|| album(&prefix));
        if named.is_some() {
            return named;
        }
    }
    if let Some(track) = result.tracks.first() {
        return Some(TopResult::Track(track.clone()));
    }
    if let Some(artist) = result.artists.first() {
        return Some(TopResult::Artist(artist.clone()));
    }
    result.albums.first().cloned().map(TopResult::Album)
}

/// The filter chips above the results.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SearchFilter {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
}

impl SearchFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Tracks, Self::Albums, Self::Artists];

    /// The i18n key of the chip.
    pub fn key(self) -> &'static str {
        match self {
            Self::All => "search.all",
            Self::Tracks => "search.tracks",
            Self::Albums => "search.albums",
            Self::Artists => "search.artists",
        }
    }

    /// A chip is shown only when it would show something; "all" is always there.
    pub fn is_available(self, result: &SearchResult) -> bool {
        match self {
            Self::All => true,
            Self::Tracks => !result.tracks.is_empty(),
            Self::Albums => !result.albums.is_empty(),
            Self::Artists => !result.artists.is_empty(),
        }
    }

    /// The filter to apply. The choice survives a changing query, so it may have no results now.
    pub fn effective(self, result: &SearchResult) -> Self {
        if self.is_available(result) {
            self
        } else {
            Self::All
        }
    }
}

/// Genre tiles: the genres with the most albums first, ties in server order.
pub fn sort_genres(genres: &mut [Genre]) {
    genres.sort_by_key(|g| Reverse(g.album_count.unwrap_or(0)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(id: &str, name: &str) -> Artist {
        Artist {
            id: id.to_owned(),
            name: name.to_owned(),
            ..Artist::default()
        }
    }

    fn album(id: &str, name: &str) -> Album {
        Album {
            id: id.to_owned(),
            name: name.to_owned(),
            ..Album::default()
        }
    }

    fn all() -> SearchResult {
        SearchResult {
            artists: vec![
                artist("ar1", "Aurora Lane"),
                artist("ar2", "Kollektiv Nord"),
            ],
            albums: vec![
                album("al1", "Morning Static"),
                album("al2", "Night Drive"),
                album("al3", "Nordlicht"),
            ],
            tracks: vec![Arc::new(Track {
                id: "t1".to_owned(),
                title: "Song 1".to_owned(),
                ..Track::default()
            })],
        }
    }

    fn id(top: Option<TopResult>) -> String {
        match top {
            Some(TopResult::Artist(a)) => format!("artist {}", a.id),
            Some(TopResult::Album(a)) => format!("album {}", a.id),
            Some(TopResult::Track(t)) => format!("track {}", t.id),
            None => "none".to_owned(),
        }
    }

    #[test]
    fn prefers_an_exact_artist_name_ignoring_case() {
        assert_eq!(id(pick_top_result(&all(), "aurora lane")), "artist ar1");
    }

    #[test]
    fn takes_an_exact_album_name_before_a_prefix_match_on_an_artist() {
        assert_eq!(id(pick_top_result(&all(), "Nordlicht")), "album al3");
    }

    #[test]
    fn falls_back_to_a_prefix_match_artists_first() {
        assert_eq!(id(pick_top_result(&all(), "kollektiv")), "artist ar2");
        let albums_only = SearchResult {
            artists: Vec::new(),
            ..all()
        };
        assert_eq!(id(pick_top_result(&albums_only, "night")), "album al2");
    }

    #[test]
    fn uses_the_first_track_when_no_name_matches() {
        assert_eq!(id(pick_top_result(&all(), "song")), "track t1");
        assert_eq!(id(pick_top_result(&all(), "  ")), "track t1");
    }

    #[test]
    fn returns_none_for_empty_results() {
        assert_eq!(pick_top_result(&SearchResult::default(), "x"), None);
    }

    #[test]
    fn a_filter_without_results_shows_all() {
        let result = SearchResult {
            albums: Vec::new(),
            ..all()
        };
        assert_eq!(SearchFilter::Albums.effective(&result), SearchFilter::All);
        assert_eq!(
            SearchFilter::Tracks.effective(&result),
            SearchFilter::Tracks
        );
        assert!(!SearchFilter::Albums.is_available(&result));
    }

    #[test]
    fn sorts_genres_by_album_count() {
        let genre = |name: &str, album_count| Genre {
            name: name.to_owned(),
            track_count: None,
            album_count,
        };
        let mut genres = vec![
            genre("a", None),
            genre("b", Some(3)),
            genre("c", Some(0)),
            genre("d", Some(3)),
        ];
        sort_genres(&mut genres);
        let names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["b", "d", "a", "c"]);
    }
}
