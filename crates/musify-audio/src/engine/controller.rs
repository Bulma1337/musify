//! Control thread: turns commands into playback, owns the tracks (current/next), their decoding
//! workers and the output pipeline, and translates worker/mixer/output events into `EngineEvent`s.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select};

use super::gain::track_gain;
use super::mixer::{MixSlot, MixerEvent, MixerMsg};
use super::pipeline::{Pipeline, PipelineSettings};
use super::{EngineInit, OutputFactory};
use crate::api::{
    CrossfadeConfig, DspConfig, EngineCommand, EngineEvent, ErrorKind, NormalizationConfig,
    OutputConfig, PlaybackState, SourceFormat, SourceLocation, SpectrumFrame, TrackId, TrackSource,
    Transition,
};
use crate::decode::{DecodeError, DecodedInfo, TrackWorker, TrackWorkerConfig, WorkerEvent};
use crate::dsp::volume_to_gain;
use crate::output::{OutputEvent, SourceSpec};
use crate::source::{SourceError, SourceEvent, SourceManager};

/// Decoded audio buffered per track.
const RING_SECONDS: f64 = 2.0;
/// Ask the UI for the next track this long before the current one ends.
const NEED_NEXT_BEFORE_MS: u64 = 20_000;
/// Longest wait for the device to play out its buffers before it is reopened at a track boundary.
const MAX_DRAIN_WAIT: Duration = Duration::from_millis(250);
/// How often a stream that fails by itself is reopened before playback pauses. Failures further
/// apart than the window do not add up.
const MAX_OUTPUT_RETRIES: u32 = 3;
const OUTPUT_RETRY_WINDOW: Duration = Duration::from_secs(30);

struct Track {
    source: TrackSource,
    /// Mixer slot currently playing this track (changes on seek; 0 = not opened yet).
    slot: u64,
    worker: Option<TrackWorker>,
    info: Option<DecodedInfo>,
    /// Frames played in earlier slots of this track (before seeks).
    played_before: u64,
    /// Position the current slot started at.
    slot_start_ms: u64,
    position_ms: u64,
    gain: f64,
    started: bool,
    /// Took over at a gapless boundary: until it starts, the app still sees the track before it as
    /// the current one, and the end of that one may still be queued for the device.
    promoted: bool,
    need_next_sent: bool,
}

impl Track {
    /// A track without a decoding worker and a mixer slot.
    fn unloaded(source: TrackSource, start_ms: u64) -> Self {
        Self {
            source,
            slot: 0,
            worker: None,
            info: None,
            played_before: 0,
            slot_start_ms: start_ms,
            position_ms: start_ms,
            gain: 1.0,
            started: false,
            promoted: false,
            need_next_sent: false,
        }
    }

    fn duration_ms(&self) -> Option<u64> {
        self.info
            .as_ref()
            .and_then(|i| i.duration_ms)
            .or(self.source.duration_hint_ms)
    }
}

fn hint_for(location: &SourceLocation) -> Option<String> {
    match location {
        SourceLocation::Http { container_hint, .. } => container_hint.clone(),
        SourceLocation::Local { path } => {
            path.extension().map(|e| e.to_string_lossy().to_lowercase())
        }
    }
}

fn error_kind(error: &DecodeError) -> ErrorKind {
    fn source_kind(error: &SourceError) -> ErrorKind {
        match error {
            SourceError::Network(_) | SourceError::Http(_) => ErrorKind::Network,
            SourceError::Server(_) => ErrorKind::Server,
            SourceError::Io(_) | SourceError::Cancelled => ErrorKind::Io,
        }
    }
    match error {
        DecodeError::Unsupported(_) => ErrorKind::UnsupportedFormat,
        DecodeError::Decode(_) => ErrorKind::Decode,
        DecodeError::Source(e) => source_kind(e),
        // Download failures reach the decoder as I/O errors wrapping the source error.
        DecodeError::Io(e) => e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<SourceError>())
            .map_or(ErrorKind::Io, source_kind),
    }
}

/// Identifies what a track is read from (for not retrying a source that just failed).
fn location_key(location: &SourceLocation) -> String {
    match location {
        SourceLocation::Http { cache_key, .. } => format!("http:{cache_key}"),
        SourceLocation::Local { path } => format!("file:{}", path.display()),
    }
}

fn unknown_format() -> SourceFormat {
    SourceFormat {
        codec: String::new(),
        sample_rate: 0,
        bits_per_sample: None,
        channels: 2,
        bitrate_kbps: None,
        lossless: false,
        float: false,
    }
}

/// Length of a track at the device rate `rate`, for placing the crossfade. Streams without a declared
/// length (transcodes) use the server's duration, like `Track::duration_ms`; the mixer replaces it
/// with the real end once everything is decoded.
fn total_frames(info: &DecodedInfo, hint_ms: Option<u64>, rate: u64) -> Option<u64> {
    match (info.n_frames, info.format.sample_rate) {
        (Some(n), src) if src > 0 => Some(n * rate / u64::from(src)),
        _ => info
            .duration_ms
            .or(hint_ms.filter(|&ms| ms > 0))
            .map(|ms| ms * rate / 1000),
    }
}

/// What an exclusive stream has to carry for a decoded track.
fn spec_of(format: &SourceFormat) -> SourceSpec {
    SourceSpec {
        sample_rate: format.sample_rate,
        bits: if format.lossless {
            format.bits_per_sample
        } else {
            None
        },
        float: format.float,
    }
}

/// The next track needs the device at another rate or format (exclusive mode): it is started on a
/// reopened device once the current track has been played out completely.
struct PendingReopen {
    token: u64,
    spec: SourceSpec,
}

