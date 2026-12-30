use std::collections::VecDeque;
use std::sync::Weak;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use tempfile::TempDir;

use super::fake::{FakeProvider, test_server};
use super::*;
use crate::model::StarrableKind;
use crate::provider::{LoginInput, ProviderFactory, ServerProbe};
use crate::secrets::MemorySecrets;

type Hook = Box<dyn FnOnce() + Send>;

/// Connects as told: `None` succeeds, the last outcome repeats.
struct FakeFactory {
    outcomes: Mutex<VecDeque<Option<ProviderError>>>,
    connects: AtomicUsize,
    last: Mutex<Option<Arc<FakeProvider>>>,
    /// Runs once, while the next connection is being made.
    during_connect: Mutex<Option<Hook>>,
}

impl FakeFactory {
    fn answer_with(&self, outcomes: impl IntoIterator<Item = Option<ProviderError>>) {
        *self.outcomes.lock() = outcomes.into_iter().collect();
    }

    fn connects(&self) -> usize {
        self.connects.load(Ordering::SeqCst)
    }

    fn last(&self) -> Arc<FakeProvider> {
        self.last.lock().clone().unwrap()
    }
}

impl ProviderFactory for FakeFactory {
    fn probe(&self, _: &str) -> Result<Option<ServerProbe>> {
        Ok(None)
    }

    fn login(&self, _: &LoginInput, _: &ServerProbe) -> Result<LoginResult> {
        Err(ProviderError::unsupported("login"))
    }

    fn connect(&self, server: &ServerConfig, _: &str) -> Result<Arc<dyn MusicProvider>> {
        self.connects.fetch_add(1, Ordering::SeqCst);
        let outcome = {
            let mut outcomes = self.outcomes.lock();
            if outcomes.len() > 1 {
                outcomes.pop_front().flatten()
            } else {
                outcomes.front().cloned().flatten()
            }
        };
        let hook = self.during_connect.lock().take();
        if let Some(hook) = hook {
            hook();
        }
        if let Some(error) = outcome {
            return Err(error);
        }
        let provider = FakeProvider::new(server.clone());
        *self.last.lock() = Some(provider.clone());
        Ok(provider)
    }
}

struct Rig {
    session: Session,
    factory: Arc<FakeFactory>,
    secrets: Arc<MemorySecrets>,
    persist: Persist,
    /// How often a change showed "ready" without a provider.
    broken: Arc<AtomicUsize>,
    _dir: TempDir,
}

impl Rig {
    fn state(&self) -> Arc<SessionState> {
        self.session.state()
    }

    fn ids(&self) -> Vec<String> {
        self.state().servers.iter().map(|s| s.id.clone()).collect()
    }

    fn provider(&self) -> Arc<dyn MusicProvider> {
        self.state().provider.clone().unwrap()
    }
}

/// Pauses long enough that the timer never fires within a test.
const NEVER: (Duration, Duration) = (Duration::from_secs(3600), Duration::from_secs(3600));

fn rig_with(
    servers: &[&str],
    outcomes: impl IntoIterator<Item = Option<ProviderError>>,
    pauses: (Duration, Duration),
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let persist = Persist::new(dir.path().into());
    let secrets = Arc::new(MemorySecrets::default());
    let saved: Vec<ServerConfig> = servers.iter().map(|id| test_server(id)).collect();
    for server in &saved {
        secrets.save(&server.id, "secret").unwrap();
    }
    persist.write(FILE, "servers", &saved);

    let factory = Arc::new(FakeFactory {
        outcomes: Mutex::new(outcomes.into_iter().collect()),
        connects: AtomicUsize::new(0),
        last: Mutex::new(None),
        during_connect: Mutex::new(None),
    });
    let factories = Factories {
        subsonic: factory.clone(),
        jellyfin: factory.clone(),
    };
    let offline: OfflineFactory = Arc::new(|server: &ServerConfig| -> Arc<dyn MusicProvider> {
        FakeProvider::offline(server.clone())
    });

    let broken = Arc::new(AtomicUsize::new(0));
    let slot: Arc<OnceLock<Weak<Inner>>> = Arc::default();
    let (count, handle) = (broken.clone(), slot.clone());
    let on_change: OnChange = Arc::new(move || {
        // Reading the state here would hang if a lock were still held.
        if let Some(inner) = handle.get().and_then(Weak::upgrade) {
            let state = Session(inner).state();
            if state.status == SessionStatus::Ready && state.provider.is_none() {
                count.fetch_add(1, Ordering::SeqCst);
            }
        }
    });

    let session = Session::with_pauses(
        persist.clone(),
        secrets.clone(),
        factories,
        offline,
        on_change,
        pauses,
    );
    assert!(slot.set(Arc::downgrade(&session.0)).is_ok());
    Rig {
        session,
        factory,
        secrets,
        persist,
        broken,
        _dir: dir,
    }
}

