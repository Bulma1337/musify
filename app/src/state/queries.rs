//! Data from the server (or the local database), loaded while drawing.
//!
//! A view asks for what it shows on every frame: [`query`] returns what is known and starts loading
//! what is missing or old. Everybody asking for the same name shares one request. Whether data is too
//! old is looked at once per visited page, so an open page does not load itself again and again.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::App;
use musify_core::player::Provider;
use musify_core::provider::{ErrorKind, ProviderError, Result};

use super::{AppState as _, Models, Services, background};

/// Data nobody has looked at for this long is dropped.
const UNUSED: Duration = Duration::from_secs(30 * 60);
/// A failed request is repeated once after this pause.
const RETRY_PAUSE: Duration = Duration::from_secs(1);

/// What a request works with, on an I/O thread.
pub struct Fetch {
    pub provider: Provider,
    pub services: Services,
}

/// What is known about something that is being loaded.
pub struct Query<T> {
    pub data: Option<Arc<T>>,
    /// The last attempt failed (`data` may still be there from before).
    pub error: Option<ProviderError>,
    /// Being loaded right now, for the first time or again.
    pub loading: bool,
}

impl<T> Default for Query<T> {
    fn default() -> Self {
        Self {
            data: None,
            error: None,
            loading: false,
        }
    }
}

impl<T> Clone for Query<T> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            error: self.error.clone(),
            loading: self.loading,
        }
    }
}

impl<T> Query<T> {
    /// Nothing to show yet, but it is on its way.
    pub fn is_pending(&self) -> bool {
        self.data.is_none() && self.error.is_none()
    }

    /// Nothing to show, and it can't be loaded.
    pub fn failed(&self) -> Option<&ProviderError> {
        self.error.as_ref().filter(|_| self.data.is_none())
    }
}

/// Server id and name.
type Key = (String, String);

struct Entry {
    data: Option<Arc<dyn Any + Send + Sync>>,
    error: Option<ProviderError>,
    /// The request under way.
    request: Option<u64>,
    loaded: Option<Instant>,
    invalid: bool,
    /// The page visit in which its age was looked at.
    visit: u64,
    used: Instant,
}

#[derive(Default)]
pub struct Queries {
    entries: HashMap<Key, Entry>,
    last_request: u64,
}

impl Queries {
    /// Returns what is known, and the number of the request to start, if one is needed.
    fn look<T: Send + Sync + 'static>(
        &mut self,
        key: &Key,
        stale: Duration,
        visit: u64,
    ) -> (Query<T>, Option<u64>) {
        let entry = self.entries.entry(key.clone()).or_insert_with(|| Entry {
            data: None,
            error: None,
            request: None,
            loaded: None,
            invalid: true,
            visit,
            used: Instant::now(),
        });
        entry.used = Instant::now();
        let new_visit = entry.visit != visit;
        entry.visit = visit;
        let old = new_visit
            && (entry.error.is_some() || entry.loaded.is_none_or(|at| at.elapsed() >= stale));
        let mut start = None;
        if entry.request.is_none() && (entry.invalid || old) {
            self.last_request += 1;
            entry.request = Some(self.last_request);
            entry.invalid = false;
            start = entry.request;
        }
        let query = Query {
            data: entry.data.clone().and_then(|data| data.downcast().ok()),
            error: entry.error.clone(),
            loading: entry.request.is_some(),
        };
        (query, start)
    }

    fn finish(
        &mut self,
        key: &Key,
        request: u64,
        result: Result<Arc<dyn Any + Send + Sync>>,
    ) -> bool {
        let entry = self.entries.get_mut(key);
        // Dropped or asked again meanwhile: this answer is old news.
        let Some(entry) = entry.filter(|entry| entry.request == Some(request)) else {
            return false;
        };
        entry.request = None;
        entry.loaded = Some(Instant::now());
        match result {
            Ok(data) => {
                entry.data = Some(data);
                entry.error = None;
            }
            Err(error) => entry.error = Some(error),
        }
        self.entries
            .retain(|_, entry| entry.request.is_some() || entry.used.elapsed() < UNUSED);
        true
    }

    /// Puts changed data in place of what was loaded. A request under way would bring the old back.
    fn set(&mut self, key: &Key, data: Arc<dyn Any + Send + Sync>) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.data = Some(data);
            entry.error = None;
            entry.request = None;
        }
    }

    fn invalidate(&mut self, server: &str, prefix: &str) {
        for ((of, name), entry) in &mut self.entries {
            if of == server && name.starts_with(prefix) {
                entry.invalid = true;
            }
        }
    }

    fn reset(&mut self, server: &str) {
        self.entries.retain(|(of, _), _| of != server);
    }
}

fn worth_a_retry(error: &ProviderError) -> bool {
    match error.kind {
        ErrorKind::Network | ErrorKind::Timeout | ErrorKind::Server => true,
        ErrorKind::Auth
        | ErrorKind::NotFound
        | ErrorKind::Unsupported
        | ErrorKind::InvalidResponse => false,
    }
}