struct Controller {
    factory: Box<dyn OutputFactory>,
    sources: Arc<SourceManager>,
    events: Sender<EngineEvent>,
    spectrum: Sender<SpectrumFrame>,
    sample_rate: Arc<AtomicU32>,
    worker_tx: Sender<WorkerEvent>,
    mixer_tx: Sender<MixerEvent>,
    output_tx: Sender<OutputEvent>,

    dsp: DspConfig,
    volume: f64,
    normalization: NormalizationConfig,
    crossfade: CrossfadeConfig,
    output: OutputConfig,
    spectrum_on: bool,

    pipeline: Option<Pipeline>,
    current: Option<Track>,
    next: Option<Track>,
    /// Tracks replaced by a manual switch whose mixer slot has not reported `Ended` yet.
    retired: HashMap<u64, Track>,
    /// Old slots of the current track after a seek → frames still to be credited to it.
    seek_slots: HashMap<u64, TrackId>,
    /// Exclusive stream already requested for the current track (avoids reopen loops on fallback).
    exclusive_attempt: Option<SourceSpec>,
    /// Set while `next` waits for the device; it is not in the mixer then.
    pending_reopen: Option<PendingReopen>,
    /// Source of a next track that failed to open while the current one plays. Setting it as next
    /// again is ignored until another track plays, so a broken track cannot loop (error → NeedNext
    /// → the same track → error …).
    failed_next: Option<String>,
    /// Failures of the output stream in a row and the time of the last one.
    output_failures: u32,
    last_output_failure: Option<Instant>,
    drain_tokens: u64,
    state: PlaybackState,
    paused: bool,
    slot_counter: u64,
}

pub(super) fn run(
    init: EngineInit,
    sources: Arc<SourceManager>,
    source_rx: Receiver<SourceEvent>,
    commands: Receiver<EngineCommand>,
    events: Sender<EngineEvent>,
    spectrum: Sender<SpectrumFrame>,
    sample_rate: Arc<AtomicU32>,
) {
    let (worker_tx, worker_rx) = crossbeam_channel::unbounded();
    let (mixer_tx, mixer_rx) = crossbeam_channel::unbounded();
    let (output_tx, output_rx) = crossbeam_channel::unbounded();

    let mut c = Controller::new(
        init.output,
        sources,
        events,
        spectrum,
        sample_rate,
        worker_tx,
        mixer_tx,
        output_tx,
    );

    loop {
        select! {
            recv(commands) -> cmd => match cmd {
                Ok(EngineCommand::Shutdown) | Err(_) => break,
                Ok(cmd) => c.command(cmd),
            },
            recv(worker_rx) -> ev => if let Ok(ev) = ev { c.worker_event(ev) },
            recv(mixer_rx) -> ev => if let Ok(ev) = ev { c.mixer_event(ev) },
            recv(output_rx) -> ev => if let Ok(ev) = ev { c.output_event(ev) },
            // Buffering is detected by the mixer; source events are informational for now.
            recv(source_rx) -> _ev => {},
        }
    }
    c.pipeline = None;
    c.current = None;
    c.next = None;
}

impl Controller {
    #[allow(clippy::too_many_arguments)]
    fn new(
        factory: Box<dyn OutputFactory>,
        sources: Arc<SourceManager>,
        events: Sender<EngineEvent>,
        spectrum: Sender<SpectrumFrame>,
        sample_rate: Arc<AtomicU32>,
        worker_tx: Sender<WorkerEvent>,
        mixer_tx: Sender<MixerEvent>,
        output_tx: Sender<OutputEvent>,
    ) -> Self {
        Self {
            factory,
            sources,
            events,
            spectrum,
            sample_rate,
            worker_tx,
            mixer_tx,
            output_tx,
            dsp: DspConfig::default(),
            volume: 1.0,
            normalization: NormalizationConfig::default(),
            crossfade: CrossfadeConfig::default(),
            output: OutputConfig::default(),
            spectrum_on: false,
            pipeline: None,
            current: None,
            next: None,
            retired: HashMap::new(),
            seek_slots: HashMap::new(),
            exclusive_attempt: None,
            pending_reopen: None,
            failed_next: None,
            output_failures: 0,
            last_output_failure: None,
            drain_tokens: 0,
            state: PlaybackState::Idle,
            paused: false,
            slot_counter: 0,
        }
    }

    fn emit(&self, event: EngineEvent) {
        let _ = self.events.send(event);
    }

    fn rate(&self) -> u32 {
        self.pipeline
            .as_ref()
            .map(|p| p.rate)
            .unwrap_or_else(|| self.sample_rate.load(Ordering::Relaxed))
            .max(1)
    }

    fn frames_to_ms(&self, frames: u64) -> u64 {
        frames * 1000 / u64::from(self.rate())
    }

    fn send(&self, msg: MixerMsg) {
        if let Some(p) = &self.pipeline {
            p.send(msg);
        }
    }

    fn set_state(&mut self, state: PlaybackState) {
        if self.state != state {
            self.state = state;
            self.emit(EngineEvent::StateChanged { state });
        }
    }

    // --------------------------------------------------------------------------------------------
    // Pipeline
    // --------------------------------------------------------------------------------------------

    /// Exclusive mode follows the setting alone: with DSP or volume active the device still runs at
    /// the track's native rate, the output is just not bit-perfect then.
    fn wants_exclusive(&self) -> bool {
        self.output.exclusive
    }

    fn current_spec(&self) -> Option<SourceSpec> {
        self.current
            .as_ref()
            .and_then(|t| t.info.as_ref())
            .map(|i| spec_of(&i.format))
            .filter(|s| s.sample_rate > 0)
    }

