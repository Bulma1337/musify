//! Which page is shown, and the way back.

use musify_core::model::AlbumListType;

/// How many visited pages the way back remembers.
const MAX_ENTRIES: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Route {
    #[default]
    Home,
    /// With what is typed in the search field.
    Search(String),
    Lyrics,
    Album(String),
    Artist(String),
    Playlist(String),
    Liked,
    Genre(String),
    Stats,
    /// An automatic playlist, by the slug of `auto_playlists::auto_slug`.
    Auto(String),
    Recap(i32),
    Downloads,
    /// All albums of a kind ("recently added" …).
    Albums(AlbumListType),
    Settings,
    Equalizer,
}

impl Route {
    /// Whether both show the same page: another search text is still the search page.
    pub fn same_page(&self, other: &Self) -> bool {
        matches!((self, other), (Self::Search(_), Self::Search(_))) || self == other
    }
}

#[derive(Clone, Debug)]
struct Entry {
    id: u64,
    route: Route,
}

/// The history of visited pages. Each visit has an id of its own, so that a page seen twice keeps
/// two scroll positions.
#[derive(Clone, Debug)]
pub struct Router {
    entries: Vec<Entry>,
    index: usize,
    last_id: u64,
    /// Counts page changes.
    visits: u64,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            entries: vec![Entry {
                id: 1,
                route: Route::Home,
            }],
            index: 0,
            last_id: 1,
            visits: 1,
        }
    }
}

impl Router {
    pub fn route(&self) -> &Route {
        &self.entries[self.index].route
    }

    /// Id of the visit that is shown.
    pub fn entry(&self) -> u64 {
        self.entries[self.index].id
    }

    pub fn visits(&self) -> u64 {
        self.visits
    }

    /// Whether this visit can still be returned to.
    pub fn remembers(&self, id: u64) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    pub fn can_go_back(&self) -> bool {
        self.index > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }

    /// Opens a page; `false` if it is the one shown.
    pub(super) fn push(&mut self, route: Route) -> bool {
        if *self.route() == route {
            return false;
        }
        self.entries.truncate(self.index + 1);
        if self.entries.len() == MAX_ENTRIES {
            self.entries.remove(0);
        }
        self.last_id += 1;
        self.entries.push(Entry {
            id: self.last_id,
            route,
        });
        self.index = self.entries.len() - 1;
        self.visits += 1;
        true
    }

    pub(super) fn replace(&mut self, route: Route) {
        if !self.route().same_page(&route) {
            self.last_id += 1;
            self.visits += 1;
            self.entries[self.index].id = self.last_id;
        }
        self.entries[self.index].route = route;
    }

    pub(super) fn go(&mut self, step: isize) {
        let Some(index) = self.index.checked_add_signed(step) else {
            return;
        };
        if index < self.entries.len() && index != self.index {
            self.index = index;
            self.visits += 1;
        }
    }

    /// Back to the home page, without a way back (another server was connected).
    pub(super) fn reset(&mut self) {
        let id = self.last_id + 1;
        *self = Self {
            entries: vec![Entry {
                id,
                route: Route::Home,
            }],
            index: 0,
            last_id: id,
            visits: self.visits + 1,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_back_and_forward() {
        let mut router = Router::default();
        assert!(!router.can_go_back());
        router.push(Route::Liked);
        router.push(Route::Album("a".into()));
        assert!(!router.push(Route::Album("a".into())));
        let album = router.entry();
        router.go(-1);
        assert_eq!(*router.route(), Route::Liked);
        router.go(1);
        assert_eq!(router.entry(), album);
        router.go(1);
        assert_eq!(router.entry(), album);
        router.go(-1);
        router.push(Route::Stats);
        assert!(!router.remembers(album));
        assert!(!router.can_go_forward());
    }

    #[test]
    fn typing_in_the_search_field_stays_on_one_page() {
        let mut router = Router::default();
        router.push(Route::Search(String::new()));
        let (entry, visits) = (router.entry(), router.visits());
        router.replace(Route::Search("abc".into()));
        assert_eq!((router.entry(), router.visits()), (entry, visits));
        router.go(-1);
        assert_eq!(*router.route(), Route::Home);
    }

    #[test]
    fn forgets_the_oldest_page() {
        let mut router = Router::default();
        for i in 0..2 * MAX_ENTRIES {
            router.push(Route::Album(i.to_string()));
        }
        assert_eq!(router.entries.len(), MAX_ENTRIES);
        assert_eq!(
            *router.route(),
            Route::Album((2 * MAX_ENTRIES - 1).to_string())
        );
    }
}
