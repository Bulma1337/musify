//! What the engine and network speakers report.

use std::sync::Arc;

use musify_audio::api::{EngineCommand, EngineEvent, ErrorKind, PlaybackState};
use musify_cast::connect::SessionInfo;
use musify_cast::session::EndReason;

use super::{
    Effect, Listen, Message, Player, Provider, RepeatMode, Started, Target, Volume, base_key,
    sources,
};
use crate::model::{PlaybackEvent, Track, Tracks};
use crate::network::NetworkEvent;

/// Progress reports to the server (Jellyfin shows them in its session list).
const REPORT_EVERY_MS: u64 = 10_000;
/// After a seek, positions from before it are ignored for this long.
const SEEK_SETTLE_MS: i64 = 700;

/// A listen counts as a play after half the track or 4 minutes, and at least 30 seconds.
pub fn should_scrobble(played_ms: u64, duration_ms: u64) -> bool {
    played_ms >= 30_000 && played_ms >= (duration_ms / 2).min(240_000)
}

impl Player {
    /// An event of this computer's engine.
    pub fn engine_event(&mut self, event: EngineEvent) {
        self.event(event, Target::Local);
    }

    /// An event from the network speakers.
    pub fn network_event(&mut self, event: NetworkEvent) {
        match event {
            NetworkEvent::Devices(devices) => {
                self.speakers.devices = devices;
                self.revision += 1;
            }
            NetworkEvent::Scanning(active) => {
                self.speakers.scanning = active;
                self.revision += 1;
            }
            NetworkEvent::Engine(event) => self.event(event, Target::Network),
            NetworkEvent::SessionEnded(reason) => self.session_ended(&reason),
        }
    }

    fn event(&mut self, event: EngineEvent, from: Target) {
        // The other target only finishes what it played.
        if from != self.target && !matches!(event, EngineEvent::TrackEnded { .. }) {
            return;
        }
        match event {
            EngineEvent::TrackStarted {
                id,
                duration_ms,
                format,
                ..
            } => {
                let known = !format.codec.is_empty();
                self.track_started(id, duration_ms, from);
                self.source_format = known.then_some(format);
                self.revision += 1;
            }
            EngineEvent::Position {
                id,
                position_ms,
                duration_ms,
                ..
            } => self.position(&id, position_ms, duration_ms),
            EngineEvent::StateChanged { state } => self.state_changed(state),
            EngineEvent::Buffering { active } => {
                self.buffering = active;
                self.revision += 1;
            }
            EngineEvent::NeedNext { .. } => {
                self.skip_unplayable();
                self.sync_next(true);
                self.autoplay();
            }
            EngineEvent::TrackEnded {
                id,
                played_ms,
                completed,
            } => self.track_ended(id, played_ms, completed, from),
            EngineEvent::Error {
                id, kind, message, ..
            } => self.error(id.as_deref(), kind, message),
            EngineEvent::OutputChanged { format } => {
                self.output_format = Some(format);
                self.revision += 1;
            }
            EngineEvent::DeviceLost { .. } => self.message(Message::DeviceLost),
        }
    }

    fn track_started(&mut self, id: String, duration_ms: Option<u64>, from: Target) {
        let key: Arc<str> = base_key(&id).into();
        if self.pending.as_ref().is_some_and(|p| *p != key) {
            // The engine went on by itself just before the user started something else.
            return;
        }
        self.pending = None;
        self.next_id = None;
        let current = self.current().is_some_and(|c| c.key == key);
        if !current && !self.queue.advance_to(&key) {
            log::warn!("the engine plays something that is not in the queue");
            return;
        }
        self.loaded = Some(key);
        let Some(track) = self.track().cloned() else {
            return;
        };
        let provider = self.provider_of(&track);
        if let Some(provider) = &provider {
            let event = PlaybackEvent::Start {
                track_id: track.id.clone(),
                position_ms: 0,
            };
            self.effects.push(Effect::Report(provider.clone(), event));
        }
        let restarted = !current || id.contains('#');
        if restarted {
            self.position_ms = 0;
            self.last_report_ms = 0;
        }
        self.duration_ms = duration_ms.unwrap_or(track.duration_ms);
        self.buffering = false;
        self.seek = None;
        self.started.insert(
            (from, id),
            Started {
                track,
                at: self.env.now(),
                context: self.queue.context.clone(),
                provider,
            },
        );
        self.queue_changed();
        self.sync_next(false);
    }