    /// Whether the open exclusive stream differs from what `spec` would get (rate or format).
    fn needs_reopen_for(&mut self, spec: &SourceSpec) -> bool {
        if !self.wants_exclusive() || spec.sample_rate == 0 {
            return false;
        }
        let Some((rate, format)) = self
            .pipeline
            .as_ref()
            .map(|p| (p.rate, p.format.sample_format))
        else {
            return false;
        };
        match self.factory.exclusive_format_for(&self.output, spec) {
            Some((want_rate, want_format)) => want_rate != rate || Some(want_format) != format,
            // Capabilities unknown: open at the native rate and let the device negotiate.
            None => spec.sample_rate != rate,
        }
    }

    fn build_pipeline(&mut self, exclusive_source: Option<SourceSpec>) -> bool {
        // Release the device before opening it again (exclusive mode needs that).
        self.pipeline = None;
        let output = OutputConfig {
            device_id: self.output.device_id.clone(),
            exclusive: self.wants_exclusive(),
        };
        let settings = PipelineSettings {
            output: &output,
            exclusive_source,
            dsp: &self.dsp,
            volume_gain: volume_to_gain(self.volume),
            crossfade_frames_ms: self.crossfade.duration_ms,
            skip_same_album: self.crossfade.skip_same_album,
        };
        match Pipeline::build(
            self.factory.as_mut(),
            settings,
            self.mixer_tx.clone(),
            self.output_tx.clone(),
            self.spectrum.clone(),
        ) {
            Ok(mut pipeline) => {
                self.sample_rate.store(pipeline.rate, Ordering::Relaxed);
                pipeline
                    .meters
                    .tap_enabled
                    .store(self.spectrum_on, Ordering::Relaxed);
                if self.paused {
                    pipeline.pause();
                }
                self.pipeline = Some(pipeline);
                self.emit_output_format();
                true
            }
            Err(error) => {
                self.emit(EngineEvent::Error {
                    id: None,
                    kind: ErrorKind::Output,
                    message: error.to_string(),
                    recoverable: true,
                });
                false
            }
        }
    }

    fn emit_output_format(&self) {
        let Some(p) = &self.pipeline else { return };
        let mut format = p.format.clone();
        let source = self.current_spec();
        format.source_rate = source.map(|s| s.sample_rate);
        format.resampled = source.is_some_and(|s| s.sample_rate != format.sample_rate);
        let unity_gain = self
            .current
            .as_ref()
            .is_none_or(|t| (t.gain - 1.0).abs() < 1e-12);
        let carried = match (source, format.sample_format) {
            (Some(s), Some(f)) => f.carries(s.bits, s.float),
            (None, Some(f)) => !f.is_float() && f.valid_bits() >= 24,
            _ => false,
        };
        format.bit_perfect = format.exclusive
            && !format.resampled
            && carried
            && self.dsp.is_bypass()
            && self.volume >= 1.0
            && unity_gain;
        self.emit(EngineEvent::OutputChanged { format });
    }

    /// Rebuilds the output (device change, output settings, exclusive rate) and resumes the current
    /// track at its position.
    fn rebuild(&mut self, exclusive_source: Option<SourceSpec>) {
        self.pending_reopen = None;
        self.retired.clear();
        self.seek_slots.clear();
        if !self.build_pipeline(exclusive_source) {
            self.pause_without_output();
            return;
        }
        let next = self.next.take().map(|n| n.source);
        if let Some(mut track) = self.current.take() {
            track.played_before +=
                self.ms_to_frames(track.position_ms.saturating_sub(track.slot_start_ms));
            self.restart_slot(track);
        }
        if let Some(source) = next {
            self.set_next(Some(source));
        }
    }

    /// The output cannot be opened (any more): keeps the tracks and the position and pauses. Resume
    /// tries the output again (`set_paused`).
    fn pause_without_output(&mut self) {
        self.pipeline = None;
        self.pending_reopen = None;
        self.seek_slots.clear();
        if self.current.is_none() {
            self.promote_next();
        }
        for track in [self.current.as_mut(), self.next.as_mut()]
            .into_iter()
            .flatten()
        {
            track.worker = None;
        }
        if self.current.is_some() {
            self.paused = true;
            self.set_state(PlaybackState::Paused);
        } else if self.state != PlaybackState::Idle {
            self.set_state(PlaybackState::Stopped);
        }
    }

    fn ms_to_frames(&self, ms: u64) -> u64 {
        ms * u64::from(self.rate()) / 1000
    }

    // --------------------------------------------------------------------------------------------
    // Tracks
    // --------------------------------------------------------------------------------------------

    /// Spawns a decoding worker for `source` at `start_ms` and returns the mixer slot for it.
    fn spawn_slot(
        &mut self,
        source: &TrackSource,
        start_ms: u64,
        gain: f64,
    ) -> Option<(u64, TrackWorker, MixSlot)> {
        let rate = self.pipeline.as_ref()?.rate;
        self.slot_counter += 1;
        let slot = self.slot_counter;
        let sources = self.sources.clone();
        let location = source.location.clone();
        let open = Box::new(move || sources.open(&location, start_ms));
        let config = TrackWorkerConfig {
            dst_rate: rate,
            ring_frames: (f64::from(rate) * RING_SECONDS) as usize,
            start_ms,
        };
        let (worker, ring) = TrackWorker::spawn(
            slot.to_string(),
            open,
            hint_for(&source.location),
            config,
            self.worker_tx.clone(),
        );
        let mix = MixSlot {
            id: slot,
            ring,
            album_key: source.album_key.clone(),
            gain,
        };
        Some((slot, worker, mix))
    }

