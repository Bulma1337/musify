//! The state of the app and how views get at it.
//!
//! Everything is reached through [`AppState`], an extension of GPUI's `App`: `cx.player()`,
//! `cx.settings()`, `cx.update_player(…)`. A view that shows any of it calls [`follow`] once when it
//! is made and is then drawn again after every change (the playback position has a signal of its own,
//! [`follow_progress`]).
//!
//! Nothing here waits: requests, files and the database run on the threads of `musify_core::io`.

mod images;
mod layout;
mod player;
mod queries;
mod router;
mod session;
mod settings;

pub mod actions;
pub mod data;
pub mod lyrics;
pub mod updates;
pub mod window;

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Global};
use musify_audio::AudioEngine;
use musify_core::covers::CoverCache;
use musify_core::custom_covers::CustomCovers;
use musify_core::downloads::Downloads;
use musify_core::history::History;
use musify_core::layout::{Layout, PlayerView};
use musify_core::library::{LibraryPrefs, LibraryStore};
use musify_core::network::Network;
use musify_core::persist::Persist;
use musify_core::player::{Player, Provider};
use musify_core::session::{Session, SessionState};
use musify_core::settings::{Settings, load_language};
use musify_core::starred::StarredChanges;
use musify_core::{i18n, io};

pub use images::{
    CoverColor, artist_image, cover_color, cover_key, forget_cover, picture_source, track_color,
};
pub use queries::{Fetch, Query};
pub use router::{Route, Router};
pub use session::look_for_remote_queue;

/// What does the work, for use on any thread.
#[derive(Clone)]
pub struct Services {
    pub persist: Persist,
    pub session: Session,
    pub downloads: Downloads,
    pub history: Arc<History>,
    pub engine: Arc<AudioEngine>,
    pub network: Arc<Network>,
    /// Images the user chose for playlists.
    pub custom_covers: CustomCovers,
    /// Favorites changed here that loaded data does not show yet.
    pub starred: StarredChanges,
    pub covers: Arc<CoverCache>,
}

/// Changes without a model of their own: favorites, downloads, playlist images.
#[derive(Default)]
struct Changes;

#[derive(Clone)]
struct Models {
    services: Services,
    session: Entity<session::SessionModel>,
    player: Entity<player::PlayerModel>,
    progress: Entity<Progress>,
    settings: Entity<settings::SettingsModel>,
    layout: Entity<layout::LayoutModel>,
    library: Entity<LibraryStore>,
    queries: Entity<queries::Queries>,
    router: Entity<Router>,
    colors: Entity<images::Colors>,
    changes: Entity<Changes>,
}

impl Global for Models {}

/// Where playback is in the current track.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub position_ms: u64,
    pub duration_ms: u64,
}

impl Progress {
    /// 0…1
    pub fn fraction(self) -> f32 {
        if self.duration_ms == 0 {
            return 0.;
        }
        (self.position_ms as f32 / self.duration_ms as f32).clamp(0., 1.)
    }
}

/// Starts everything the app runs on. Once, before the first window.
pub fn start(cx: &mut App) {
    musify_core::paths::move_old_data();
    let persist = Persist::new(musify_core::paths::data_dir());
    let language = load_language(&persist);
    i18n::set_language(language.as_deref().unwrap_or_else(|| i18n::detect()));
    let settings = Settings::load(&persist);
    let layout = Layout::load(&persist);
    let (services, signals) = session::start_services(&persist, &settings);

    musify_ui::theme::init(&settings.accent, layout.zoom as f32, cx);
    images::start(&services, cx);

    let player = player::new_player(&services, &settings);
    let progress = Progress {
        position_ms: player.position_ms(),
        duration_ms: player.duration_ms(),
    };
    let library = LibraryStore::load(&persist);
    let models = Models {
        session: cx.new(|_| session::SessionModel::default()),
        player: cx.new(|_| player::PlayerModel::new(player)),
        progress: cx.new(|_| progress),
        settings: cx.new(|_| settings::SettingsModel::new(settings, language)),
        layout: cx.new(|_| layout::LayoutModel::new(layout)),
        library: cx.new(|_| library),
        queries: cx.new(|_| queries::Queries::default()),
        router: cx.new(|_| Router::default()),
        colors: cx.new(|_| images::Colors::default()),
        changes: cx.new(|_| Changes),
        services,
    };
    cx.set_global(models);
    settings::apply_all(cx);
    session::listen(signals, cx);
}

