//! The configured servers and the connection to the active one, including offline mode.
//!
//! Every method blocks and belongs on an I/O thread, except `state` and `set_adding`. Calls may
//! overlap (the user switches servers while one is still connecting): each connection attempt has a
//! number, and what an older one brings back is dropped.
//!
//! There is no player here: the UI empties the queue when the provider of the state belongs to
//! another server than the queued tracks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;

use crate::http;
use crate::model::ServerConfig;
use crate::persist::Persist;
use crate::provider::{ErrorKind, LoginResult, MusicProvider, ProviderError, Result};
use crate::registry::Factories;
use crate::secrets::{SecretError, Secrets};

#[cfg(test)]
pub(crate) mod fake;
mod reconnect;
#[cfg(test)]
mod tests;
mod watched;

use reconnect::Timer;
use watched::Hooks;
pub use watched::{LibraryChange, LibraryEdit};

const FILE: &str = "servers.json";

/// Time between reconnect attempts in offline mode: 5 s, 10 s, 20 s, 40 s, then every minute.
const RECONNECT_START: Duration = Duration::from_secs(5);
const RECONNECT_MAX: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionStatus {
    #[default]
    Loading,
    Connecting,
    Ready,
    Error,
    SignedOut,
}

/// What the UI shows. A new one replaces it on every change.
#[derive(Clone, Default)]
pub struct SessionState {
    pub servers: Vec<ServerConfig>,
    pub active_server_id: Option<String>,
    pub status: SessionStatus,
    pub error: Option<ProviderError>,
    /// The server can't be reached: the app shows downloaded content only and keeps trying.
    pub offline: bool,
    /// A reconnect attempt is running (offline mode).
    pub reconnecting: bool,
    /// The add-server form is open on top of a running session.
    pub adding: bool,
    /// The server, or - in offline mode - a provider that serves the downloaded library only.
    /// Always there when `status` is `Ready`.
    pub provider: Option<Arc<dyn MusicProvider>>,
}

impl SessionState {
    pub fn active_server(&self) -> Option<&ServerConfig> {
        let id = self.active_server_id.as_deref()?;
        self.servers.iter().find(|s| s.id == id)
    }
}

/// Makes the provider for offline mode (it may read the download database).
pub type OfflineFactory = Arc<dyn Fn(&ServerConfig) -> Arc<dyn MusicProvider> + Send + Sync>;
type OnChange = Arc<dyn Fn() + Send + Sync>;
type LibraryListener = Arc<dyn Fn(LibraryChange) + Send + Sync>;

/// A handle: clones share one session.
#[derive(Clone)]
pub struct Session(Arc<Inner>);

struct Inner {
    persist: Persist,
    secrets: Arc<dyn Secrets>,
    factories: Factories,
    offline: OfflineFactory,
    on_change: OnChange,
    on_library_change: OnceLock<LibraryListener>,
    data: Mutex<Data>,
    /// One save of the server list at a time.
    saving: Mutex<()>,
    timer: Arc<Timer>,
    first_pause: Duration,
    longest_pause: Duration,
}

struct Data {
    state: Arc<SessionState>,
    /// The real connection behind the (wrapped) provider, used for pings.
    connected: Option<Arc<dyn MusicProvider>>,
    /// Number of the current connection attempt.
    attempt: u64,
    /// The pause before the next reconnect.
    pause: Duration,
    checking: bool,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.timer.close();
    }
}

fn longer(pause: Duration, longest: Duration) -> Duration {
    (pause * 2).min(longest)
}

