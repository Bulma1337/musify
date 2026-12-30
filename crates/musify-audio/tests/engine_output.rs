//! What the engine does when the output fails: a stream that dies is reopened at the same position,
//! and an output that cannot be opened pauses playback instead of losing the track.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use musify_audio::api::{
    EngineCommand, EngineEvent, OutputConfig, PlaybackState, SourceLocation, TrackSource,
};
use musify_audio::engine::OutputFactory;
use musify_audio::output::null::{NullOutput, NullPacing};
use musify_audio::output::{OutputError, OutputEvent, OutputRequest, OutputStream};
use musify_audio::source::CacheConfig;
use musify_audio::{AudioEngine, EngineInit};

const RATE: u32 = 44_100;

/// The simulated device, shared between the factory and the test.
#[derive(Default)]
struct Device {
    /// Opening fails (no output device left).
    gone: AtomicBool,
    opens: AtomicUsize,
    /// Where the open stream reports to.
    events: Mutex<Option<Sender<OutputEvent>>>,
}

impl Device {
    fn report(&self, event: OutputEvent) {
        let events = self.events.lock().unwrap();
        events.as_ref().expect("stream open").send(event).unwrap();
    }

    fn opens(&self) -> usize {
        self.opens.load(Ordering::SeqCst)
    }
}

struct DeviceFactory(Arc<Device>);

impl OutputFactory for DeviceFactory {
    fn sample_rate(&mut self, _config: &OutputConfig) -> Result<u32, OutputError> {
        if self.0.gone.load(Ordering::SeqCst) {
            return Err(OutputError::NoDevice);
        }
        Ok(RATE)
    }

    fn open(
        &mut self,
        _config: &OutputConfig,
        _request: OutputRequest,
        ring: rtrb::Consumer<f64>,
        events: Sender<OutputEvent>,
    ) -> Result<Box<dyn OutputStream>, OutputError> {
        *self.0.events.lock().unwrap() = Some(events);
        self.0.opens.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(NullOutput::new(ring, RATE, NullPacing::RealTime)))
    }
}

struct Rig {
    engine: AudioEngine,
    events: Receiver<EngineEvent>,
    seen: Vec<EngineEvent>,
    device: Arc<Device>,
}

fn rig() -> Rig {
    let device = Arc::new(Device::default());
    let engine = AudioEngine::new(EngineInit {
        cache: CacheConfig {
            dir: PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("engine-output-cache-{}", std::process::id())),
            max_bytes: 16 * 1024 * 1024,
        },
        output: Box::new(DeviceFactory(device.clone())),
    });
    let events = engine.events();
    Rig {
        engine,
        events,
        seen: Vec::new(),
        device,
    }
}