/// Saves everything; the app closes afterwards. Returns when it is on disk.
pub fn shut_down(cx: &mut App) {
    cx.update_player(Player::save_now);
    let services = cx.services().clone();
    // The queue goes to the server too, but closing never waits long for that.
    let (sent, done) = std::sync::mpsc::channel::<()>();
    io::run_ordered(move || drop(sent));
    let _ = done.recv_timeout(std::time::Duration::from_millis(1500));
    services.persist.flush();
}

/// Draws the view again after every change of the app's state, except the playback position.
pub fn follow<V: 'static>(cx: &mut Context<V>) {
    let models = cx.global::<Models>().clone();
    cx.observe(&models.session, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.player, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.settings, |_, _, cx| cx.notify())
        .detach();
    cx.observe(&models.layout, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.library, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.queries, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.router, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.colors, |_, _, cx| cx.notify()).detach();
    cx.observe(&models.changes, |_, _, cx| cx.notify()).detach();
    if let Some(images) = musify_ui::Images::entity(cx) {
        cx.observe(&images, |_, _, cx| cx.notify()).detach();
    }
}

/// Draws the view again after a change of the page only.
pub fn follow_router<V: 'static>(cx: &mut Context<V>) {
    let router = cx.global::<Models>().router.clone();
    cx.observe(&router, |_, _, cx| cx.notify()).detach();
}

/// Calls `left` after every change of the page. Pages that were left are kept for the way back, so
/// what must not go on without them ends here (compare the route or `router().entry()`).
pub fn on_navigate<V: 'static>(
    cx: &mut Context<V>,
    left: impl Fn(&mut V, &mut Context<V>) + 'static,
) {
    let router = cx.global::<Models>().router.clone();
    cx.observe(&router, move |view, _, cx| left(view, cx))
        .detach();
}

/// Draws the view again whenever the playback position moves (several times per second).
pub fn follow_progress<V: 'static>(cx: &mut Context<V>) {
    let progress = cx.global::<Models>().progress.clone();
    cx.observe(&progress, |_, _, cx| cx.notify()).detach();
}

/// Runs `job` on an I/O thread and `done` with its result back on the UI thread.
pub fn background<T: Send + 'static>(
    cx: &mut App,
    job: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T, &mut App) + 'static,
) {
    let (sender, result) = futures::channel::oneshot::channel();
    io::run(move || {
        let _ = sender.send(job());
    });
    cx.spawn(async move |cx| {
        if let Ok(value) = result.await {
            cx.update(|cx| done(value, cx));
        }
    })
    .detach();
}

/// The state of the app, for views and actions.
pub trait AppState {
    fn services(&self) -> &Services;

    // --- Server ----------------------------------------------------------------------------------
    fn session(&self) -> &SessionState;
    /// The connected server, or the downloads while it can't be reached.
    fn provider(&self) -> Option<Provider>;
    fn is_offline(&self) -> bool {
        self.session().offline
    }
    /// Id of the connected server; empty without one.
    fn server_id(&self) -> &str {
        self.session().active_server_id.as_deref().unwrap_or("")
    }

    // --- Playback --------------------------------------------------------------------------------
    fn player(&self) -> &Player;
    /// Where playback is. Views that show it call `follow_progress`.
    fn progress(&self) -> Progress;
    /// Changes the player and carries out what follows from it.
    fn update_player<R>(&mut self, change: impl FnOnce(&mut Player) -> R) -> R;

    // --- Settings --------------------------------------------------------------------------------
    fn settings(&self) -> &Settings;
    /// Changes settings: saved and in effect at once.
    fn update_settings<R>(&mut self, change: impl FnOnce(&mut Settings) -> R) -> R;
    /// The language the user picked; `None` = like the system.
    fn language_choice(&self) -> Option<&str>;
    fn set_language(&mut self, language: Option<&str>);

    // --- Window and panels -----------------------------------------------------------------------
    fn layout(&self) -> &Layout;
    fn update_layout<R>(&mut self, change: impl FnOnce(&mut Layout) -> R) -> R;
    /// Normal window, full screen or miniplayer (changed by `state::window`).
    fn player_view(&self) -> PlayerView;

    // --- Navigation ------------------------------------------------------------------------------
    fn router(&self) -> &Router;
    fn route(&self) -> &Route {
        self.router().route()
    }
    fn navigate(&mut self, route: Route);
    /// Like `navigate`, without a new entry in the history (typing in the search field).
    fn replace_route(&mut self, route: Route);
    fn go_back(&mut self);
    fn go_forward(&mut self);