impl Session {
    /// `on_change` is called after every state change, on the thread that made it, with no lock
    /// held. It must not own a clone of the session, or the session never ends.
    pub fn new(
        persist: Persist,
        secrets: Arc<dyn Secrets>,
        factories: Factories,
        offline: OfflineFactory,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Session {
        let pauses = (RECONNECT_START, RECONNECT_MAX);
        Self::with_pauses(persist, secrets, factories, offline, on_change, pauses)
    }

    fn with_pauses(
        persist: Persist,
        secrets: Arc<dyn Secrets>,
        factories: Factories,
        offline: OfflineFactory,
        on_change: OnChange,
        (first_pause, longest_pause): (Duration, Duration),
    ) -> Session {
        let timer = Arc::new(Timer::default());
        let session = Session(Arc::new(Inner {
            persist,
            secrets,
            factories,
            offline,
            on_change,
            on_library_change: OnceLock::new(),
            data: Mutex::new(Data {
                state: Arc::default(),
                connected: None,
                attempt: 0,
                pause: first_pause,
                checking: false,
            }),
            saving: Mutex::new(()),
            timer: Arc::clone(&timer),
            first_pause,
            longest_pause,
        }));
        let weak = Arc::downgrade(&session.0);
        timer.start(move || {
            if let Some(inner) = weak.upgrade() {
                Session(inner).retry_now();
            }
        });
        session
    }

    pub fn state(&self) -> Arc<SessionState> {
        Arc::clone(&self.0.data.lock().state)
    }

    /// Who hears about changed favorites and playlists (downloaded copies follow them). Can be set
    /// once; `false` when there is a listener already.
    pub fn set_on_library_change(
        &self,
        on_library_change: Arc<dyn Fn(LibraryChange) + Send + Sync>,
    ) -> bool {
        self.0.on_library_change.set(on_library_change).is_ok()
    }

    /// Loads the saved servers and connects to the active one. Call once at startup.
    pub fn init(&self) {
        // Read one by one: a single damaged entry must not sign out of every server.
        let servers: Vec<ServerConfig> = self
            .0
            .persist
            .read::<Vec<Value>>(FILE, "servers")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|value| {
                serde_json::from_value(value)
                    .map_err(|e| log::warn!("unreadable server in {FILE}: {e}"))
                    .ok()
            })
            .collect();
        let saved = self.0.persist.read::<String>(FILE, "activeServerId");
        let active = servers
            .iter()
            .find(|s| Some(&s.id) == saved.as_ref())
            .or_else(|| servers.first())
            .cloned();
        self.update(|data| {
            let state = Arc::make_mut(&mut data.state);
            state.servers = servers;
            state.active_server_id = active.as_ref().map(|s| s.id.clone());
            if active.is_none() {
                state.status = SessionStatus::SignedOut;
            }
        });
        if let Some(server) = active {
            self.connect(&server, false);
        }
    }

    /// Persists a freshly logged-in server, stores its secret and makes it active.
    pub fn add_server(&self, login: LoginResult) -> Result<(), SecretError> {
        let LoginResult {
            server: login,
            secret,
        } = login;
        let state = self.state();
        let rejected = match &state.error {
            Some(e) if state.status == SessionStatus::Error && e.kind == ErrorKind::Auth => {
                state.active_server_id.as_deref()
            }
            _ => None,
        };
        let active = state.active_server_id.as_deref();
        let server = match saved_entry_for(&login, &state.servers, active, rejected) {
            Some(known) => ServerConfig {
                id: known.id.clone(),
                added_at: known.added_at.clone(),
                ..login
            },
            None => login,
        };
        self.0.secrets.save(&server.id, &secret)?;
        self.update(|data| {
            let state = Arc::make_mut(&mut data.state);
            state.servers.retain(|s| s.id != server.id);
            state.servers.push(server.clone());
            state.adding = false;
        });
        self.connect(&server, true);
        Ok(())
    }

    pub fn switch_server(&self, id: &str) {
        let Some(server) = self.state().servers.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        self.connect(&server, true);
    }

    /// Opens or closes the add-server form while a server is connected.
    pub fn set_adding(&self, adding: bool) {
        self.update(|data| {
            if data.state.adding != adding {
                Arc::make_mut(&mut data.state).adding = adding;
            }
        });
    }

    pub fn remove_server(&self, id: &str) {
        self.0.secrets.delete(id);
        let next = self.update(|data| {
            let was_active = data.state.active_server_id.as_deref() == Some(id);
            let state = Arc::make_mut(&mut data.state);
            state.servers.retain(|s| s.id != id);
            if !was_active {
                return None;
            }
            let next = state.servers.first().cloned();
            state.active_server_id = next.as_ref().map(|s| s.id.clone());
            // Not "ready" any more: the pages need a provider.
            state.status = match next {
                Some(_) => SessionStatus::Loading,
                None => SessionStatus::SignedOut,
            };
            state.provider = None;
            state.error = None;
            state.offline = false;
            state.reconnecting = false;
            data.attempt += 1;
            data.connected = None;
            self.cancel_reconnect(data);
            next
        });
        self.save();
        if let Some(server) = next {
            self.connect(&server, false);
        }
    }

    /// Retries the connection to the active server (e.g. after the credentials were rejected).
    pub fn reconnect(&self) {
        let Some(server) = self.state().active_server().cloned() else {
            return;
        };
        self.connect(&server, false);
    }