    fn gain_for(&self, source: &TrackSource, info: Option<&DecodedInfo>) -> f64 {
        track_gain(
            &self.normalization,
            source.gain.as_ref(),
            info.and_then(|i| i.tag_gain.as_ref()),
            source.album_key.is_some(),
        )
    }

    fn new_track(&mut self, source: TrackSource, start_ms: u64) -> Option<(Track, MixSlot)> {
        let gain = self.gain_for(&source, None);
        let (slot, worker, mix) = self.spawn_slot(&source, start_ms, gain)?;
        let track = Track {
            slot,
            worker: Some(worker),
            gain,
            ..Track::unloaded(source, start_ms)
        };
        Some((track, mix))
    }

    /// Replays an already started track from its position in a fresh slot (seek, pipeline rebuild).
    fn restart_slot(&mut self, mut track: Track) {
        let start = track.position_ms;
        let Some((slot, worker, mix)) = self.spawn_slot(&track.source.clone(), start, track.gain)
        else {
            return;
        };
        track.slot = slot;
        track.worker = Some(worker);
        track.slot_start_ms = start;
        track.promoted = false;
        self.current = Some(track);
        self.send(MixerMsg::Play(mix));
    }

    /// `instead` is the track played or queued in its place.
    fn drop_next(&mut self, instead: Option<&TrackSource>) {
        self.pending_reopen = None;
        let Some(next) = self.next.take() else { return };
        self.send(MixerMsg::Remove(next.slot));
        // Don't download the rest of a superseded track in the background. The same track played
        // or queued again goes on with what is there.
        if let SourceLocation::Http { cache_key, .. } = &next.source.location
            && instead
                .is_none_or(|s| location_key(&s.location) != location_key(&next.source.location))
        {
            self.sources.cancel_prefetch(cache_key);
        }
    }

    /// The current track is done. Its `TrackEnded` follows when the mixer reports the end of the
    /// slot; without a pipeline it is sent right away.
    fn retire_current(&mut self) {
        let Some(track) = self.current.take() else {
            return;
        };
        if self.pipeline.is_some() {
            self.retired.insert(track.slot, track);
        } else if track.started {
            let played = track.played_before
                + self.ms_to_frames(track.position_ms.saturating_sub(track.slot_start_ms));
            self.emit(EngineEvent::TrackEnded {
                id: track.source.id,
                played_ms: self.frames_to_ms(played),
                completed: false,
            });
        }
    }

    fn play(&mut self, source: TrackSource, start_ms: u64, paused: bool) {
        self.paused = paused;
        self.failed_next = None;
        self.exclusive_attempt = None;
        self.retire_current();
        self.drop_next(Some(&source));
        self.set_state(PlaybackState::Loading);
        if self.pipeline.is_none() && !self.build_pipeline(None) {
            self.current = Some(Track::unloaded(source, start_ms));
            self.pause_without_output();
            return;
        }
        let Some((track, mix)) = self.new_track(source, start_ms) else {
            return;
        };
        self.current = Some(track);
        self.send(MixerMsg::Play(mix));
        if let Some(p) = self.pipeline.as_mut() {
            if paused { p.pause() } else { p.play() }
        }
    }

    /// Whether the mixer's report about slot `id` is about the queued track.
    fn is_queued(&self, id: u64) -> bool {
        self.pending_reopen.is_none() && self.next.as_ref().is_some_and(|t| t.slot == id)
    }

    /// The queued track takes the place of the one that has ended.
    fn promote_next(&mut self) {
        self.current = self.next.take().map(|t| Track {
            promoted: true,
            ..t
        });
    }

    /// The mixer had just switched to the queued track when a seek restarted the one before it,
    /// which cut the queued track off again: queue it once more.
    fn requeue_next(&mut self) {
        let source = self.next.take().map(|n| n.source);
        self.set_next(source);
    }

    fn set_next(&mut self, source: Option<TrackSource>) {
        // A track that took over but has not started yet is still the next one for the app.
        if self
            .current
            .as_ref()
            .is_some_and(|t| t.promoted && !t.started)
        {
            self.next = self.current.take();
        }
        self.drop_next(source.as_ref());
        // While playing there may be no current track (it has just ended): the mixer starts the
        // new one right away then.
        if matches!(self.state, PlaybackState::Idle | PlaybackState::Stopped) {
            return;
        }
        if self.pipeline.is_none() {
            // Paused without an output: Resume opens the tracks.
            self.next = source.map(|s| Track::unloaded(s, 0));
            if self.current.is_none() {
                self.promote_next();
            }
            if self.current.is_none() {
                self.set_state(PlaybackState::Stopped);
            }
            return;
        }
        let Some(source) = source else { return };
        if self.failed_next.as_deref() == Some(location_key(&source.location).as_str()) {
            log::debug!(
                "next track {} failed to open just now; not retrying",
                source.id
            );
            return;
        }
        if matches!(source.location, SourceLocation::Http { .. }) {
            self.sources.prefetch(&source.location);
        }
        let Some((track, mix)) = self.new_track(source, 0) else {
            return;
        };
        self.next = Some(track);
        self.send(MixerMsg::SetNext(mix));
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused && self.pipeline.is_none() && self.current.is_some() {
            // Paused because the output could not be opened: try again. `Loading` first, so that
            // the pause is reported again if it still fails.
            self.set_state(PlaybackState::Loading);
            self.rebuild(self.exclusive_attempt);
            return;
        }
        if let Some(p) = self.pipeline.as_mut() {
            if paused { p.pause() } else { p.play() }
        }
        // Between two tracks (the device is reopened) only the next one is there.
        if self.current.is_some() || self.next.is_some() {
            self.set_state(if paused {
                PlaybackState::Paused
            } else {
                PlaybackState::Playing
            });
        }
    }

