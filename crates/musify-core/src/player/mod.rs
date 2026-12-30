//! Playback as one state machine.
//!
//! User actions and events of the audio engine (or of a network speaker) go in; state changes and
//! `Effect`s come out: commands to the engine, reports to the server, history entries, messages. The
//! owner carries the effects out in order. Nothing else changes playback, so user intent and engine
//! reports can never chase each other in a circle.

mod events;
mod queue;
pub mod remote;
pub mod resume;
mod save;
pub mod sources;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use musify_audio::api::{EngineCommand, OutputFormat, SourceFormat};
use musify_cast::NetworkDevice;
use musify_cast::connect::SessionInfo;
use musify_cast::session::RemoteCommand;
use serde::{Deserialize, Serialize};

pub use events::should_scrobble;
pub use queue::{ContextKind, PlayContext, Queue, QueueItem, RepeatMode, ShuffleMode};

use crate::model::{PlaybackEvent, SavedPlayQueue, StreamQuality, Track, Tracks};
use crate::persist::Persist;
use crate::player_shuffle::Random;
use crate::provider::MusicProvider;
use crate::settings::ShuffleAlgorithm;

pub type Provider = Arc<dyn MusicProvider>;

/// What the player needs to know about the rest of the app. Called on the UI thread: no blocking.
pub trait Environment: Send + Sync {
    fn provider(&self) -> Option<Provider>;
    /// The finished download of a track.
    fn local_path(&self, track: &Track) -> Option<PathBuf>;
    fn settings(&self) -> PlaybackSettings;
    /// Milliseconds since the epoch.
    fn now(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlaybackSettings {
    pub quality: StreamQuality,
    pub autoplay: bool,
    /// Save the queue on the server for other devices.
    pub sync_queue: bool,
    pub shuffle: ShuffleAlgorithm,
}

/// Something the owner of the player has to do, in this order.
pub enum Effect {
    /// To the engine of this computer.
    Engine(EngineCommand),
    /// To the connected network speaker.
    Speaker(RemoteCommand),
    /// Connect in the background, then call `speaker_connected`.
    ConnectSpeaker(String),
    /// End the speaker's session in the background, then call `speaker_disconnected`.
    DisconnectSpeaker,
    /// Tell the server, one report after the other (`io::run_ordered`).
    Report(Provider, PlaybackEvent),
    /// Save the queue on the server, in order with the reports.
    SaveQueue(Provider, SavedPlayQueue),
    /// A finished listen for the local history.
    Listened(Listen),
    /// Look for tracks to go on with (`remote::autoplay`), then call `autoplay_loaded`.
    Autoplay {
        provider: Provider,
        track: Arc<Track>,
        request: u64,
    },
    /// Look for recommendations (`remote::shuffle_plus`), then call `shuffle_plus_loaded`.
    ShufflePlus {
        provider: Provider,
        seeds: Tracks,
        request: u64,
    },
    /// The stream failed: maybe the server is gone (`Session::check_connection`).
    CheckConnection,
    Message(Message),
}

/// Something to tell the user (the UI has the texts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Offline and not downloaded, or gone from the server.
    TrackUnavailable {
        title: String,
    },
    TrackUnplayable {
        title: String,
        message: String,
    },
    PlaybackError {
        message: String,
    },
    DeviceLost,
    SpeakerFailed {
        name: String,
    },
    SpeakerLost {
        name: String,
    },
    SpeakerTakenOver {
        name: String,
    },
    /// The queue of another device (`client`, if known) was taken over.
    Resumed {
        client: Option<String>,
        playing: bool,
    },
}

/// A finished playback.
#[derive(Clone, Debug, PartialEq)]
pub struct Listen {
    pub track: Arc<Track>,
    pub started_at: i64,
    pub played_ms: u64,
    pub completed: bool,
    /// Long enough to count as a play.
    pub counted: bool,
    pub context: Option<PlayContext>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    /// 0…1 as on the slider.
    pub level: f64,
    pub muted: bool,
}

impl Volume {
    fn audible(self) -> f64 {
        if self.muted { 0.0 } else { self.level }
    }
}

/// Network speakers as the UI shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Speakers {
    pub devices: Vec<NetworkDevice>,
    pub scanning: bool,
    /// Connecting to this device (id).
    pub connecting: Option<String>,
    /// Playback runs on this device.
    pub active: Option<SessionInfo>,
}