    /// Offline mode: tries to reach the server right now instead of waiting for the next attempt.
    pub fn retry_now(&self) {
        let claimed = self.update(|data| {
            if !data.state.offline || data.state.reconnecting {
                return None;
            }
            let server = data.state.active_server()?.clone();
            self.0.timer.cancel();
            Arc::make_mut(&mut data.state).reconnecting = true;
            Some((server, data.attempt))
        });
        let Some((server, attempt)) = claimed else {
            return;
        };
        match self.open(&server) {
            Ok(provider) => {
                let wrapped = self.watch(Arc::clone(&provider));
                self.update(|data| {
                    if data.attempt != attempt {
                        return;
                    }
                    self.cancel_reconnect(data);
                    data.connected = Some(provider);
                    let state = Arc::make_mut(&mut data.state);
                    state.provider = Some(wrapped);
                    state.status = SessionStatus::Ready;
                    state.error = None;
                    state.offline = false;
                    state.reconnecting = false;
                });
            }
            // Anything but a refused login may pass (proxy error, captive portal …): stay with the
            // downloads and retry.
            Err(error) if error.kind != ErrorKind::Auth => self.update(|data| {
                if data.attempt != attempt {
                    return;
                }
                Arc::make_mut(&mut data.state).reconnecting = false;
                self.schedule_reconnect(data);
            }),
            // The server answers but refuses us (changed password …): back to the login screen.
            Err(error) => self.update(|data| {
                if data.attempt != attempt {
                    return;
                }
                self.cancel_reconnect(data);
                let state = Arc::make_mut(&mut data.state);
                state.provider = None;
                state.status = SessionStatus::Error;
                state.error = Some(error);
                state.offline = false;
                state.reconnecting = false;
            }),
        }
    }

    /// Pings the server after a failed request and switches to offline mode if it is really gone.
    pub fn check_connection(&self) {
        if let Some(check) = self.begin_check() {
            check.run();
        }
    }

    /// A request found the server unreachable: the check runs beside it, the caller gets its
    /// error at once.
    fn connection_lost(&self) {
        if let Some(check) = self.begin_check() {
            crate::io::run(move || check.run());
        }
    }

    /// `None` when there is nothing to check or a check is running already.
    fn begin_check(&self) -> Option<Check> {
        let mut data = self.0.data.lock();
        if data.checking || data.state.offline {
            return None;
        }
        let server = data.state.active_server()?.clone();
        let provider = data.connected.clone()?;
        data.checking = true;
        Some(Check {
            session: self.clone(),
            server,
            provider,
            attempt: data.attempt,
        })
    }

    /// Changes the state under the lock, then tells the listener if it was touched.
    fn update<T>(&self, change: impl FnOnce(&mut Data) -> T) -> T {
        let (result, before, changed) = {
            let mut data = self.0.data.lock();
            // Holding the old state makes `Arc::make_mut` copy it, which shows that it changed.
            let before = Arc::clone(&data.state);
            let result = change(&mut data);
            let changed = !Arc::ptr_eq(&before, &data.state);
            (result, before, changed)
        };
        // The old state, maybe the last owner of a provider, goes away outside the lock.
        drop(before);
        if changed {
            (self.0.on_change)();
        }
        result
    }

    fn save(&self) {
        // Always the state as it is now, so a slower call cannot put an older one back.
        let _saving = self.0.saving.lock();
        let state = self.state();
        self.0.persist.write(FILE, "servers", &state.servers);
        self.0
            .persist
            .write(FILE, "activeServerId", &state.active_server_id);
    }

    fn cancel_reconnect(&self, data: &mut Data) {
        self.0.timer.cancel();
        data.pause = self.0.first_pause;
    }

    fn schedule_reconnect(&self, data: &mut Data) {
        self.0.timer.schedule(data.pause);
        data.pause = longer(data.pause, self.0.longest_pause);
    }