    fn stop(&mut self) {
        self.send(MixerMsg::Stop);
        self.retire_current();
        self.drop_next(None);
        self.set_state(PlaybackState::Stopped);
    }

    fn seek(&mut self, position_ms: u64) {
        // A promoted track that has not started is not the one the app means; that one has ended.
        let Some(mut track) = self.current.take_if(|t| t.started || !t.promoted) else {
            return;
        };
        let position_ms = track
            .duration_ms()
            .map_or(position_ms, |d| position_ms.min(d));
        let id = track.source.id.clone();
        let duration_ms = track.duration_ms();
        track.need_next_sent = false;
        if self.pipeline.is_none() {
            // Paused without an output: Resume starts from here.
            track.played_before +=
                self.ms_to_frames(track.position_ms.saturating_sub(track.slot_start_ms));
            track.slot_start_ms = position_ms;
            track.position_ms = position_ms;
            self.current = Some(track);
        } else {
            self.seek_slots.insert(track.slot, id.clone());
            track.position_ms = position_ms;
            self.restart_slot(track);
        }
        if self.paused
            && let Some(p) = self.pipeline.as_mut()
        {
            p.flush();
        }
        self.emit(EngineEvent::Position {
            id,
            position_ms,
            duration_ms,
            buffered_ms: None,
        });
    }

    fn skip_to_next(&mut self) {
        if self.pending_reopen.take().is_some() || self.pipeline.is_none() {
            // The next track waits for a device (re)open: start it like a manual play, which opens
            // the device for it.
            if let Some(next) = self.next.take() {
                let paused = self.paused;
                self.play(next.source, 0, paused);
            }
            return;
        }
        let Some(next) = self.next.take() else { return };
        if let Some(current) = self.current.take() {
            self.retired.insert(current.slot, current);
        }
        self.current = Some(next);
        self.send(MixerMsg::SkipToNext);
    }

    fn update_gains(&mut self) {
        for track in [self.current.as_mut(), self.next.as_mut()]
            .into_iter()
            .flatten()
        {
            track.gain = track_gain(
                &self.normalization,
                track.source.gain.as_ref(),
                track.info.as_ref().and_then(|i| i.tag_gain.as_ref()),
                track.source.album_key.is_some(),
            );
        }
        for track in [self.current.as_ref(), self.next.as_ref()]
            .into_iter()
            .flatten()
        {
            self.send(MixerMsg::SetGain {
                id: track.slot,
                gain: track.gain,
            });
        }
        self.emit_output_format();
    }

    // --------------------------------------------------------------------------------------------
    // Commands and events
    // --------------------------------------------------------------------------------------------

    fn command(&mut self, command: EngineCommand) {
        match command {
            EngineCommand::Play {
                track,
                start_ms,
                paused,
            } => self.play(track, start_ms, paused),
            EngineCommand::SetNext { track } => self.set_next(track),
            EngineCommand::Pause => self.set_paused(true),
            EngineCommand::Resume => self.set_paused(false),
            EngineCommand::Stop => self.stop(),
            EngineCommand::Seek { position_ms } => self.seek(position_ms),
            EngineCommand::SkipToNext => self.skip_to_next(),
            EngineCommand::SetVolume { volume } => {
                self.volume = volume.clamp(0.0, 1.0);
                self.send(MixerMsg::Volume(volume_to_gain(self.volume)));
                self.emit_output_format();
            }
            EngineCommand::SetDsp { config } => {
                // Exclusive mode stays open with DSP on; only the bit-perfect flag changes.
                self.dsp = config;
                self.send(MixerMsg::Dsp(Box::new(self.dsp.clone())));
                self.emit_output_format();
            }
            EngineCommand::SetNormalization { config } => {
                self.normalization = config;
                self.update_gains();
            }
            EngineCommand::SetCrossfade { config } => {
                self.crossfade = config;
                let frames = u64::from(config.duration_ms) * u64::from(self.rate()) / 1000;
                self.send(MixerMsg::Crossfade {
                    frames,
                    skip_same_album: config.skip_same_album,
                });
            }
            EngineCommand::SetOutput { config } => {
                self.output = config;
                self.exclusive_attempt = None;
                if self.pipeline.is_some() || self.current.is_some() {
                    let spec = self.current_spec();
                    self.exclusive_attempt = spec;
                    self.rebuild(spec);
                }
            }
            EngineCommand::SetSpectrum { enabled } => {
                self.spectrum_on = enabled;
                if let Some(p) = &self.pipeline {
                    p.meters.tap_enabled.store(enabled, Ordering::Relaxed);
                }
            }
            EngineCommand::Shutdown => {}
        }
    }

    fn track_by_slot_mut(&mut self, slot: u64) -> Option<&mut Track> {
        [self.current.as_mut(), self.next.as_mut()]
            .into_iter()
            .flatten()
            .find(|t| t.slot == slot)
    }