fn rig(outcomes: impl IntoIterator<Item = Option<ProviderError>>) -> Rig {
    rig_with(&["srv1"], outcomes, NEVER)
}

fn network() -> Option<ProviderError> {
    Some(ProviderError::new(ErrorKind::Network, "unreachable"))
}

fn error(kind: ErrorKind) -> Option<ProviderError> {
    Some(ProviderError::new(kind, "test"))
}

fn proxy_error(status: u16) -> Option<ProviderError> {
    Some(http::status_error(status, "https://music.test/rest/ping"))
}

fn wait_until(done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn login(id: &str, change: impl FnOnce(&mut ServerConfig)) -> LoginResult {
    let mut server = test_server(id);
    server.added_at = "2027-01-01T00:00:00Z".into();
    change(&mut server);
    LoginResult {
        server,
        secret: "new-secret".into(),
    }
}

// --- Connecting ----------------------------------------------------------------------------------

#[test]
fn connects_normally_when_the_server_answers() {
    let rig = rig([None]);
    rig.session.init();
    let state = rig.state();
    assert_eq!(state.status, SessionStatus::Ready);
    assert!(!state.offline);
    assert_eq!(rig.provider().server().id, "srv1");
    assert!(!rig.provider().is_offline());
}

#[test]
fn starts_in_offline_mode_when_the_server_cannot_be_reached() {
    let rig = rig([network()]);
    rig.session.init();
    let state = rig.state();
    assert_eq!(state.status, SessionStatus::Ready);
    assert!(state.offline && !state.reconnecting);
    assert!(rig.provider().is_offline());
    assert_eq!(rig.provider().ping().unwrap_err().kind, ErrorKind::Network);
}

#[test]
fn treats_timeouts_and_a_proxy_like_an_unreachable_server() {
    for outcome in [
        error(ErrorKind::Timeout),
        proxy_error(502),
        proxy_error(503),
    ] {
        let rig = rig([outcome]);
        rig.session.init();
        assert_eq!(rig.state().status, SessionStatus::Ready);
        assert!(rig.state().offline);
    }
}

#[test]
fn does_not_go_offline_for_a_refused_login() {
    let rig = rig([error(ErrorKind::Auth)]);
    rig.session.init();
    let state = rig.state();
    assert_eq!(state.status, SessionStatus::Error);
    assert!(!state.offline && state.provider.is_none());
}

#[test]
fn asks_to_sign_in_when_the_secret_is_gone() {
    let rig = rig([None]);
    rig.secrets.delete("srv1");
    rig.session.init();
    assert_eq!(rig.state().status, SessionStatus::Error);
    assert_eq!(rig.state().error.as_ref().unwrap().kind, ErrorKind::Auth);
    assert_eq!(rig.factory.connects(), 0);
}

#[test]
fn drops_what_an_outdated_connection_attempt_brings_back() {
    for first in [None, network(), error(ErrorKind::Auth)] {
        let rig = rig_with(&["srv1", "srv2"], [first, None], NEVER);
        let session = rig.session.clone();
        *rig.factory.during_connect.lock() = Some(Box::new(move || session.switch_server("srv2")));
        rig.session.init();
        let state = rig.state();
        assert_eq!(state.active_server_id.as_deref(), Some("srv2"));
        assert_eq!(state.status, SessionStatus::Ready);
        assert!(!state.offline && state.error.is_none());
        assert_eq!(rig.provider().server().id, "srv2");
    }
}

// --- Offline mode --------------------------------------------------------------------------------

#[test]
fn stays_offline_and_retries_until_it_works() {
    let rig = rig([
        network(),
        proxy_error(503),
        error(ErrorKind::InvalidResponse),
        None,
    ]);
    rig.session.init();
    rig.session.retry_now();
    assert!(rig.state().offline && !rig.state().reconnecting);
    rig.session.retry_now();
    assert_eq!(rig.state().status, SessionStatus::Ready);
    assert!(rig.state().offline && !rig.state().reconnecting);
    rig.session.retry_now();
    assert_eq!(rig.factory.connects(), 4);
    assert!(!rig.state().offline);
}

#[test]
fn reconnects_by_itself_with_growing_pauses() {
    let pauses = (Duration::from_millis(20), Duration::from_millis(80));
    let rig = rig_with(&["srv1"], [network(), network(), network(), None], pauses);
    let start = Instant::now();
    rig.session.init();
    assert!(rig.state().offline);
    wait_until(|| !rig.state().offline);
    // 20 + 40 + 80 ms.
    assert!(start.elapsed() >= Duration::from_millis(140));
    assert_eq!(rig.provider().server().id, "srv1");
    assert!(!rig.provider().is_offline());
    // No further attempts once connected.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(rig.factory.connects(), 4);
}

#[test]
fn pauses_grow_from_five_seconds_to_a_minute() {
    let mut pause = RECONNECT_START;
    let mut seconds = Vec::new();
    for _ in 0..6 {
        seconds.push(pause.as_secs());
        pause = longer(pause, RECONNECT_MAX);
    }
    assert_eq!(seconds, [5, 10, 20, 40, 60, 60]);
}

#[test]
fn the_reconnect_thread_ends_with_the_session() {
    let rig = rig([network()]);
    rig.session.init();
    let timer = rig.session.0.timer.clone();
    drop(rig);
    wait_until(|| Arc::strong_count(&timer) == 1);
}

#[test]
fn reconnects_right_away_on_request() {
    let rig = rig([network(), None]);
    rig.session.init();
    rig.session.retry_now();
    assert!(!rig.state().offline && !rig.state().reconnecting);
}

#[test]
fn falls_back_to_the_login_when_the_credentials_are_rejected_while_offline() {
    let rig = rig([network(), error(ErrorKind::Auth)]);
    rig.session.init();
    rig.session.retry_now();
    let state = rig.state();
    assert_eq!(state.status, SessionStatus::Error);
    assert!(!state.offline && state.provider.is_none());
    assert_eq!(state.error.as_ref().unwrap().kind, ErrorKind::Auth);
}

// --- Saved servers -------------------------------------------------------------------------------

#[test]
fn signing_in_again_keeps_the_id_and_with_it_the_local_data() {
    let rig = rig([None]);
    rig.session.init();
    rig.session
        .add_server(login("fresh", |s| {
            s.username = "Tester".into();
            s.url = "http://TEST.local/".into();
        }))
        .unwrap();
    assert_eq!(rig.ids(), ["srv1"]);
    assert_eq!(
        rig.state().servers[0].added_at,
        test_server("srv1").added_at
    );
    assert_eq!(rig.secrets.load("srv1").as_deref(), Some("new-secret"));
}

#[test]
fn another_account_gets_an_entry_of_its_own() {
    let rig = rig([None]);
    rig.session.init();
    rig.session.set_adding(true);
    assert!(rig.state().adding);
    rig.session
        .add_server(login("fresh", |s| s.username = "someone-else".into()))
        .unwrap();
    assert_eq!(rig.ids(), ["srv1", "fresh"]);
    assert!(!rig.state().adding);
    assert_eq!(rig.provider().server().id, "fresh");
    let saved = rig.persist.read::<String>(FILE, "activeServerId");
    assert_eq!(saved.as_deref(), Some("fresh"));
}

#[test]
fn an_api_key_matches_only_the_entry_whose_key_was_refused() {
    let keyed = |id| {
        login(id, |s| {
            s.username = String::new();
            s.auth_mode = Some(crate::model::AuthMode::ApiKey);
        })
    };
    let rig = rig_with(&[], [None], NEVER);
    rig.session.add_server(keyed("key1")).unwrap();
    rig.session.add_server(keyed("key2")).unwrap();
    assert_eq!(rig.ids(), ["key1", "key2"]);

    rig.factory.answer_with([error(ErrorKind::Auth)]);
    rig.session.reconnect();
    assert_eq!(rig.state().status, SessionStatus::Error);
    rig.factory.answer_with([None]);
    rig.session.add_server(keyed("key3")).unwrap();
    assert_eq!(rig.ids(), ["key1", "key2"]);
}

#[test]
fn never_shows_the_pages_without_a_server_while_signing_out() {
    let rig = rig([None]);
    rig.session.init();
    rig.session.remove_server("srv1");
    let state = rig.state();
    assert_eq!(state.status, SessionStatus::SignedOut);
    assert!(state.provider.is_none() && state.active_server_id.is_none());
    assert_eq!(rig.broken.load(Ordering::SeqCst), 0);
    assert_eq!(rig.secrets.load("srv1"), None);
    assert_eq!(rig.persist.read::<String>(FILE, "activeServerId"), None);
    let saved = rig.persist.read::<Vec<ServerConfig>>(FILE, "servers");
    assert_eq!(saved, Some(Vec::new()));
}

#[test]
fn removing_the_active_server_connects_to_the_next_one() {
    let rig = rig_with(&["srv1", "srv2"], [None], NEVER);
    rig.session.init();
    rig.session.remove_server("srv1");
    assert_eq!(rig.ids(), ["srv2"]);
    assert_eq!(rig.state().status, SessionStatus::Ready);
    assert_eq!(rig.provider().server().id, "srv2");
    assert_eq!(rig.broken.load(Ordering::SeqCst), 0);
}

#[test]
fn comes_back_to_the_server_that_was_active() {
    let rig = rig_with(&["srv1", "srv2"], [None], NEVER);
    rig.persist.write(FILE, "activeServerId", &"srv2");
    rig.session.init();
    assert_eq!(rig.provider().server().id, "srv2");
    rig.session.switch_server("srv1");
    assert_eq!(rig.provider().server().id, "srv1");
    let saved = rig.persist.read::<String>(FILE, "activeServerId");
    assert_eq!(saved.as_deref(), Some("srv1"));
}

// --- Connection loss while the app is running ----------------------------------------------------

fn connected() -> (Rig, Arc<FakeProvider>) {
    let rig = rig([None, network()]);
    rig.session.init();
    let raw = rig.factory.last();
    (rig, raw)
}

#[test]
fn goes_offline_when_a_request_fails_and_the_server_answers_no_ping() {
    let (rig, raw) = connected();
    raw.fail_requests(network());
    raw.fail_ping(network());
    let failed = rig.provider().album("al1").unwrap_err();
    assert_eq!(failed.kind, ErrorKind::Network);
    wait_until(|| rig.state().offline);
    assert!(rig.provider().is_offline());
}

#[test]
fn stays_online_when_only_one_request_failed() {
    let (rig, raw) = connected();
    raw.fail_requests(network());
    assert!(rig.provider().album("al1").is_err());
    wait_until(|| raw.pings() == 1 && !rig.session.0.data.lock().checking);
    assert!(!rig.state().offline);
}

#[test]
fn does_not_ping_after_errors_that_are_not_about_the_connection() {
    let (rig, raw) = connected();
    raw.fail_requests(error(ErrorKind::NotFound));
    assert!(rig.provider().album("al1").is_err());
    assert!(!rig.session.0.data.lock().checking);
    assert_eq!(raw.pings(), 0);
}

#[test]
fn goes_offline_when_asked_to_check_after_a_stream_failed() {
    let (rig, raw) = connected();
    raw.fail_ping(error(ErrorKind::Timeout));
    rig.session.check_connection();
    assert!(rig.state().offline);
}

#[test]
fn tells_about_changes_of_the_library() {
    let rig = rig([None]);
    let heard = Arc::new(Mutex::new(Vec::new()));
    let list = heard.clone();
    assert!(
        rig.session
            .set_on_library_change(Arc::new(move |change: LibraryChange| {
                list.lock().push(change.edit);
            }))
    );
    assert!(!rig.session.set_on_library_change(Arc::new(|_| {})));
    rig.session.init();
    rig.provider()
        .set_starred(StarrableKind::Track, "t1", true)
        .unwrap();
    assert_eq!(heard.lock().len(), 1);
}

#[test]
fn errors_have_a_text() {
    let refused = http::status_error(401, "https://music.test/");
    assert_eq!(error_text(&refused), ("errors.auth", None));
    let broken = http::status_error(500, "https://music.test/");
    assert_eq!(
        error_text(&broken),
        ("errors.server", Some("500".to_owned()))
    );
    let unknown = ProviderError::new(ErrorKind::Server, "?");
    assert_eq!(error_text(&unknown).1.as_deref(), Some("?"));
}