    /// Signs in with the stored secret.
    fn open(&self, server: &ServerConfig) -> Result<Arc<dyn MusicProvider>> {
        // A panic in an adapter must not leave the session "connecting" for good.
        catch_unwind(AssertUnwindSafe(|| -> Result<Arc<dyn MusicProvider>> {
            let secret = self
                .0
                .secrets
                .load(&server.id)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ProviderError::new(ErrorKind::Auth, "No stored credentials for this server")
                })?;
            self.0.factories.get(server.kind).connect(server, &secret)
        }))
        .unwrap_or_else(|_| {
            Err(ProviderError::new(
                ErrorKind::Server,
                "The server adapter failed",
            ))
        })
    }

    /// Wraps a fresh connection: failed requests lead to a connection check.
    fn watch(&self, provider: Arc<dyn MusicProvider>) -> Arc<dyn MusicProvider> {
        // Weak: the session owns the provider.
        let lost = Arc::downgrade(&self.0);
        let changed = Arc::downgrade(&self.0);
        let hooks = Hooks {
            unreachable: Box::new(move || {
                if let Some(inner) = lost.upgrade() {
                    Session(inner).connection_lost();
                }
            }),
            library_changed: Box::new(move |change: LibraryChange| {
                if let Some(inner) = changed.upgrade()
                    && let Some(listener) = inner.on_library_change.get()
                {
                    listener(change);
                }
            }),
        };
        watched::watch(provider, hooks)
    }

    fn connect(&self, server: &ServerConfig, persist: bool) {
        let attempt = self.update(|data| {
            self.cancel_reconnect(data);
            data.attempt += 1;
            data.connected = None;
            let state = Arc::make_mut(&mut data.state);
            state.status = SessionStatus::Connecting;
            state.error = None;
            state.active_server_id = Some(server.id.clone());
            state.offline = false;
            state.reconnecting = false;
            data.attempt
        });
        if persist {
            self.save();
        }
        http::set_insecure_tls(&server.url, server.allow_insecure_tls.unwrap_or(false));
        match self.open(server) {
            Ok(provider) => {
                let wrapped = self.watch(Arc::clone(&provider));
                self.update(|data| {
                    if data.attempt != attempt {
                        return;
                    }
                    data.connected = Some(provider);
                    let state = Arc::make_mut(&mut data.state);
                    state.provider = Some(wrapped);
                    state.status = SessionStatus::Ready;
                });
            }
            Err(error) if error.is_unreachable() => self.enter_offline(server, attempt),
            Err(error) => self.update(|data| {
                if data.attempt != attempt {
                    return;
                }
                let state = Arc::make_mut(&mut data.state);
                state.provider = None;
                state.status = SessionStatus::Error;
                state.error = Some(error);
            }),
        }
    }

    fn enter_offline(&self, server: &ServerConfig, attempt: u64) {
        let provider = (self.0.offline)(server);
        self.update(|data| {
            if data.attempt != attempt {
                return;
            }
            self.cancel_reconnect(data);
            data.connected = None;
            let state = Arc::make_mut(&mut data.state);
            state.provider = Some(provider);
            state.status = SessionStatus::Ready;
            state.error = None;
            state.offline = true;
            state.reconnecting = false;
            self.schedule_reconnect(data);
        });
    }
}

/// A running connection check. Only one at a time; dropping it makes way for the next.
struct Check {
    session: Session,
    server: ServerConfig,
    provider: Arc<dyn MusicProvider>,
    attempt: u64,
}

impl Check {
    fn run(self) {
        // Only a failing ping proves the server is gone; a single failed request may be a hiccup.
        let Err(error) = self.provider.ping() else {
            return;
        };
        if !error.is_unreachable() {
            return;
        }
        let current = {
            let data = self.session.0.data.lock();
            data.attempt == self.attempt && !data.state.offline
        };
        if current {
            self.session.enter_offline(&self.server, self.attempt);
        }
    }
}

impl Drop for Check {
    fn drop(&mut self) {
        self.session.0.data.lock().checking = false;
    }
}

/// The saved entry a fresh login belongs to: same kind of server, address and account. Signing in
/// again (new password, revoked token) keeps that entry's id, because downloads, folders and the
/// listening history are stored under it. `rejected` is the entry whose credentials were just
/// refused.
fn saved_entry_for<'a>(
    login: &ServerConfig,
    servers: &'a [ServerConfig],
    active: Option<&str>,
    rejected: Option<&str>,
) -> Option<&'a ServerConfig> {
    let address = |url: &str| http::normalize_server_url(url).unwrap_or_else(|_| url.to_owned());
    let wanted = address(&login.url);
    let matches: Vec<&ServerConfig> = servers
        .iter()
        .filter(|s| {
            if s.kind != login.kind || address(&s.url) != wanted {
                return false;
            }
            match (&s.user_id, &login.user_id) {
                (Some(saved), Some(new)) if !saved.is_empty() && !new.is_empty() => saved == new,
                // An API key names no account: only the entry whose key was refused is known to
                // be meant.
                _ => {
                    s.username.to_lowercase() == login.username.to_lowercase()
                        && (!login.username.is_empty() || Some(s.id.as_str()) == rejected)
                }
            }
        })
        .collect();
    matches
        .iter()
        .find(|s| Some(s.id.as_str()) == active)
        .or_else(|| matches.first())
        .copied()
}

/// What to tell the user about a failed request: the key of the text, and the `code` it fills in.
pub fn error_text(error: &ProviderError) -> (&'static str, Option<String>) {
    let key = match error.kind {
        ErrorKind::Auth => "errors.auth",
        ErrorKind::Network => "errors.network",
        ErrorKind::Timeout => "errors.timeout",
        ErrorKind::NotFound => "errors.notFound",
        ErrorKind::Unsupported => "errors.unsupported",
        ErrorKind::InvalidResponse => "errors.invalidResponse",
        ErrorKind::Server => {
            let code = error.code.map_or_else(|| "?".to_owned(), |c| c.to_string());
            return ("errors.server", Some(code));
        }
    };
    (key, None)
}