    fn worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Ready {
                id,
                info,
                start_frame,
            } => {
                let Ok(slot) = id.parse::<u64>() else { return };
                let rate = u64::from(self.rate());
                let spec = spec_of(&info.format);
                let normalization = self.normalization;
                let is_current = self.current.as_ref().is_some_and(|t| t.slot == slot);
                let Some(track) = self.track_by_slot_mut(slot) else {
                    return;
                };
                let total_frames = total_frames(&info, track.source.duration_hint_ms, rate);
                track.gain = track_gain(
                    &normalization,
                    track.source.gain.as_ref(),
                    info.tag_gain.as_ref(),
                    track.source.album_key.is_some(),
                );
                track.info = Some(info);
                let gain = track.gain;
                // Queued behind another track, which may have ended in the meantime.
                let queued = !is_current || track.promoted;

                // The mixer plays nothing of a track before its `Ready`, so a track that needs the
                // device at another rate can still be taken out unheard.
                if queued
                    && self.pipeline.as_ref().is_some_and(|p| p.format.exclusive)
                    && self.needs_reopen_for(&spec)
                {
                    // Rate change at the boundary (exclusive mode): rather than resampling the next
                    // track, play the current one out, then reopen the device at the next track's
                    // rate and start it there. Costs a short gap, keeps every track bit-perfect.
                    // Tracks at the same rate (albums) still run gapless or crossfaded.
                    if is_current {
                        self.next = self.current.take();
                    }
                    if let Some(next) = self.next.as_mut() {
                        next.worker = None;
                    }
                    self.send(MixerMsg::Remove(slot));
                    self.drain_tokens += 1;
                    self.pending_reopen = Some(PendingReopen {
                        token: self.drain_tokens,
                        spec,
                    });
                    self.send(MixerMsg::NotifyDrained(self.drain_tokens));
                    return;
                }
                if !queued && self.exclusive_attempt != Some(spec) && self.needs_reopen_for(&spec) {
                    // Exclusive mode: open the device for the track's native rate and format.
                    self.exclusive_attempt = Some(spec);
                    self.rebuild(Some(spec));
                    return;
                }

                // The gain first: it applies from the first sample then.
                self.send(MixerMsg::SetGain { id: slot, gain });
                self.send(MixerMsg::Ready {
                    id: slot,
                    start_frame,
                    total_frames,
                });
                if is_current {
                    self.emit_output_format();
                }
            }
            WorkerEvent::Finished { id, end_frame } => {
                if let Ok(slot) = id.parse::<u64>() {
                    self.send(MixerMsg::Finished {
                        id: slot,
                        end_frame,
                    });
                }
            }
            WorkerEvent::Error { id, error } => {
                let Ok(slot) = id.parse::<u64>() else { return };
                let kind = error_kind(&error);
                if self.current.as_ref().is_some_and(|t| t.slot == slot) {
                    let track_id = self.current.as_ref().map(|t| t.source.id.clone());
                    self.emit(EngineEvent::Error {
                        id: track_id,
                        kind,
                        message: error.to_string(),
                        recoverable: true,
                    });
                    if self.next.is_some() {
                        self.skip_to_next();
                    } else {
                        self.stop();
                    }
                } else if self.next.as_ref().is_some_and(|t| t.slot == slot) {
                    let next_id = self.next.as_ref().map(|t| t.source.id.clone());
                    self.failed_next = self.next.as_ref().map(|t| location_key(&t.source.location));
                    self.emit(EngineEvent::Error {
                        id: next_id,
                        kind,
                        message: error.to_string(),
                        recoverable: true,
                    });
                    self.drop_next(None);
                    if let Some(current) = &self.current {
                        self.emit(EngineEvent::NeedNext {
                            id: current.source.id.clone(),
                        });
                    }
                }
            }
        }
    }

    fn mixer_event(&mut self, event: MixerEvent) {
        match event {
            MixerEvent::Started { id, transition } => {
                // A restarted slot of the current track (seek, rebuild): no new TrackStarted.
                if self
                    .current
                    .as_ref()
                    .is_some_and(|t| t.slot == id && t.started)
                {
                    let state = if self.paused {
                        PlaybackState::Paused
                    } else {
                        PlaybackState::Playing
                    };
                    self.set_state(state);
                    return;
                }
                // A crossfade into the queued track (a gapless one is announced by `Promoted`).
                if self.is_queued(id) {
                    if !self.seek_slots.is_empty() {
                        // The seek came after the crossfade had started, or the old slot would
                        // have reported its end by now.
                        self.requeue_next();
                        return;
                    }
                    if let Some(current) = self.current.take() {
                        self.retired.insert(current.slot, current);
                    }
                    self.current = self.next.take();
                    self.failed_next = None;
                }
                let Some(track) = self.current.as_mut().filter(|t| t.slot == id) else {
                    return;
                };
                track.started = true;
                if track.promoted {
                    self.failed_next = None;
                }
                let event = EngineEvent::TrackStarted {
                    id: track.source.id.clone(),
                    transition,
                    duration_ms: track.duration_ms(),
                    format: track
                        .info
                        .as_ref()
                        .map(|i| i.format.clone())
                        .unwrap_or_else(unknown_format),
                };
                self.emit(event);
                let state = if self.paused {
                    PlaybackState::Paused
                } else {
                    PlaybackState::Playing
                };
                self.set_state(state);
                self.emit_output_format();
            }
            MixerEvent::Promoted { id } => {
                if !self.is_queued(id) {
                    return;
                }
                // `Ended` of the track before came first, so a current track here is a seek handled
                // in between.
                if self.current.is_some() {
                    self.requeue_next();
                } else {
                    self.promote_next();
                }
            }
            MixerEvent::Position { id, frame } => {
                let position_ms = self.frames_to_ms(frame);
                let Some(track) = self.current.as_mut().filter(|t| t.slot == id) else {
                    return;
                };
                track.position_ms = position_ms;
                let duration_ms = track.duration_ms();
                let track_id = track.source.id.clone();
                let need_next = self.next.is_none()
                    && !track.need_next_sent
                    && duration_ms
                        .is_some_and(|d| d.saturating_sub(position_ms) < NEED_NEXT_BEFORE_MS);
                if need_next {
                    track.need_next_sent = true;
                }
                self.emit(EngineEvent::Position {
                    id: track_id.clone(),
                    position_ms,
                    duration_ms,
                    buffered_ms: None,
                });
                if need_next {
                    self.emit(EngineEvent::NeedNext { id: track_id });
                }
            }
            MixerEvent::Ended {
                id,
                played_frames,
                completed,
            } => {
                if let Some(track_id) = self.seek_slots.remove(&id) {
                    if let Some(track) = self.current.as_mut().filter(|t| t.source.id == track_id) {
                        track.played_before += played_frames;
                    }
                    return;
                }
                let finished = if let Some(track) = self.retired.remove(&id) {
                    Some(track)
                } else if self.current.as_ref().is_some_and(|t| t.slot == id) {
                    self.current.take()
                } else {
                    None
                };
                if let Some(track) = finished.filter(|t| t.started) {
                    let played_ms = self.frames_to_ms(track.played_before + played_frames);
                    self.emit(EngineEvent::TrackEnded {
                        id: track.source.id,
                        played_ms,
                        completed,
                    });
                }
            }
            MixerEvent::Drained(token) => self.reopen_for_next(token),
            MixerEvent::Buffering(active) => self.emit(EngineEvent::Buffering { active }),
            MixerEvent::Idle => {
                // The last track's `Ended` came first. A track that is there now was started or
                // queued since then, and the mixer is about to play it.
                if self.current.is_none() && self.next.is_none() {
                    self.set_state(PlaybackState::Stopped);
                }
            }
        }
    }

    /// The current track has been played out completely: reopen the device for the waiting next
    /// track and start it there (announced as a gapless transition, first sample unfaded).
    fn reopen_for_next(&mut self, token: u64) {
        let Some(pending) = self.pending_reopen.take_if(|p| p.token == token) else {
            return;
        };
        let Some(next) = self.next.take() else { return };
        if let Some(current) = self.current.take() {
            self.retired.insert(current.slot, current);
        }
        // Let the device play what it still buffers before the stream is closed.
        if let Some(p) = &self.pipeline {
            std::thread::sleep(p.device_latency().min(MAX_DRAIN_WAIT));
        }
        self.exclusive_attempt = Some(pending.spec);
        if !self.build_pipeline(Some(pending.spec)) {
            self.next = Some(next);
            self.pause_without_output();
            return;
        }
        let Some((track, mix)) = self.new_track(next.source, 0) else {
            return;
        };
        self.current = Some(track);
        self.send(MixerMsg::Start {
            slot: mix,
            transition: Transition::Gapless,
            fade_in: false,
        });
        if let Some(p) = self.pipeline.as_mut() {
            if self.paused { p.pause() } else { p.play() }
        }
    }

    fn output_event(&mut self, event: OutputEvent) {
        match event {
            OutputEvent::DeviceLost => {
                let fallback = self.output.device_id.take().map(|_| "default".to_string());
                self.emit(EngineEvent::DeviceLost { fallback });
                self.rebuild(self.exclusive_attempt);
            }
            OutputEvent::DefaultDeviceChanged | OutputEvent::StreamInvalidated => {
                if self.output.device_id.is_none()
                    || matches!(event, OutputEvent::StreamInvalidated)
                {
                    self.rebuild(self.exclusive_attempt);
                }
            }
            OutputEvent::Failed(message) => {
                self.emit_output_error(message);
                self.output_failed();
            }
            OutputEvent::Error(message) => self.emit_output_error(message),
        }
    }

    fn emit_output_error(&self, message: String) {
        self.emit(EngineEvent::Error {
            id: None,
            kind: ErrorKind::Output,
            message,
            recoverable: true,
        });
    }

    /// The stream has died: reopens it at the current position, or pauses if it keeps failing.
    fn output_failed(&mut self) {
        if self.pipeline.is_none() {
            return;
        }
        let now = Instant::now();
        if self
            .last_output_failure
            .is_none_or(|last| now.duration_since(last) > OUTPUT_RETRY_WINDOW)
        {
            self.output_failures = 0;
        }
        self.last_output_failure = Some(now);
        self.output_failures += 1;
        // With nothing to play the next play opens the output again.
        let idle = self.current.is_none() && self.next.is_none();
        if idle || self.output_failures > MAX_OUTPUT_RETRIES {
            self.pause_without_output();
        } else {
            self.rebuild(self.exclusive_attempt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::null::{NullOutput, NullPacing};
    use crate::output::{OutputError, OutputRequest, OutputStream};
    use crate::source::CacheConfig;

    #[test]
    fn error_kinds_map_to_api() {
        assert_eq!(
            error_kind(&DecodeError::Unsupported("x".into())),
            ErrorKind::UnsupportedFormat
        );
        assert_eq!(
            error_kind(&DecodeError::Source(SourceError::Http(500))),
            ErrorKind::Network
        );
        assert_eq!(
            error_kind(&DecodeError::Decode("x".into())),
            ErrorKind::Decode
        );
    }

    #[test]
    fn hints_come_from_container_or_extension() {
        let local = SourceLocation::Local {
            path: "C:/music/a.FLAC".into(),
        };
        assert_eq!(hint_for(&local).as_deref(), Some("flac"));
    }

    #[test]
    fn total_length_falls_back_to_the_server_duration() {
        let mut info = DecodedInfo {
            format: SourceFormat {
                sample_rate: 44_100,
                ..unknown_format()
            },
            n_frames: Some(441_000),
            duration_ms: Some(10_000),
            tag_gain: None,
        };
        assert_eq!(total_frames(&info, Some(11_000), 48_000), Some(480_000));
        // A transcode without a declared length.
        info.n_frames = None;
        info.duration_ms = None;
        assert_eq!(total_frames(&info, Some(11_000), 48_000), Some(528_000));
        assert_eq!(total_frames(&info, Some(0), 48_000), None);
        assert_eq!(total_frames(&info, None, 48_000), None);
    }

    struct TestOutput;

    impl OutputFactory for TestOutput {
        fn sample_rate(&mut self, _config: &OutputConfig) -> Result<u32, OutputError> {
            Ok(44_100)
        }

        fn open(
            &mut self,
            _config: &OutputConfig,
            _request: OutputRequest,
            ring: rtrb::Consumer<f64>,
            _events: Sender<OutputEvent>,
        ) -> Result<Box<dyn OutputStream>, OutputError> {
            Ok(Box::new(NullOutput::new(
                ring,
                44_100,
                NullPacing::RealTime,
            )))
        }
    }

    /// A controller whose workers and mixer report to nobody: the tests feed the events by hand,
    /// in the order they want.
    fn controller() -> (Controller, Receiver<EngineEvent>) {
        let (events, event_rx) = crossbeam_channel::unbounded();
        // Only local tracks here, so the cache directory is never created.
        let cache = CacheConfig {
            dir: "no-cache".into(),
            max_bytes: 0,
        };
        let sources = SourceManager::new(cache, Arc::new(|_: SourceEvent| {}));
        let c = Controller::new(
            Box::new(TestOutput),
            Arc::new(sources),
            events,
            crossbeam_channel::bounded(1).0,
            Arc::new(AtomicU32::new(44_100)),
            crossbeam_channel::unbounded().0,
            crossbeam_channel::unbounded().0,
            crossbeam_channel::unbounded().0,
        );
        (c, event_rx)
    }

    fn track(id: &str) -> TrackSource {
        TrackSource {
            id: id.into(),
            location: SourceLocation::Local {
                path: format!("missing-{id}.flac").into(),
            },
            gain: None,
            duration_hint_ms: None,
            album_key: None,
        }
    }

    fn id_of(track: &Option<Track>) -> Option<&str> {
        track.as_ref().map(|t| t.source.id.as_str())
    }

    fn slot_of(track: &Option<Track>) -> u64 {
        track.as_ref().expect("track").slot
    }

    fn started(id: u64) -> MixerEvent {
        MixerEvent::Started {
            id,
            transition: Transition::Gapless,
        }
    }

    fn ended(id: u64) -> MixerEvent {
        MixerEvent::Ended {
            id,
            played_frames: 44_100,
            completed: true,
        }
    }

    /// Plays "a" to its end while "x" behind it is still opening. Returns the slot of "x".
    fn promote_x(c: &mut Controller) -> u64 {
        c.play(track("a"), 0, false);
        c.set_next(Some(track("x")));
        let (a, x) = (slot_of(&c.current), slot_of(&c.next));
        c.mixer_event(started(a));
        c.mixer_event(ended(a));
        c.mixer_event(MixerEvent::Promoted { id: x });
        assert_eq!(id_of(&c.current), Some("x"));
        assert_eq!(c.state, PlaybackState::Playing);
        x
    }

    #[test]
    fn a_promoted_track_that_fails_to_open_stops_playback() {
        let (mut c, _events) = controller();
        let x = promote_x(&mut c);
        c.worker_event(WorkerEvent::Error {
            id: x.to_string(),
            error: Arc::new(DecodeError::Decode("broken".into())),
        });
        assert_eq!(c.state, PlaybackState::Stopped);
        assert!(c.current.is_none() && c.next.is_none());
    }

    #[test]
    fn a_promoted_track_that_has_not_started_can_be_replaced() {
        let (mut c, events) = controller();
        let x = promote_x(&mut c);
        c.set_next(Some(track("y")));
        // The mixer drops "x" (nothing left for a moment) and starts "y" on its own.
        let y = slot_of(&c.next);
        c.mixer_event(started(x));
        c.mixer_event(MixerEvent::Idle);
        c.mixer_event(MixerEvent::Promoted { id: y });
        c.mixer_event(started(y));
        assert_eq!(id_of(&c.current), Some("y"));
        assert_eq!(c.state, PlaybackState::Playing);
        let starts: Vec<TrackId> = events
            .try_iter()
            .filter_map(|e| match e {
                EngineEvent::TrackStarted { id, .. } => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(starts, ["a", "y"]);
    }

    #[test]
    fn a_stale_end_of_playback_does_not_stop_a_new_track() {
        let (mut c, _events) = controller();
        c.play(track("a"), 0, false);
        let a = slot_of(&c.current);
        c.play(track("b"), 0, false);
        c.mixer_event(ended(a));
        c.mixer_event(MixerEvent::Idle);
        assert_eq!(id_of(&c.current), Some("b"));
        assert_ne!(c.state, PlaybackState::Stopped);
    }

    #[test]
    fn a_seek_at_the_very_end_keeps_the_track_and_the_queued_one() {
        let (mut c, _events) = controller();
        c.play(track("a"), 0, false);
        c.set_next(Some(track("x")));
        let (a, x) = (slot_of(&c.current), slot_of(&c.next));
        c.mixer_event(started(a));
        // The mixer has moved on to "x", but the controller handles the seek first.
        c.seek(500);
        c.mixer_event(ended(a));
        c.mixer_event(MixerEvent::Promoted { id: x });
        c.mixer_event(started(x));
        assert_eq!(id_of(&c.current), Some("a"));
        assert_eq!(id_of(&c.next), Some("x"));
        assert_ne!(slot_of(&c.next), x, "queued again");
    }
}