    // --- Library ---------------------------------------------------------------------------------
    /// Pins and folders of the connected server.
    fn library(&self) -> &LibraryPrefs;
    fn update_library<R>(&mut self, change: impl FnOnce(&mut LibraryStore, &str) -> R) -> R;

    // --- Loaded data -----------------------------------------------------------------------------
    /// Data that has to be loaded, see [`queries`].
    fn query<T: Send + Sync + 'static>(
        &mut self,
        name: impl Into<String>,
        stale: std::time::Duration,
        fetch: impl Fn(&Fetch) -> musify_core::provider::Result<T> + Send + 'static,
    ) -> Query<T>;
    /// Loads everything of this server whose name starts with `prefix` again (what is visible at
    /// once, the rest when it is shown).
    fn invalidate(&mut self, prefix: &str);

    /// Draws everything again that shows favorites, downloads or playlist images.
    fn touch(&mut self);
}

impl AppState for App {
    fn services(&self) -> &Services {
        &self.global::<Models>().services
    }

    fn session(&self) -> &SessionState {
        self.global::<Models>().session.read(self).state()
    }

    fn provider(&self) -> Option<Provider> {
        self.session().provider.clone()
    }

    fn player(&self) -> &Player {
        self.global::<Models>().player.read(self).player()
    }

    fn progress(&self) -> Progress {
        *self.global::<Models>().progress.read(self)
    }

    fn update_player<R>(&mut self, change: impl FnOnce(&mut Player) -> R) -> R {
        player::update(self, change)
    }

    fn settings(&self) -> &Settings {
        self.global::<Models>().settings.read(self).settings()
    }

    fn update_settings<R>(&mut self, change: impl FnOnce(&mut Settings) -> R) -> R {
        settings::update(self, change)
    }

    fn language_choice(&self) -> Option<&str> {
        self.global::<Models>().settings.read(self).language()
    }

    fn set_language(&mut self, language: Option<&str>) {
        settings::set_language(self, language);
    }

    fn layout(&self) -> &Layout {
        self.global::<Models>().layout.read(self).layout()
    }

    fn update_layout<R>(&mut self, change: impl FnOnce(&mut Layout) -> R) -> R {
        layout::update(self, change)
    }

    fn player_view(&self) -> PlayerView {
        self.global::<Models>().layout.read(self).view()
    }

    fn router(&self) -> &Router {
        self.global::<Models>().router.read(self)
    }

    fn navigate(&mut self, route: Route) {
        let router = self.global::<Models>().router.clone();
        router.update(self, |router, cx| {
            if router.push(route) {
                cx.notify();
            }
        });
    }

    fn replace_route(&mut self, route: Route) {
        let router = self.global::<Models>().router.clone();
        router.update(self, |router, cx| {
            router.replace(route);
            cx.notify();
        });
    }

    fn go_back(&mut self) {
        let router = self.global::<Models>().router.clone();
        router.update(self, |router, cx| {
            router.go(-1);
            cx.notify();
        });
    }

    fn go_forward(&mut self) {
        let router = self.global::<Models>().router.clone();
        router.update(self, |router, cx| {
            router.go(1);
            cx.notify();
        });
    }

    fn library(&self) -> &LibraryPrefs {
        let store = self.global::<Models>().library.read(self);
        store.prefs(self.server_id())
    }

    fn update_library<R>(&mut self, change: impl FnOnce(&mut LibraryStore, &str) -> R) -> R {
        let models = self.global::<Models>().clone();
        let server = self.server_id().to_owned();
        models.library.update(self, |store, cx| {
            let result = change(store, &server);
            store.save(&models.services.persist);
            cx.notify();
            result
        })
    }

    fn query<T: Send + Sync + 'static>(
        &mut self,
        name: impl Into<String>,
        stale: std::time::Duration,
        fetch: impl Fn(&Fetch) -> musify_core::provider::Result<T> + Send + 'static,
    ) -> Query<T> {
        queries::query(self, name.into(), stale, fetch)
    }

    fn invalidate(&mut self, prefix: &str) {
        queries::invalidate(self, prefix);
    }

    fn touch(&mut self) {
        let changes = self.global::<Models>().changes.clone();
        changes.update(self, |_, cx| cx.notify());
    }
}