impl Rig {
    /// Starts the 1.5 s test track.
    fn play(&self) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("decode")
            .join("gapless_full.flac");
        self.engine.send(EngineCommand::Play {
            track: TrackSource {
                id: "full".into(),
                location: SourceLocation::Local { path },
                gain: None,
                duration_hint_ms: None,
                album_key: None,
            },
            start_ms: 0,
            paused: false,
        });
    }

    fn wait(&mut self, what: &str, done: impl Fn(&[EngineEvent]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(&self.seen) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(
                !remaining.is_zero(),
                "timed out waiting for {what}; events: {:#?}",
                self.seen
            );
            if let Ok(event) = self.events.recv_timeout(remaining) {
                self.seen.push(event);
            }
        }
    }

    fn wait_opens(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.device.opens() < count {
            assert!(Instant::now() < deadline, "stream {count} never opened");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The first position reported after event number `from`.
    fn position_after(&self, from: usize) -> u64 {
        self.seen[from..]
            .iter()
            .find_map(|e| match e {
                EngineEvent::Position { position_ms, .. } => Some(*position_ms),
                _ => None,
            })
            .expect("position reported")
    }
}

fn reached(seen: &[EngineEvent], ms: u64) -> bool {
    seen.iter()
        .any(|e| matches!(e, EngineEvent::Position { position_ms, .. } if *position_ms >= ms))
}

/// (played_ms, completed) of the track once it has ended.
fn ended(seen: &[EngineEvent]) -> Option<(u64, bool)> {
    seen.iter().find_map(|e| match e {
        EngineEvent::TrackEnded {
            played_ms,
            completed,
            ..
        } => Some((*played_ms, *completed)),
        _ => None,
    })
}

fn pauses(seen: &[EngineEvent]) -> usize {
    seen.iter()
        .filter(|e| {
            matches!(
                e,
                EngineEvent::StateChanged {
                    state: PlaybackState::Paused
                }
            )
        })
        .count()
}

fn starts(seen: &[EngineEvent]) -> usize {
    seen.iter()
        .filter(|e| matches!(e, EngineEvent::TrackStarted { .. }))
        .count()
}

#[test]
fn a_stream_that_dies_is_reopened_at_the_same_position() {
    let mut r = rig();
    r.play();
    r.wait("300 ms", |s| reached(s, 300));
    let before = r.seen.len();
    r.device
        .report(OutputEvent::Failed("the device stopped".into()));
    r.wait_opens(2);
    r.wait("the end", |s| ended(s).is_some());

    assert_eq!(r.device.opens(), 2);
    // Up to 50 ms behind: silence queued while the track opens counts as latency.
    assert!(r.position_after(before) >= 200, "{:#?}", r.seen);
    assert_eq!(starts(&r.seen), 1, "still the same track");
    assert!(ended(&r.seen).unwrap().1, "played to its end");
}

#[test]
fn a_stream_that_keeps_dying_pauses_playback() {
    let mut r = rig();
    r.play();
    r.wait("start", |s| starts(s) == 1);
    for opens in 2..=4 {
        r.device.report(OutputEvent::Failed("driver fault".into()));
        r.wait_opens(opens);
    }
    r.device.report(OutputEvent::Failed("driver fault".into()));
    r.wait("pause", |s| pauses(s) == 1);
    assert_eq!(r.device.opens(), 4, "no endless reopening");
    assert!(ended(&r.seen).is_none(), "the track is kept");

    r.engine.send(EngineCommand::Resume);
    r.wait("the end", |s| ended(s).is_some());
    assert_eq!(r.device.opens(), 5);
}

#[test]
fn losing_the_only_device_pauses_and_resume_goes_on_from_there() {
    let mut r = rig();
    r.play();
    r.wait("300 ms", |s| reached(s, 300));
    r.device.gone.store(true, Ordering::SeqCst);
    r.device.report(OutputEvent::DeviceLost);
    r.wait("pause", |s| pauses(s) == 1);
    assert!(ended(&r.seen).is_none(), "the track is kept");

    // Still no device: the pause is reported again, so that the UI does not show "playing".
    r.engine.send(EngineCommand::Resume);
    r.wait("second pause", |s| pauses(s) == 2);

    r.device.gone.store(false, Ordering::SeqCst);
    let before = r.seen.len();
    r.engine.send(EngineCommand::Resume);
    r.wait("the end", |s| ended(s).is_some());
    assert!(r.position_after(before) >= 200, "{:#?}", r.seen);
    assert_eq!(starts(&r.seen), 1, "still the same track");
    let (played, completed) = ended(&r.seen).unwrap();
    assert!(completed);
    // 1.5 s, minus or plus what the position reports are apart.
    assert!(
        (1_200..=1_700).contains(&played),
        "played_ms = {played} counts both parts once"
    );
}

#[test]
fn a_track_played_without_a_device_waits_for_resume() {
    let mut r = rig();
    r.device.gone.store(true, Ordering::SeqCst);
    r.play();
    r.wait("pause", |s| pauses(s) == 1);

    r.device.gone.store(false, Ordering::SeqCst);
    r.engine.send(EngineCommand::Resume);
    r.wait("the end", |s| ended(s).is_some());
    assert_eq!(starts(&r.seen), 1);
}