/// Where playback runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Local,
    Network,
}

/// Permission to start what is being loaded, unless the user starts something else meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadTicket(u64);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaAction {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    SeekTo(u64),
    SeekBy(i64),
}

struct Started {
    track: Arc<Track>,
    at: i64,
    context: Option<PlayContext>,
    provider: Option<Provider>,
}

pub struct Player {
    env: Arc<dyn Environment>,
    persist: Persist,
    effects: Vec<Effect>,
    /// Counts every change except progress, so views know when to redraw.
    revision: u64,

    queue: Queue,
    playing: bool,
    position_ms: u64,
    duration_ms: u64,
    buffering: bool,
    volume: Volume,
    /// This computer's volume while `volume` is a network speaker's.
    local_volume: Option<Volume>,
    source_format: Option<SourceFormat>,
    output_format: Option<OutputFormat>,
    speakers: Speakers,

    target: Target,
    /// Queue key the engine has loaded (after a restart nothing is until the first play).
    loaded: Option<Arc<str>>,
    /// A `Play` the engine has not confirmed yet: what it reports about other tracks is old news.
    pending: Option<Arc<str>>,
    /// Engine id of the preloaded track.
    next_id: Option<String>,
    repeats: u64,
    /// The speaker is still being stopped; playback goes on here afterwards.
    returning: bool,
    /// The speaker's session ended while the next one was being connected.
    ended_while_connecting: bool,
    /// Tracks that started, by target and engine id, until they end.
    started: HashMap<(Target, String), Started>,
    last_report_ms: u64,
    /// The last seek (from, to, when): positions from before it may still arrive.
    seek: Option<(u64, u64, i64)>,

    /// Counts replacements of the queue: what was requested for an older one is dropped.
    generation: u64,
    autoplay_request: Option<u64>,
    shuffle_request: Option<u64>,
    requests: u64,
    /// Counts what the user starts, stops and seeks.
    activity: u64,
    last_ticket: u64,
    save: save::SaveState,
}

impl Player {
    /// Restores the queue, position and volume of the last run; nothing plays yet.
    pub fn new(env: Arc<dyn Environment>, persist: Persist) -> Self {
        let mut player = Self {
            env,
            persist,
            effects: Vec::new(),
            revision: 0,
            queue: Queue::default(),
            playing: false,
            position_ms: 0,
            duration_ms: 0,
            buffering: false,
            volume: Volume {
                level: 0.8,
                muted: false,
            },
            local_volume: None,
            source_format: None,
            output_format: None,
            speakers: Speakers::default(),
            target: Target::Local,
            loaded: None,
            pending: None,
            next_id: None,
            repeats: 0,
            returning: false,
            ended_while_connecting: false,
            started: HashMap::new(),
            last_report_ms: 0,
            seek: None,
            generation: 0,
            autoplay_request: None,
            shuffle_request: None,
            requests: 0,
            activity: 0,
            last_ticket: 0,
            save: save::SaveState::default(),
        };
        player.restore_saved();
        player.send_volume();
        player
    }

    /// What has to be done now. Call it after every other call.
    #[must_use]
    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    // --- State -----------------------------------------------------------------------------------

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn queue(&self) -> &Queue {
        &self.queue
    }

    pub fn current(&self) -> Option<&QueueItem> {
        self.queue.current()
    }

