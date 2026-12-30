//! Cache controls on the engine handle: size, limit and clear, using a real HTTP stream.

mod source_support;

use std::path::PathBuf;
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
use source_support::*;

const RATE: u32 = 44_100;

struct NullFactory;

impl OutputFactory for NullFactory {
    fn sample_rate(&mut self, _config: &OutputConfig) -> Result<u32, OutputError> {
        Ok(RATE)
    }

    fn open(
        &mut self,
        _config: &OutputConfig,
        _request: OutputRequest,
        ring: rtrb::Consumer<f64>,
        _events: Sender<OutputEvent>,
    ) -> Result<Box<dyn OutputStream>, OutputError> {
        Ok(Box::new(NullOutput::new(ring, RATE, NullPacing::RealTime)))
    }
}

fn play_to_end(engine: &AudioEngine, events: &Receiver<EngineEvent>, id: &str, url: String) {
    engine.send(EngineCommand::Play {
        track: TrackSource {
            id: id.into(),
            location: http_location(url, "srv:t:raw"),
            gain: None,
            duration_hint_ms: None,
            album_key: None,
        },
        start_ms: 0,
        paused: false,
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if let Ok(EngineEvent::TrackEnded { id: ended, .. }) =
            events.recv_timeout(Duration::from_millis(100))
            && ended == id
        {
            return;
        }
    }
    panic!("track {id} never ended");
}

#[test]
fn cache_size_limit_and_clear_work_through_the_engine() {
    let flac = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("decode")
            .join("gapless_full.flac"),
    )
    .unwrap();
    let server = TestServer::start(flac, ServerConfig::default());
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("engine-cache-controls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);

    let engine = AudioEngine::new(EngineInit {
        cache: CacheConfig {
            dir,
            max_bytes: 64 * 1024 * 1024,
        },
        output: Box::new(NullFactory),
    });
    let events = engine.events();
    assert_eq!(engine.cache_size(), 0);

    // Playing to the end leaves a complete entry in the cache.
    play_to_end(&engine, &events, "a", server.url("/t.flac"));
    assert!(
        wait_until(Duration::from_secs(5), || engine.cache_size() > 0),
        "nothing was cached"
    );
    let used = engine.cache_size();

    // A limit below the entry size evicts it once nobody has it open any more.
    engine.set_cache_limit(used / 2);
    assert!(
        wait_until(Duration::from_secs(5), || engine.cache_size() == 0),
        "cache not trimmed: {}",
        engine.cache_size()
    );

    // Fill it again with a roomy limit, then clear explicitly.
    engine.set_cache_limit(64 * 1024 * 1024);
    play_to_end(&engine, &events, "b", server.url("/t.flac"));
    assert!(wait_until(Duration::from_secs(5), || engine.cache_size() > 0));
    assert!(wait_until(Duration::from_secs(5), || {
        engine.clear_cache().unwrap();
        engine.cache_size() == 0
    }));
}

fn fixture_track(id: &str, file: &str) -> TrackSource {
    TrackSource {
        id: id.into(),
        location: SourceLocation::Local {
            path: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join("fixtures")
                .join("decode")
                .join(file),
        },
        gain: None,
        duration_hint_ms: None,
        album_key: None,
    }
}

/// An engine with an empty cache directory of its own.
fn engine_with_cache(name: &str) -> (AudioEngine, PathBuf) {
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let engine = AudioEngine::new(EngineInit {
        cache: CacheConfig {
            dir: dir.clone(),
            max_bytes: 64 * 1024 * 1024,
        },
        output: Box::new(NullFactory),
    });
    (engine, dir)
}

/// The server of the next track only fails after the current track has ended. Playback has to stop
/// then; it used to stay "playing" in silence.
#[test]
fn a_next_track_that_fails_after_the_end_stops_playback() {
    let server = TestServer::start(
        vec![0],
        ServerConfig {
            fail_first: usize::MAX,
            ..ServerConfig::default()
        },
    );
    let (engine, _dir) = engine_with_cache("engine-cache-late-error");
    let events = engine.events();
    engine.send(EngineCommand::Play {
        track: fixture_track("a", "gapless_p1.flac"),
        start_ms: 0,
        paused: false,
    });
    engine.send(EngineCommand::SetNext {
        track: Some(TrackSource {
            location: http_location(server.url("/x.flac"), "srv:x:raw"),
            ..fixture_track("x", "")
        }),
    });

    let mut seen: Vec<EngineEvent> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !seen.iter().any(|e| {
        matches!(
            e,
            EngineEvent::StateChanged {
                state: PlaybackState::Stopped
            }
        )
    }) {
        assert!(Instant::now() < deadline, "never stopped: {seen:#?}");
        if let Ok(event) = events.recv_timeout(Duration::from_millis(100)) {
            seen.push(event);
        }
    }
    let position = |pred: &dyn Fn(&EngineEvent) -> bool| seen.iter().position(pred).expect("event");
    let a_end = position(&|e| matches!(e, EngineEvent::TrackEnded { id, .. } if id == "a"));
    let x_error = position(&|e| matches!(e, EngineEvent::Error { id: Some(id), .. } if id == "x"));
    assert!(a_end < x_error, "{seen:#?}");
}

/// Changing the next track cancels the download of the one queued before.
#[test]
fn a_superseded_next_track_is_not_downloaded_completely() {
    // About 24 s of silence; the slow server needs 1.3 s or more for it.
    let data_len = 4 * 1024 * 1024u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(44 + data_len as usize, 0);
    let slow = TestServer::start(
        wav.clone(),
        ServerConfig {
            throttle: Some((32 * 1024, Duration::from_millis(10))),
            ..ServerConfig::default()
        },
    );
    let fast = TestServer::start(wav, ServerConfig::default());
    let first = http_location(slow.url("/first.wav"), "srv:first:raw");
    let second = http_location(fast.url("/second.wav"), "srv:second:raw");

    let (engine, dir) = engine_with_cache("engine-cache-superseded");
    // Paused: the current track stays while the next one changes.
    engine.send(EngineCommand::Play {
        track: fixture_track("current", "gapless_full.flac"),
        start_ms: 0,
        paused: true,
    });
    for (id, location, server) in [("first", &first, &slow), ("second", &second, &fast)] {
        engine.send(EngineCommand::SetNext {
            track: Some(TrackSource {
                location: location.clone(),
                ..fixture_track(id, "")
            }),
        });
        assert!(
            wait_until(Duration::from_secs(5), || server.requests() > 0),
            "{id} requested"
        );
    }
    // Long enough for the slow server to send all of it.
    std::thread::sleep(Duration::from_secs(4));
    drop(engine);

    let (cache, _events) = manager(&dir, 64 * 1024 * 1024);
    assert!(cache.is_available_offline(&second));
    assert!(!cache.is_available_offline(&first));
}