    fn position(&mut self, id: &str, position_ms: u64, duration_ms: Option<u64>) {
        let Some(track) = self.current().filter(|c| &*c.key == base_key(id)) else {
            return;
        };
        let track = track.track.clone();
        if self.pending.is_some() {
            return;
        }
        if let Some((before, to, at)) = self.seek {
            let settled = self.env.now() - at > SEEK_SETTLE_MS;
            if !settled && position_ms.abs_diff(before) < position_ms.abs_diff(to) {
                return;
            }
            self.seek = None;
        }
        self.position_ms = position_ms;
        if let Some(duration) = duration_ms.filter(|&d| d != self.duration_ms) {
            self.duration_ms = duration;
            self.revision += 1;
        }
        self.progressed();
        let since = position_ms.checked_sub(self.last_report_ms);
        if since.is_none_or(|ms| ms >= REPORT_EVERY_MS) {
            self.last_report_ms = position_ms;
            if let Some(provider) = self.provider_of(&track) {
                let event = PlaybackEvent::Progress {
                    track_id: track.id.clone(),
                    position_ms,
                    paused: !self.playing,
                };
                self.effects.push(Effect::Report(provider, event));
            }
        }
    }

    fn state_changed(&mut self, state: PlaybackState) {
        match state {
            PlaybackState::Playing | PlaybackState::Paused => {
                let playing = state == PlaybackState::Playing && self.current().is_some();
                if self.playing != playing {
                    self.playing = playing;
                    self.transport_changed();
                }
            }
            // With a start under way this is about what played before.
            PlaybackState::Stopped if self.pending.is_none() => {
                self.loaded = None;
                self.next_id = None;
                self.playing = false;
                self.position_ms = 0;
                self.buffering = false;
                self.transport_changed();
            }
            PlaybackState::Stopped | PlaybackState::Idle | PlaybackState::Loading => {}
        }
    }

    /// The server a track belongs to, if it is the connected one.
    fn provider_of(&self, track: &Track) -> Option<Provider> {
        let provider = self.env.provider();
        provider.filter(|p| p.server().id == track.server_id)
    }

    fn track_ended(&mut self, id: String, played_ms: u64, completed: bool, from: Target) {
        let Some(started) = self.started.remove(&(from, id)) else {
            return;
        };
        let track = started.track;
        let counted = should_scrobble(played_ms, track.duration_ms);
        // The connection may be a new one by now; after a switch to another server it still is the
        // old server's track.
        if let Some(provider) = self.provider_of(&track).or(started.provider) {
            let stop = PlaybackEvent::Stop {
                track_id: track.id.clone(),
                position_ms: played_ms,
            };
            self.effects.push(Effect::Report(provider.clone(), stop));
            if counted {
                let scrobble = PlaybackEvent::Scrobble {
                    track_id: track.id.clone(),
                    played_at: self.env.now(),
                };
                self.effects.push(Effect::Report(provider, scrobble));
            }
        }
        self.effects.push(Effect::Listened(Listen {
            track,
            started_at: started.at,
            played_ms,
            completed,
            counted,
            context: started.context,
        }));
    }

    fn error(&mut self, id: Option<&str>, kind: ErrorKind, message: String) {
        let key = id.map(base_key);
        let title = |track: &Track| track.title.clone();
        let track = key.and_then(|key| {
            let current = self.current().filter(|c| &*c.key == key).cloned();
            let next = || self.queue.peek_next().filter(|n| &*n.key == key);
            current.or_else(next).map(|i| i.track)
        });
        self.message(match track {
            Some(track) if kind == ErrorKind::Server => Message::TrackUnavailable {
                title: title(&track),
            },
            Some(track) => Message::TrackUnplayable {
                title: title(&track),
                message,
            },
            None => Message::PlaybackError { message },
        });
        if key.is_some() && self.pending.as_deref() == key {
            // It will not start any more; the engine goes on with the next track or stops.
            self.pending = None;
        }
        if kind == ErrorKind::Network {
            // A failing stream may mean the server is gone: switch to offline mode if so.
            self.effects.push(Effect::CheckConnection);
        } else if id.is_some() && id == self.next_id.as_deref() {
            // The next track is gone from the server or broken: step over it. The engine asks for a
            // next track again and gets the one after.
            self.next_id = None;
            if self.queue.skip_upcoming(key.unwrap_or_default()) {
                self.queue_changed();
            }
        }
    }

    /// The end of the track is near and the next one has no source (offline, not downloaded): go on
    /// with the next one that has, if there is any.
    fn skip_unplayable(&mut self) {
        if self.queue.repeat == RepeatMode::One {
            return;
        }
        let mut queue = self.queue.clone();
        let mut skipped = None;
        for _ in 0..queue.manual_queue.len() + queue.order.len() {
            let Some(next) = queue.peek_next() else {
                return;
            };
            if sources::location(&*self.env, &next.track).is_some() {
                if let Some(title) = skipped {
                    self.queue = queue;
                    self.message(Message::TrackUnavailable { title });
                    self.queue_changed();
                }
                return;
            }
            if !queue.skip_upcoming(&next.key) {
                return;
            }
            skipped.get_or_insert_with(|| next.track.title.clone());
        }
    }

