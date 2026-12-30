//! The player of `musify-core`, connected to the engine, the network speakers and the server.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui::{App, Context, Task};
use musify_core::downloads::Downloads;
use musify_core::history::recorder::{PlayInfo, PlaybackContextInfo, record_play};
use musify_core::i18n::{Arg, t, t_with};
use musify_core::io;
use musify_core::model::Track;
use musify_core::player::{
    Effect, Environment, Listen, Message, PlaybackSettings, Player, Provider, remote,
};
use musify_core::session::Session;
use musify_core::settings::Settings;
use musify_ui::{toast, toast_error};
use parking_lot::RwLock;

use super::{AppState as _, Models, Progress, Services, background};

/// Shared with the player's environment.
pub(super) type SharedPlaybackSettings = Arc<RwLock<PlaybackSettings>>;

struct AppEnvironment {
    session: Session,
    downloads: Downloads,
    settings: SharedPlaybackSettings,
}

impl Environment for AppEnvironment {
    fn provider(&self) -> Option<Provider> {
        self.session.state().provider.clone()
    }

    fn local_path(&self, track: &Track) -> Option<PathBuf> {
        self.downloads.local_path(&track.server_id, &track.id)
    }

    fn settings(&self) -> PlaybackSettings {
        *self.settings.read()
    }
}

static PLAYBACK_SETTINGS: OnceLock<SharedPlaybackSettings> = OnceLock::new();

fn playback_settings(settings: &Settings) -> PlaybackSettings {
    PlaybackSettings {
        quality: settings.streaming_quality.quality(),
        autoplay: settings.autoplay,
        sync_queue: settings.sync_play_queue,
        shuffle: settings.shuffle_algorithm,
    }
}

/// Hands changed settings to the player.
pub(super) fn apply_settings(settings: &Settings) {
    if let Some(shared) = PLAYBACK_SETTINGS.get() {
        *shared.write() = playback_settings(settings);
    }
}

pub(super) fn new_player(services: &Services, settings: &Settings) -> Player {
    let shared = PLAYBACK_SETTINGS.get_or_init(SharedPlaybackSettings::default);
    apply_settings(settings);
    let environment = AppEnvironment {
        session: services.session.clone(),
        downloads: services.downloads.clone(),
        settings: shared.clone(),
    };
    Player::new(Arc::new(environment), services.persist.clone())
}

pub struct PlayerModel {
    player: Player,
    /// Waits for the next save of the queue, and when that is.
    saving: Option<(i64, Task<()>)>,
    /// Asking the server for a newer queue right now.
    checking: bool,
}

impl PlayerModel {
    pub(super) fn new(player: Player) -> Self {
        Self {
            player,
            saving: None,
            checking: false,
        }
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        let Some(due) = self.player.next_save() else {
            self.saving = None;
            return;
        };
        if self.saving.as_ref().is_some_and(|(at, _)| *at == due) {
            return;
        }
        let wait = (due - chrono::Utc::now().timestamp_millis()).max(0) as u64;
        // A little later than asked for, so that it really is due then.
        let wait = Duration::from_millis(wait + 5);
        let task = cx.spawn(async move |_, cx| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| cx.update_player(Player::save_if_due));
        });
        self.saving = Some((due, task));
    }
}

/// Whether to ask the server for a newer queue now; ends with `finish_remote_check`.
pub(super) fn claim_remote_check(cx: &mut App) -> bool {
    let model = cx.global::<Models>().player.clone();
    model.update(cx, |model, _| !std::mem::replace(&mut model.checking, true))
}

pub(super) fn finish_remote_check(cx: &mut App) {
    let model = cx.global::<Models>().player.clone();
    model.update(cx, |model, _| model.checking = false);
}

pub(super) fn update<R>(cx: &mut App, change: impl FnOnce(&mut Player) -> R) -> R {
    let models = cx.global::<Models>().clone();
    let (result, effects, progress) = models.player.update(cx, |model, cx| {
        let before = model.player.revision();
        let result = change(&mut model.player);
        let effects = model.player.take_effects();
        if model.player.revision() != before {
            cx.notify();
        }
        model.schedule_save(cx);
        let progress = Progress {
            position_ms: model.player.position_ms(),
            duration_ms: model.player.duration_ms(),
        };
        (result, effects, progress)
    });
    if *models.progress.read(cx) != progress {
        models.progress.write(cx, progress);
    }
    for effect in effects {
        carry_out(effect, &models.services, cx);
    }
    result
}