pub(super) fn query<T: Send + Sync + 'static>(
    cx: &mut App,
    name: String,
    stale: Duration,
    fetch: impl Fn(&Fetch) -> Result<T> + Send + 'static,
) -> Query<T> {
    let Some(provider) = cx.provider() else {
        return Query::default();
    };
    let models = cx.global::<Models>().clone();
    let visit = models.router.read(cx).visits();
    let key = (provider.server().id.clone(), name);
    let (query, start) = models
        .queries
        .update(cx, |queries, _| queries.look(&key, stale, visit));
    // Reading is what makes the view follow it.
    let _ = models.queries.read(cx).last_request;
    if let Some(request) = start {
        let source = Fetch {
            provider,
            services: models.services.clone(),
        };
        background(
            cx,
            move || {
                let result = match fetch(&source) {
                    Err(error) if worth_a_retry(&error) => {
                        std::thread::sleep(RETRY_PAUSE);
                        fetch(&source)
                    }
                    result => result,
                };
                result.map(|data| Arc::new(data) as Arc<dyn Any + Send + Sync>)
            },
            move |result, cx| {
                models.queries.update(cx, |queries, cx| {
                    if queries.finish(&key, request, result) {
                        cx.notify();
                    }
                });
            },
        );
    }
    query
}

pub(super) fn invalidate(cx: &mut App, prefix: &str) {
    let server = cx.server_id().to_owned();
    let queries = cx.global::<Models>().queries.clone();
    queries.update(cx, |queries, cx| {
        queries.invalidate(&server, prefix);
        cx.notify();
    });
}

/// Shows `data` under this name until it is loaded again (changes that are on their way to the
/// server).
pub(super) fn set<T: Send + Sync + 'static>(cx: &mut App, server: &str, name: &str, data: T) {
    let queries = cx.global::<Models>().queries.clone();
    let key = (server.to_owned(), name.to_owned());
    queries.update(cx, |queries, cx| {
        queries.set(&key, Arc::new(data));
        cx.notify();
    });
}

/// Forgets everything of a server (it is served from the downloads now, or no longer).
pub(super) fn reset(cx: &mut App, server: &str) {
    let queries = cx.global::<Models>().queries.clone();
    queries.update(cx, |queries, cx| {
        queries.reset(server);
        cx.notify();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(300);

    fn key(name: &str) -> Key {
        ("s".into(), name.into())
    }

    fn ok(value: u32) -> Result<Arc<dyn Any + Send + Sync>> {
        Ok(Arc::new(value))
    }

    fn data(queries: &mut Queries, name: &str, visit: u64) -> (Option<u32>, Option<u64>) {
        let (query, start) = queries.look::<u32>(&key(name), LONG, visit);
        (query.data.map(|d| *d), start)
    }

    #[test]
    fn one_request_for_everybody() {
        let mut queries = Queries::default();
        let (_, start) = data(&mut queries, "a", 1);
        assert_eq!(data(&mut queries, "a", 1), (None, None));
        assert!(queries.finish(&key("a"), start.unwrap(), ok(5)));
        assert_eq!(data(&mut queries, "a", 1), (Some(5), None));
        assert_eq!(data(&mut queries, "a", 2), (Some(5), None));
    }

    #[test]
    fn old_data_is_loaded_again_once_per_visit() {
        let mut queries = Queries::default();
        let start = data(&mut queries, "a", 1).1.unwrap();
        queries.finish(&key("a"), start, ok(5));
        let look =
            |queries: &mut Queries, visit| queries.look::<u32>(&key("a"), Duration::ZERO, visit).1;
        assert_eq!(look(&mut queries, 1), None);
        let again = look(&mut queries, 2).unwrap();
        queries.finish(&key("a"), again, ok(6));
        assert_eq!(look(&mut queries, 2), None);
    }

    #[test]
    fn a_change_during_a_request_loads_again() {
        let mut queries = Queries::default();
        let start = data(&mut queries, "album/1", 1).1.unwrap();
        queries.invalidate("s", "album/");
        queries.finish(&key("album/1"), start, ok(5));
        let (value, again) = data(&mut queries, "album/1", 1);
        assert_eq!(value, Some(5));
        assert!(again.is_some());
        queries.invalidate("other", "");
        queries.finish(&key("album/1"), again.unwrap(), ok(6));
        assert_eq!(data(&mut queries, "album/1", 1), (Some(6), None));
    }

    #[test]
    fn failures_keep_the_data_and_are_tried_again_on_the_next_visit() {
        let mut queries = Queries::default();
        let start = data(&mut queries, "a", 1).1.unwrap();
        let error = || Err(ProviderError::new(ErrorKind::Network, "gone"));
        queries.finish(&key("a"), start, error());
        let (query, start) = queries.look::<u32>(&key("a"), LONG, 1);
        assert!(query.failed().is_some() && start.is_none());
        let start = data(&mut queries, "a", 2).1.unwrap();
        queries.finish(&key("a"), start, ok(1));
        queries.invalidate("s", "");
        let start = data(&mut queries, "a", 2).1.unwrap();
        queries.finish(&key("a"), start, error());
        let (query, _) = queries.look::<u32>(&key("a"), LONG, 2);
        assert!(query.data.is_some() && query.error.is_some() && query.failed().is_none());
    }

    #[test]
    fn answers_from_before_a_reset_are_dropped() {
        let mut queries = Queries::default();
        let start = data(&mut queries, "a", 1).1.unwrap();
        queries.reset("s");
        let again = data(&mut queries, "a", 1).1.unwrap();
        assert!(!queries.finish(&key("a"), start, ok(1)));
        assert!(queries.finish(&key("a"), again, ok(2)));
        assert_eq!(data(&mut queries, "a", 1), (Some(2), None));
    }
}