    /// When nothing follows, go on with similar tracks.
    fn autoplay(&mut self) {
        let wanted = self.env.settings().autoplay
            && self.autoplay_request.is_none()
            && self.queue.repeat == RepeatMode::Off
            && self.queue.peek_next().is_none();
        let Some(track) = self.track().filter(|_| wanted).cloned() else {
            return;
        };
        if let Some(provider) = self.provider_of(&track) {
            self.requests += 1;
            self.autoplay_request = Some(self.requests);
            self.effects.push(Effect::Autoplay {
                provider,
                track,
                request: self.requests,
            });
        }
    }

    /// The answer to `Effect::Autoplay` (empty if there was none).
    pub fn autoplay_loaded(&mut self, request: u64, tracks: Tracks) {
        if self.autoplay_request != Some(request) {
            return;
        }
        self.autoplay_request = None;
        if self.queue.append_recommendations(tracks) {
            self.edited_queue();
        }
    }

    // --- Network speakers --------------------------------------------------------------------------

    /// Plays on a network speaker from now on, continuing there at the current position.
    pub fn connect_speaker(&mut self, device_id: &str) {
        let active = self.speakers.active.as_ref();
        if self.speakers.connecting.is_some() || active.is_some_and(|a| a.device.id == device_id) {
            return;
        }
        self.speakers.connecting = Some(device_id.to_owned());
        self.ended_while_connecting = false;
        self.effects
            .push(Effect::ConnectSpeaker(device_id.to_owned()));
        self.revision += 1;
    }

    /// The outcome of `Effect::ConnectSpeaker`.
    pub fn speaker_connected(&mut self, result: Result<SessionInfo, String>) {
        let id = self.speakers.connecting.take();
        self.revision += 1;
        match result {
            Ok(info) => self.play_on_speaker(info),
            Err(e) => {
                log::info!("the speaker could not be connected: {e}");
                let device = self
                    .speakers
                    .devices
                    .iter()
                    .find(|d| Some(&d.id) == id.as_ref());
                let name = device.map(|d| d.name.clone()).unwrap_or_default();
                self.message(Message::SpeakerFailed { name });
                // The speaker before goes on playing, unless its session is over.
                if self.ended_while_connecting {
                    self.play_here(false);
                }
            }
        }
    }

    /// Back to this computer: stops the speaker and continues here at the same position.
    pub fn disconnect_speaker(&mut self) {
        self.play_here(self.playing);
    }

    fn play_on_speaker(&mut self, info: SessionInfo) {
        if self.target == Target::Local {
            // Kept when already set aside: `volume` is a speaker's then.
            self.local_volume.get_or_insert(self.volume);
            if self.loaded.is_some() {
                self.effects.push(Effect::Engine(EngineCommand::Stop));
            }
        }
        self.target = Target::Network;
        self.returning = false;
        self.forget_loaded();
        // The slider shows the speaker's own volume; one that doesn't report any keeps its level.
        if let Some(level) = info.volume {
            self.volume = Volume {
                level: level.clamp(0.0, 1.0),
                muted: false,
            };
        }
        self.speakers.active = Some(info);
        self.start_current();
        self.transport_changed();
    }

    fn play_here(&mut self, resume: bool) {
        if self.target == Target::Local {
            return;
        }
        self.target = Target::Local;
        self.returning = true;
        self.speakers.active = None;
        self.forget_loaded();
        self.playing = resume && self.current().is_some();
        self.effects.push(Effect::DisconnectSpeaker);
        self.transport_changed();
    }

    /// The speaker has stopped (`Effect::DisconnectSpeaker`): go on here.
    pub fn speaker_disconnected(&mut self) {
        if !std::mem::take(&mut self.returning) {
            return;
        }
        if let Some(volume) = self.local_volume.take() {
            self.volume = volume;
        }
        self.send_volume();
        self.start_current();
        self.transport_changed();
    }

    fn forget_loaded(&mut self) {
        self.loaded = None;
        self.pending = None;
        self.next_id = None;
        self.source_format = None;
        self.output_format = None;
    }

    fn session_ended(&mut self, reason: &EndReason) {
        if self.target == Target::Local {
            return;
        }
        if self.speakers.connecting.is_some() && *reason == EndReason::Closed {
            // Replaced by another speaker, if that one can be connected.
            self.ended_while_connecting = true;
            return;
        }
        let active = self.speakers.active.as_ref();
        let name = active.map(|a| a.device.name.clone()).unwrap_or_default();
        match reason {
            EndReason::Lost { message } => {
                log::info!("the speaker was lost: {message}");
                self.message(Message::SpeakerLost { name });
            }
            EndReason::TakenOver => self.message(Message::SpeakerTakenOver { name }),
            EndReason::Closed | EndReason::TurnedOff => {}
        }
        self.play_here(false);
    }
}