fn carry_out(effect: Effect, services: &Services, cx: &mut App) {
    match effect {
        Effect::Engine(command) => services.engine.send(command),
        Effect::Speaker(command) => services.network.send(command),
        Effect::ConnectSpeaker(id) => {
            let network = services.network.clone();
            background(
                cx,
                move || network.connect(&id),
                |result, cx| cx.update_player(|player| player.speaker_connected(result)),
            );
        }
        Effect::DisconnectSpeaker => {
            let network = services.network.clone();
            background(
                cx,
                move || network.disconnect(),
                |(), cx| cx.update_player(Player::speaker_disconnected),
            );
        }
        Effect::Report(provider, event) => io::run_ordered(move || {
            if let Err(e) = provider.report_playback(&event) {
                log::info!("a playback report failed: {e}");
            }
        }),
        Effect::SaveQueue(provider, queue) => io::run_ordered(move || {
            if let Err(e) = provider.save_play_queue(&queue) {
                log::info!("saving the queue on the server failed: {e}");
            }
        }),
        Effect::Listened(listen) => record(listen, services, cx),
        Effect::Autoplay {
            provider,
            track,
            request,
        } => background(
            cx,
            move || {
                remote::autoplay(&*provider, &track).unwrap_or_else(|e| {
                    log::info!("no autoplay: {e}");
                    Vec::new()
                })
            },
            move |tracks, cx| {
                cx.update_player(|player| player.autoplay_loaded(request, tracks));
            },
        ),
        Effect::ShufflePlus {
            provider,
            seeds,
            request,
        } => background(
            cx,
            move || remote::shuffle_plus(&*provider, &seeds),
            move |tracks, cx| {
                cx.update_player(|player| player.shuffle_plus_loaded(request, tracks));
            },
        ),
        Effect::CheckConnection => {
            let session = services.session.clone();
            io::run(move || session.check_connection());
        }
        Effect::Message(message) => tell(message, cx),
    }
}

fn record(listen: Listen, services: &Services, cx: &mut App) {
    let history = services.history.clone();
    background(
        cx,
        move || {
            let info = PlayInfo {
                started_at: listen.started_at,
                played_ms: listen.played_ms,
                completed: listen.completed,
                counted: listen.counted,
                context: listen
                    .context
                    .map(|context| PlaybackContextInfo {
                        kind: Some(context.kind.name().to_owned()),
                        id: context.id,
                    })
                    .unwrap_or_default(),
                tz_offset_min: None,
            };
            record_play(&history, &listen.track, &info);
        },
        |(), cx| cx.invalidate("history/"),
    );
}

fn tell(message: Message, cx: &mut App) {
    let named = |key: &str, name: String| t_with(key, &[("name", Arg::from(name))]);
    let text = match message {
        Message::TrackUnavailable { title } => {
            t_with("player.trackUnavailable", &[("title", title.into())])
        }
        Message::TrackUnplayable { title, message } => t_with(
            "player.trackUnplayable",
            &[("title", title.into()), ("message", message.into())],
        ),
        Message::PlaybackError { message } => {
            t_with("player.playbackError", &[("message", message.into())])
        }
        Message::DeviceLost => t("player.deviceLost"),
        Message::SpeakerFailed { name } => named("output.network.connectFailed", name),
        Message::SpeakerLost { name } => named("output.network.lost", name),
        Message::SpeakerTakenOver { name } => named("output.network.takenOver", name),
        Message::Resumed { client, playing } => {
            let text = match client {
                Some(client) => {
                    let key = if playing {
                        "player.resumedFrom"
                    } else {
                        "player.loadedFrom"
                    };
                    t_with(key, &[("client", client.into())])
                }
                None => t(if playing {
                    "player.resumed"
                } else {
                    "player.loaded"
                }),
            };
            return toast(text, cx);
        }
    };
    toast_error(text, cx);
}
