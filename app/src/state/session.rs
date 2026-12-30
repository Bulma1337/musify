//! The connected server: starts the services, follows the session and hands its changes on.

use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::App;
use musify_audio::api::EngineEvent;
use musify_audio::source::CacheConfig;
use musify_audio::{AudioEngine, EngineInit};
use musify_core::covers::{self, CoverCache};
use musify_core::custom_covers::CustomCovers;
use musify_core::downloads::{CollectionKind, Downloads, FAVORITES_ID, OfflineProvider};
use musify_core::history::History;
use musify_core::i18n::t;
use musify_core::jellyfin::JellyfinFactory;
use musify_core::model::{ServerConfig, StarrableKind};
use musify_core::network::{Network, NetworkEvent};
use musify_core::persist::Persist;
use musify_core::player::{Player, Provider, remote};
use musify_core::registry::Factories;
use musify_core::secrets::KeyringSecrets;
use musify_core::session::{LibraryChange, LibraryEdit, Session, SessionState, SessionStatus};
use musify_core::settings::Settings;
use musify_core::starred::StarredChanges;
use musify_core::subsonic::SubsonicFactory;
use musify_core::{db, io, paths};

use super::{AppState as _, Models, Services, background, player, queries, settings};

/// What the services report, to be handled on the UI thread.
pub(super) enum Signal {
    Session,
    Engine(EngineEvent),
    Network(NetworkEvent),
    Downloads,
}

#[derive(Default)]
pub struct SessionModel {
    state: Arc<SessionState>,
    /// The server whose queue was already asked for.
    resumed: Option<String>,
}

impl SessionModel {
    pub fn state(&self) -> &SessionState {
        &self.state
    }
}

/// Serves the downloads of a server that can't be reached; an empty library if they can't be read.
fn offline_provider(server: &ServerConfig, downloads: &Downloads) -> Provider {
    match OfflineProvider::create(server.clone(), downloads.clone()) {
        Ok(provider) => Arc::new(provider),
        Err(e) => {
            log::error!("the downloads can't be read: {e}");
            Arc::new(OfflineProvider::empty(server.clone(), downloads.clone()))
        }
    }
}

/// Downloaded favorites and playlists follow what the user changes on the server.
fn keep_downloads_in_line(downloads: &Downloads, change: LibraryChange) {
    let LibraryChange { provider, edit } = change;
    match edit {
        LibraryEdit::Starred {
            kind: StarrableKind::Track,
            ..
        } => downloads.schedule_sync(provider, CollectionKind::Favorites, FAVORITES_ID),
        LibraryEdit::PlaylistChanged(id) => {
            downloads.schedule_sync(provider, CollectionKind::Playlist, &id);
        }
        LibraryEdit::PlaylistDeleted(id) => {
            let server = &provider.server().id;
            let removed =
                downloads.remove_collection_download(server, CollectionKind::Playlist, &id);
            if let Err(e) = removed {
                log::warn!("the downloads of a deleted playlist could not be removed: {e}");
            }
        }
        LibraryEdit::Starred { .. } | LibraryEdit::PlaylistCreated(_) => {}
    }
}

pub(super) fn start_services(
    persist: &Persist,
    settings: &Settings,
) -> (Services, UnboundedReceiver<Signal>) {
    let (signals, received) = unbounded();
    let db = db::open_app_db(&paths::data_dir());
    let downloads = Downloads::open(db.clone());
    downloads.set_download_quality(settings.download_quality);

    let engine = Arc::new(AudioEngine::new(EngineInit::with_devices(CacheConfig {
        dir: paths::cache_dir().join("audio-cache"),
        max_bytes: settings::cache_bytes(settings),
    })));
    forward(engine.events(), signals.clone(), Signal::Engine);
    forward(downloads.subscribe(), signals.clone(), |_| {
        Signal::Downloads
    });
    let to_ui = signals.clone();
    let network = Arc::new(Network::new(move |event| {
        let _ = to_ui.unbounded_send(Signal::Network(event));
    }));

    let factories = Factories {
        subsonic: Arc::new(SubsonicFactory),
        jellyfin: Arc::new(JellyfinFactory {
            persist: persist.clone(),
        }),
    };
    let offline_downloads = downloads.clone();
    let session = Session::new(
        persist.clone(),
        Arc::new(KeyringSecrets),
        factories,
        Arc::new(move |server| offline_provider(server, &offline_downloads)),
        Arc::new(move || {
            let _ = signals.unbounded_send(Signal::Session);
        }),
    );
    let synced = downloads.clone();
    session.set_on_library_change(Arc::new(move |change| {
        keep_downloads_in_line(&synced, change);
    }));

    let services = Services {
        persist: persist.clone(),
        session,
        downloads,
        history: Arc::new(History::new(db)),
        engine,
        network,
        custom_covers: CustomCovers::load(persist.clone()),
        starred: StarredChanges::default(),
        covers: Arc::new(CoverCache::new(
            paths::cache_dir().join("covers"),
            covers::DEFAULT_LIMIT,
        )),
    };
    (services, received)
}