    pub fn track(&self) -> Option<&Arc<Track>> {
        self.queue.current().map(|c| &c.track)
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn is_buffering(&self) -> bool {
        self.buffering
    }

    pub fn position_ms(&self) -> u64 {
        self.position_ms
    }

    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    pub fn volume(&self) -> Volume {
        self.volume
    }

    /// What the file is, once the engine has opened it.
    pub fn source_format(&self) -> Option<&SourceFormat> {
        self.source_format.as_ref()
    }

    /// What reaches the output device.
    pub fn output_format(&self) -> Option<&OutputFormat> {
        self.output_format.as_ref()
    }

    pub fn speakers(&self) -> &Speakers {
        &self.speakers
    }

    /// The context is loaded, playing or paused.
    pub fn is_context_active(&self, kind: ContextKind, id: Option<&str>) -> bool {
        let context = self.queue.context.as_ref();
        context.is_some_and(|c| c.is_same(kind, id)) && self.current().is_some()
    }

    pub fn is_context_playing(&self, kind: ContextKind, id: Option<&str>) -> bool {
        self.playing && self.is_context_active(kind, id)
    }

    /// Whether `track` is the current one, for marks in lists.
    pub fn is_current_track(&self, server_id: &str, track_id: &str) -> bool {
        self.track()
            .is_some_and(|t| t.id == track_id && t.server_id == server_id)
    }

    // --- Starting something ----------------------------------------------------------------------

    /// The user wants to hear what still has to be loaded; the result goes to `play_loaded`.
    pub fn ticket(&mut self) -> LoadTicket {
        self.last_ticket += 1;
        LoadTicket(self.last_ticket)
    }

    /// A play button of an album, playlist …: pauses or continues if that is what plays. Otherwise
    /// its tracks have to be loaded for `play_loaded`.
    pub fn play_or_toggle(&mut self, context: &PlayContext) -> Option<LoadTicket> {
        if self.is_context_active(context.kind, context.id.as_deref()) {
            self.toggle_play();
            return None;
        }
        Some(self.ticket())
    }

    /// Starts loaded tracks, unless the user has started something else since. Without `start` it is
    /// the first track, or any while shuffle is on.
    pub fn play_loaded(
        &mut self,
        ticket: LoadTicket,
        tracks: Tracks,
        start: Option<usize>,
        context: PlayContext,
    ) {
        if ticket.0 != self.last_ticket || tracks.is_empty() {
            return;
        }
        let start = start.unwrap_or_else(|| match self.queue.shuffle {
            ShuffleMode::Off => 0,
            _ => random_index(&mut Random::from_entropy(), tracks.len()),
        });
        self.play_tracks(tracks, start, context);
    }

    pub fn play_tracks(&mut self, tracks: Tracks, start: usize, context: PlayContext) {
        if tracks.is_empty() {
            return;
        }
        let algorithm = self.env.settings().shuffle;
        self.queue.start(tracks, start, context, algorithm);
        self.replaced_queue();
        self.playing = true;
        self.start_from(0);
    }

    /// Replaces the queue, e.g. by the one another device saved on the server.
    pub fn restore_queue(
        &mut self,
        tracks: Tracks,
        index: usize,
        position_ms: u64,
        context: PlayContext,
        play: bool,
    ) {
        if tracks.is_empty() {
            return;
        }
        self.queue.restore(tracks, index, context);
        self.replaced_queue();
        self.playing = play;
        if play {
            self.start_from(position_ms);
        } else {
            self.set_position_of_new_track(position_ms);
            self.queue_changed();
        }
    }

    fn replaced_queue(&mut self) {
        self.generation += 1;
        self.autoplay_request = None;
        self.shuffle_request = None;
    }

    fn set_position_of_new_track(&mut self, position_ms: u64) {
        self.duration_ms = self.track().map_or(0, |t| t.duration_ms);
        self.position_ms = match self.duration_ms {
            0 => position_ms,
            duration => position_ms.min(duration),
        };
        self.seek = None;
    }

    /// The user moved on to another queue item.
    fn start_from(&mut self, position_ms: u64) {
        self.activity += 1;
        self.last_ticket += 1;
        self.set_position_of_new_track(position_ms);
        self.queue_changed();
        self.start_current();
    }

    /// Loads the current item at the current position into the engine or speaker.
    fn start_current(&mut self) {
        if self.returning {
            // Goes on once the speaker has stopped.
            return;
        }
        let Some(item) = self.queue.current().cloned() else {
            return;
        };
        let (start_ms, paused) = (self.position_ms, !self.playing);
        let command = match self.target {
            Target::Local => {
                sources::local_source(&*self.env, &item.key, &item.track, self.album()).map(
                    |track| {
                        Effect::Engine(EngineCommand::Play {
                            track,
                            start_ms,
                            paused,
                        })
                    },
                )
            }
            Target::Network => self.speakers.active.as_ref().and_then(|device| {
                let track = sources::remote_track(&*self.env, &item.key, &item.track, device)?;
                Some(Effect::Speaker(RemoteCommand::Play {
                    track,
                    start_ms,
                    paused,
                }))
            }),
        };
        self.next_id = None;
        let Some(command) = command else {
            // Offline and not downloaded: the engine must not go on with the track before under this
            // name. With nothing loaded there is nothing to stop.
            if self.loaded.take().is_some() {
                self.send_stop();
            }
            self.pending = None;
            self.playing = false;
            self.message(Message::TrackUnavailable {
                title: item.track.title.clone(),
            });
            self.transport_changed();
            return;
        };
        self.loaded = Some(item.key.clone());
        self.pending = Some(item.key);
        self.effects.push(command);
        self.sync_next(true);
    }

    /// Album playback: tracks of one album stay gapless and may use the album gain.
    fn album(&self) -> bool {
        let context = self.queue.context.as_ref();
        context.is_some_and(|c| c.kind == ContextKind::Album)
    }

    fn engine_has_current(&self) -> bool {
        self.loaded.is_some() && self.loaded.as_ref() == self.current().map(|c| &c.key)
    }

    /// Tells the engine what comes next, so it can preload it.
    fn sync_next(&mut self, force: bool) {
        if !self.engine_has_current() {
            // It gets the next track together with the current one.
            self.next_id = None;
            return;
        }
        let Some(item) = self.queue.peek_next() else {
            if self.next_id.take().is_some() || force {
                self.send_next(None);
            }
            return;
        };
        if !force && self.next_id.as_deref().map(base_key) == Some(&*item.key) {
            return;
        }
        let repeated = self.current().is_some_and(|c| c.key == item.key);
        let id = if repeated {
            self.repeats += 1;
            format!("{}#{}", item.key, self.repeats)
        } else {
            item.key.to_string()
        };
        // Without a source the engine still has to drop what it preloaded: that isn't next any more.
        self.send_next(Some((&id, &item.track)));
        self.next_id = self.has_source(&item.track).then_some(id);
    }

    fn has_source(&self, track: &Track) -> bool {
        sources::location(&*self.env, track).is_some()
    }

    fn send_next(&mut self, next: Option<(&str, &Track)>) {
        let effect = match self.target {
            Target::Local => Effect::Engine(EngineCommand::SetNext {
                track: next.and_then(|(id, track)| {
                    sources::local_source(&*self.env, id, track, self.album())
                }),
            }),
            Target::Network => Effect::Speaker(RemoteCommand::SetNext {
                track: next.and_then(|(id, track)| {
                    let device = self.speakers.active.as_ref()?;
                    sources::remote_track(&*self.env, id, track, device)
                }),
            }),
        };
        self.effects.push(effect);
    }

    fn send_volume(&mut self) {
        let volume = self.volume.audible();
        self.effects.push(match self.target {
            Target::Local => Effect::Engine(EngineCommand::SetVolume { volume }),
            Target::Network => Effect::Speaker(RemoteCommand::SetVolume { volume }),
        });
    }

    fn send_stop(&mut self) {
        self.effects.push(match self.target {
            Target::Local => Effect::Engine(EngineCommand::Stop),
            Target::Network => Effect::Speaker(RemoteCommand::Stop),
        });
    }

    fn send_playing(&mut self) {
        self.effects.push(match (self.target, self.playing) {
            (Target::Local, true) => Effect::Engine(EngineCommand::Resume),
            (Target::Local, false) => Effect::Engine(EngineCommand::Pause),
            (Target::Network, true) => Effect::Speaker(RemoteCommand::Resume),
            (Target::Network, false) => Effect::Speaker(RemoteCommand::Pause),
        });
    }

    fn message(&mut self, message: Message) {
        self.effects.push(Effect::Message(message));
    }

    // --- Transport -------------------------------------------------------------------------------

    pub fn toggle_play(&mut self) {
        self.set_playing(!self.playing);
    }

    pub fn set_playing(&mut self, playing: bool) {
        if playing == self.playing || self.current().is_none() {
            return;
        }
        self.activity += 1;
        self.playing = playing;
        if self.engine_has_current() {
            self.send_playing();
        } else if playing {
            // A restored or finished queue: load the track at its position.
            self.start_current();
        }
        self.transport_changed();
    }

    /// The user skips forward (always goes on, also with repeat-one).
    pub fn next(&mut self) {
        if self.current().is_none() {
            return;
        }
        if self.queue.next() {
            self.start_from(0);
        } else {
            self.seek(0);
            self.set_playing(false);
        }
    }

    pub fn previous(&mut self) {
        // Restarts the track unless it is within its first 3 seconds.
        if self.position_ms <= 3000 && self.queue.previous() {
            self.start_from(0);
        } else {
            self.seek(0);
        }
    }

    pub fn seek(&mut self, position_ms: u64) {
        if self.current().is_none() {
            return;
        }
        let to = match self.duration_ms {
            0 => position_ms,
            duration => position_ms.min(duration),
        };
        self.activity += 1;
        if self.engine_has_current() {
            self.seek = Some((self.position_ms, to, self.env.now()));
            self.effects.push(match self.target {
                Target::Local => Effect::Engine(EngineCommand::Seek { position_ms: to }),
                Target::Network => Effect::Speaker(RemoteCommand::Seek { position_ms: to }),
            });
        }
        self.position_ms = to;
        self.transport_changed();
    }

    /// Media keys, the system's media overlay and the taskbar buttons.
    pub fn media_action(&mut self, action: MediaAction) {
        match action {
            MediaAction::Play => self.set_playing(true),
            MediaAction::Pause | MediaAction::Stop => self.set_playing(false),
            MediaAction::Toggle => self.toggle_play(),
            MediaAction::Next => self.next(),
            MediaAction::Previous => self.previous(),
            MediaAction::SeekTo(position) => self.seek(position),
            MediaAction::SeekBy(offset) => {
                self.seek(self.position_ms.saturating_add_signed(offset))
            }
        }
    }

    pub fn set_volume(&mut self, level: f64) {
        self.volume = Volume {
            level: level.clamp(0.0, 1.0),
            muted: false,
        };
        self.send_volume();
        self.queue_changed();
    }

    pub fn toggle_mute(&mut self) {
        self.volume.muted = !self.volume.muted;
        self.send_volume();
        self.queue_changed();
    }

    // --- Queue -----------------------------------------------------------------------------------

    pub fn cycle_repeat(&mut self) {
        self.queue.cycle_repeat();
        self.edited_queue();
    }

    /// The shuffle button: off → shuffle → Shuffle+ (once its recommendations are there) → off.
    pub fn cycle_shuffle(&mut self) {
        let next = match self.queue.shuffle {
            ShuffleMode::Off => ShuffleMode::Shuffle,
            ShuffleMode::Smart => ShuffleMode::Off,
            ShuffleMode::Shuffle => {
                let provider = self.env.provider();
                let Some(provider) = provider.filter(|p| p.capabilities().similar_tracks) else {
                    return self.set_shuffle(ShuffleMode::Off);
                };
                if self.shuffle_request.is_some() {
                    // Pressed again before the recommendations came: no Shuffle+ after all.
                    return self.set_shuffle(ShuffleMode::Off);
                }
                let originals: Tracks = self.queue.originals().map(|i| i.track.clone()).collect();
                let seeds = sample(originals, 3);
                self.requests += 1;
                self.shuffle_request = Some(self.requests);
                self.effects.push(Effect::ShufflePlus {
                    provider,
                    seeds,
                    request: self.requests,
                });
                return;
            }
        };
        self.set_shuffle(next);
    }

    pub fn shuffle_plus_loaded(&mut self, request: u64, tracks: Tracks) {
        if self.shuffle_request == Some(request) {
            let algorithm = self.env.settings().shuffle;
            self.shuffle_request = None;
            self.queue
                .set_shuffle(ShuffleMode::Smart, tracks, algorithm);
            self.edited_queue();
        }
    }

    /// Shuffle on or off (Shuffle+ needs `cycle_shuffle`).
    pub fn set_shuffle(&mut self, mode: ShuffleMode) {
        let algorithm = self.env.settings().shuffle;
        self.shuffle_request = None;
        self.queue.set_shuffle(mode, Vec::new(), algorithm);
        self.edited_queue();
    }

    pub fn add_to_queue(&mut self, tracks: Tracks) {
        self.queue.add_to_queue(tracks);
        self.edited_queue();
    }

    pub fn play_next(&mut self, tracks: Tracks) {
        self.queue.play_next(tracks);
        self.edited_queue();
    }

    /// Reorders the tracks queued by hand; `to` is an insertion index in the list as it is.
    pub fn move_manual(&mut self, from: &[usize], to: usize) {
        self.queue.move_manual(from, to);
        self.edited_queue();
    }

    /// Reorders the upcoming tracks of the context (indices as in `Queue::upcoming`).
    pub fn move_upcoming(&mut self, from: &[usize], to: usize) {
        self.queue.move_upcoming(from, to);
        self.edited_queue();
    }

    pub fn remove_from_queue(&mut self, keys: &[Arc<str>]) {
        self.queue.remove(keys);
        self.edited_queue();
    }

    pub fn clear_manual_queue(&mut self) {
        self.queue.clear_manual();
        self.edited_queue();
    }

    /// Plays a queued item now, skipping everything before it.
    pub fn jump_to(&mut self, key: &str) {
        if self.queue.jump_to(key) {
            self.playing = true;
            self.start_from(0);
        }
    }

    /// Stops and empties the queue (another server, signed out).
    pub fn reset_queue(&mut self) {
        if self.loaded.take().is_some() {
            self.send_stop();
        }
        self.pending = None;
        self.next_id = None;
        self.queue.clear();
        self.replaced_queue();
        self.last_ticket += 1;
        self.playing = false;
        self.buffering = false;
        self.source_format = None;
        self.set_position_of_new_track(0);
        self.queue_changed();
    }

    /// The user changed what comes next.
    fn edited_queue(&mut self) {
        self.queue_changed();
        self.sync_next(false);
    }
}

/// Engine ids are queue keys; repeats of the same entry get a `#n` suffix.
fn base_key(id: &str) -> &str {
    id.split('#').next().unwrap_or(id)
}

fn random_index(random: &mut Random, len: usize) -> usize {
    ((random.next_f64() * len as f64) as usize).min(len.saturating_sub(1))
}

/// `count` random ones of `tracks`.
fn sample(mut tracks: Tracks, count: usize) -> Tracks {
    let mut random = Random::from_entropy();
    let count = count.min(tracks.len());
    for i in 0..count {
        let other = i + random_index(&mut random, tracks.len() - i);
        tracks.swap(i, other);
    }
    tracks.truncate(count);
    tracks
}

#[cfg(test)]
mod tests;