/// Passes everything from a channel of another thread on to the UI thread.
fn forward<T: Send + 'static>(
    events: crossbeam_channel::Receiver<T>,
    signals: futures::channel::mpsc::UnboundedSender<Signal>,
    wrap: impl Fn(T) -> Signal + Send + 'static,
) {
    std::thread::Builder::new()
        .name("musify-events".into())
        .spawn(move || {
            for event in events {
                if signals.unbounded_send(wrap(event)).is_err() {
                    break;
                }
            }
        })
        .expect("spawn event thread");
}

/// Handles the signals from now on and connects to the last used server.
pub(super) fn listen(mut signals: UnboundedReceiver<Signal>, cx: &mut App) {
    let session = cx.services().session.clone();
    io::run(move || session.init());
    cx.spawn(async move |cx| {
        while let Some(first) = signals.next().await {
            cx.update(|cx| {
                handle(first, cx);
                // Everything that has arrived meanwhile with one redraw.
                while let Ok(next) = signals.try_recv() {
                    handle(next, cx);
                }
            });
        }
    })
    .detach();
}

fn handle(signal: Signal, cx: &mut App) {
    match signal {
        Signal::Engine(event) => cx.update_player(|player| player.engine_event(event)),
        Signal::Network(event) => cx.update_player(|player| player.network_event(event)),
        Signal::Downloads => cx.touch(),
        Signal::Session => session_changed(cx),
    }
}

fn session_changed(cx: &mut App) {
    let models = cx.global::<Models>().clone();
    let new = models.services.session.state();
    let old = models.session.update(cx, |model, cx| {
        cx.notify();
        std::mem::replace(&mut model.state, new.clone())
    });
    if old.active_server_id.is_some() && old.active_server_id != new.active_server_id {
        // Queued tracks can only be played from their own server.
        cx.update_player(Player::reset_queue);
        models.router.update(cx, |router, _| router.reset());
    }
    let same = match (&old.provider, &new.provider) {
        (Some(old), Some(new)) => Arc::ptr_eq(old, new),
        (None, None) => true,
        _ => false,
    };
    if same {
        return;
    }
    let Some(provider) = new.provider.clone() else {
        models.services.downloads.set_lyrics_source(None);
        return;
    };
    let server = provider.server().id.clone();
    // The same names serve the server and the downloaded library: start over when switching.
    queries::reset(cx, &server);
    settings::update_lyrics_source(cx);
    let downloads = models.services.downloads.clone();
    let connected = provider.clone();
    io::run(move || {
        if let Err(e) = downloads.on_connected(&*connected) {
            log::warn!("starting the downloads failed: {e}");
        }
    });
    if new.status == SessionStatus::Ready {
        resume(server, provider, cx);
    }
}

/// Once per connected server: goes on where playback stopped, here or on another device.
fn resume(server: String, provider: Provider, cx: &mut App) {
    let model = cx.global::<Models>().session.clone();
    let first = model.update(cx, |model, _| {
        let first = model.resumed.as_ref() != Some(&server);
        model.resumed = Some(server);
        first
    });
    if !first {
        return;
    }
    let ticket = cx.player().begin_resume();
    let sync = cx.settings().sync_play_queue;
    background(
        cx,
        move || sync.then(|| remote::saved_queue(&*provider)).flatten(),
        move |saved, cx| {
            let window = cx.settings().resume_window_min;
            let name = t("player.resumedQueue");
            cx.update_player(|player| player.finish_resume(ticket, saved, window, &name));
        },
    );
}

/// The window came to the front: maybe another device went on in the meantime.
pub fn look_for_remote_queue(cx: &mut App) {
    if !cx.player().wants_remote_queue() || !cx.settings().sync_play_queue || cx.is_offline() {
        return;
    }
    let Some(provider) = cx.provider() else {
        return;
    };
    if !player::claim_remote_check(cx) {
        return;
    }
    let ticket = cx.player().begin_resume();
    background(
        cx,
        move || remote::saved_queue(&*provider),
        move |saved, cx| {
            player::finish_remote_check(cx);
            if let Some(saved) = saved {
                let name = t("player.resumedQueue");
                cx.update_player(|player| player.offer_remote_queue(ticket, saved, &name));
            }
        },
    );
}
