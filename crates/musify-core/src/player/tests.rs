use std::collections::HashSet;

use musify_audio::api::{EngineEvent, ErrorKind, PlaybackState, SourceLocation, Transition};
use musify_cast::NetworkDevice;
use musify_cast::renderer::{DeviceKind, Protocol};
use musify_cast::session::EndReason;
use parking_lot::Mutex;

use super::resume::ResumeMeta;
use super::*;
use crate::network::NetworkEvent;
use crate::testing::{FakeProvider, tracks};

/// The rest of the app, as the tests want it.
struct App {
    provider: Mutex<Option<Provider>>,
    downloaded: Mutex<HashSet<String>>,
    settings: Mutex<PlaybackSettings>,
    now: Mutex<i64>,
}

impl Environment for App {
    fn provider(&self) -> Option<Provider> {
        self.provider.lock().clone()
    }
    fn local_path(&self, track: &Track) -> Option<PathBuf> {
        let downloaded = self.downloaded.lock().contains(&track.id);
        downloaded.then(|| format!("D:/Music/{}.flac", track.id).into())
    }
    fn settings(&self) -> PlaybackSettings {
        *self.settings.lock()
    }
    fn now(&self) -> i64 {
        *self.now.lock()
    }
}

struct Rig {
    app: Arc<App>,
    persist: Persist,
    player: Player,
    _dir: tempfile::TempDir,
}

impl std::ops::Deref for Rig {
    type Target = Player;
    fn deref(&self) -> &Player {
        &self.player
    }
}
impl std::ops::DerefMut for Rig {
    fn deref_mut(&mut self) -> &mut Player {
        &mut self.player
    }
}

fn album() -> PlayContext {
    PlayContext::new(ContextKind::Album, Some("al1"), "Morning Static")
}

fn first(n: usize) -> Tracks {
    tracks().into_iter().take(n).collect()
}

fn one(n: usize) -> Tracks {
    vec![tracks()[n - 1].clone()]
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let app = Arc::new(App {
        provider: Mutex::new(Some(Arc::new(FakeProvider::default()))),
        downloaded: Mutex::default(),
        settings: Mutex::new(PlaybackSettings {
            autoplay: true,
            sync_queue: true,
            ..PlaybackSettings::default()
        }),
        now: Mutex::new(1_792_238_400_000),
    });
    let persist = Persist::new(dir.path().into());
    let mut player = Player::new(app.clone(), persist.clone());
    let _ = player.take_effects();
    Rig {
        app,
        persist,
        player,
        _dir: dir,
    }
}

/// What the player asked for, short enough to compare.
fn text(effect: &Effect) -> String {
    let title = |id: &str| id.split('#').next().unwrap_or(id).to_owned();
    match effect {
        Effect::Engine(EngineCommand::Play {
            start_ms, paused, ..
        }) => format!("play {start_ms}{}", if *paused { " paused" } else { "" }),
        Effect::Engine(EngineCommand::SetNext { track }) => match track {
            Some(track) => format!("next {}", title(&track.id)),
            None => "next -".into(),
        },
        Effect::Engine(EngineCommand::Seek { position_ms }) => format!("seek {position_ms}"),
        Effect::Engine(EngineCommand::SetVolume { volume }) => format!("volume {volume}"),
        Effect::Engine(command) => format!("{command:?}").to_lowercase(),
        Effect::Speaker(RemoteCommand::Play {
            start_ms, paused, ..
        }) => format!(
            "speaker play {start_ms}{}",
            if *paused { " paused" } else { "" }
        ),
        Effect::Speaker(RemoteCommand::SetNext { track }) => match track {
            Some(track) => format!("speaker next {}", title(&track.id)),
            None => "speaker next -".into(),
        },
        Effect::Speaker(RemoteCommand::SetVolume { volume }) => format!("speaker volume {volume}"),
        Effect::Speaker(command) => format!("speaker {command:?}").to_lowercase(),
        Effect::ConnectSpeaker(id) => format!("connect {id}"),
        Effect::DisconnectSpeaker => "disconnect".into(),
        Effect::Report(_, event) => match event {
            PlaybackEvent::Start { track_id, .. } => format!("report start {track_id}"),
            PlaybackEvent::Progress { track_id, .. } => format!("report progress {track_id}"),
            PlaybackEvent::Stop { track_id, .. } => format!("report stop {track_id}"),
            PlaybackEvent::Scrobble { track_id, .. } => format!("report scrobble {track_id}"),
        },
        Effect::SaveQueue(_, queue) => format!("save {}", queue.track_ids.join(",")),
        Effect::Listened(listen) => format!("listened {}", listen.track.id),
        Effect::Autoplay { track, .. } => format!("autoplay {}", track.id),
        Effect::ShufflePlus { seeds, .. } => format!("shuffle+ {}", seeds.len()),
        Effect::CheckConnection => "check".into(),
        Effect::Message(message) => format!("{message:?}"),
    }
}

impl Rig {
    fn did(&mut self) -> Vec<String> {
        self.take_effects().iter().map(text).collect()
    }

    fn id(&self) -> &str {
        self.track().map_or("-", |t| &t.id)
    }

    fn next_id(&self) -> String {
        let next = self.queue().peek_next();
        next.map_or("-".into(), |n| n.track.id.clone())
    }

    fn next_key(&self) -> Arc<str> {
        self.queue().peek_next().unwrap().key
    }

    fn upcoming(&self) -> Vec<String> {
        let items = self.queue().upcoming_items();
        items.map(|i| i.track.id.clone()).collect()
    }

    fn play(&mut self, count: usize, start: usize) {
        self.play_tracks(first(count), start, album());
        self.start_event();
    }

    /// The engine confirms the current track.
    fn start_event(&mut self) {
        let id = self.current().unwrap().key.to_string();
        self.engine_event(started(&id));
        let _ = self.take_effects();
    }

    fn wait(&self, ms: i64) {
        *self.app.now.lock() += ms;
    }

    fn go_offline(&self) {
        *self.app.provider.lock() = Some(Arc::new(FakeProvider {
            offline: true,
            ..FakeProvider::default()
        }));
    }

    fn position_event(&mut self, position_ms: u64) {
        let id = self.current().unwrap().key.to_string();
        self.engine_event(EngineEvent::Position {
            id,
            position_ms,
            duration_ms: None,
            buffered_ms: None,
        });
    }
}

fn started(id: &str) -> EngineEvent {
    EngineEvent::TrackStarted {
        id: id.into(),
        transition: Transition::Gapless,
        duration_ms: None,
        format: SourceFormat {
            codec: "FLAC".into(),
            sample_rate: 44_100,
            bits_per_sample: Some(16),
            channels: 2,
            bitrate_kbps: None,
            lossless: true,
            float: false,
        },
    }
}

fn ended(id: &str, played_ms: u64) -> EngineEvent {
    EngineEvent::TrackEnded {
        id: id.into(),
        played_ms,
        completed: true,
    }
}

fn error(id: &str, kind: ErrorKind) -> EngineEvent {
    EngineEvent::Error {
        id: Some(id.into()),
        kind,
        message: "broken".into(),
        recoverable: true,
    }
}

// --- Queue ---------------------------------------------------------------------------------------

#[test]
fn the_engine_advances_without_a_new_start() {
    let mut p = rig();
    p.play(3, 0);
    let next = p.next_key();
    p.engine_event(started(&next));
    assert_eq!(p.id(), "t2");
    let did = p.did();
    assert!(did.iter().all(|e| !e.starts_with("play")), "{did:?}");
    assert!(
        did.iter().any(|e| e.starts_with("next")),
        "preloads the third"
    );
    p.next();
    assert_eq!(p.id(), "t3");
    assert_eq!(p.did()[0], "play 0");
}

#[test]
fn queued_tracks_play_before_the_context_continues() {
    let mut p = rig();
    p.play(3, 0);
    p.add_to_queue(one(9));
    assert_eq!(p.next_id(), "t9");
    let next = p.next_key();
    p.engine_event(started(&next));
    assert!(p.queue().manual().is_empty());
    assert_eq!((p.id(), &*p.next_id()), ("t9", "t2"));
    p.play_next(first(2));
    p.add_to_queue(one(9));
    let queued: Vec<_> = p.queue().manual().iter().map(|i| &*i.track.id).collect();
    assert_eq!(queued, ["t1", "t2", "t9"]);
}

#[test]
fn repeat_one_preloads_the_same_track_and_repeat_all_wraps() {
    let mut p = rig();
    p.play(2, 1);
    assert_eq!(p.next_id(), "-");
    p.cycle_repeat();
    assert_eq!(p.next_id(), "t1");
    p.cycle_repeat();
    assert_eq!(p.next_id(), "t2");
    let key = p.current().unwrap().key.clone();
    assert_eq!(p.did().last(), Some(&format!("next {key}")));
    // The repeat starts under an id of its own.
    p.position_event(90_000);
    p.engine_event(started(&format!("{key}#2")));
    assert_eq!((p.id(), p.position_ms()), ("t2", 0));
}

#[test]
fn previous_restarts_after_three_seconds() {
    let mut p = rig();
    p.play(3, 1);
    p.position_event(5000);
    let _ = p.did();
    p.previous();
    assert_eq!((p.id(), p.position_ms()), ("t2", 0));
    assert_eq!(p.did(), ["seek 0"]);
    p.previous();
    assert_eq!(p.id(), "t1");
}

#[test]
fn previous_and_next_wrap_with_repeat() {
    let mut p = rig();
    p.play(4, 0);
    p.previous();
    assert_eq!(p.id(), "t1", "restarts without repeat");
    p.cycle_repeat();
    p.previous();
    assert_eq!(p.id(), "t4");
    p.previous();
    assert_eq!(p.id(), "t3", "and on from there");
    p.next();
    p.cycle_repeat();
    p.next();
    assert_eq!(p.id(), "t1", "also with repeat one");
    p.previous();
    assert_eq!(p.id(), "t4");
}

#[test]
fn a_single_or_queued_track_restarts_instead_of_wrapping() {
    let mut p = rig();
    p.play(1, 0);
    p.cycle_repeat();
    p.previous();
    assert_eq!(p.did().last().unwrap(), "seek 0");
    p.play(3, 0);
    p.add_to_queue(one(9));
    p.next();
    p.start_event();
    p.previous();
    assert_eq!(p.id(), "t9");
    assert_eq!(p.did(), ["seek 0"]);
}

#[test]
fn next_at_the_end_stops_on_the_last_track() {
    let mut p = rig();
    p.play(3, 2);
    p.next();
    assert_eq!((p.id(), p.is_playing()), ("t3", false));
    assert_eq!(p.did(), ["seek 0", "pause"]);
}

#[test]
fn shuffle_keeps_the_place_in_the_context() {
    let mut p = rig();
    p.play(9, 6);
    p.add_to_queue(one(1));
    p.next();
    p.set_shuffle(ShuffleMode::Shuffle);
    assert_eq!(p.upcoming().len(), 8);
    p.set_shuffle(ShuffleMode::Off);
    assert_eq!(p.upcoming(), ["t8", "t9"]);
}

#[test]
fn shuffle_off_on_a_recommendation_stays_after_the_last_context_track() {
    let mut p = rig();
    p.play(3, 2);
    p.queue.append_recommendations(one(8));
    p.next();
    p.set_shuffle(ShuffleMode::Off);
    assert_eq!((p.id(), p.upcoming().len()), ("t8", 0));
    p.previous();
    assert_eq!(p.id(), "t3");
}

#[test]
fn removed_tracks_stay_out() {
    let mut p = rig();
    p.play(4, 0);
    let key = p.queue().upcoming(1).unwrap().key.clone();
    p.remove_from_queue(&[key]);
    p.set_shuffle(ShuffleMode::Shuffle);
    let mut upcoming = p.upcoming();
    upcoming.sort();
    assert_eq!(upcoming, ["t2", "t4"]);
    p.set_shuffle(ShuffleMode::Off);
    assert_eq!(p.upcoming(), ["t2", "t4"]);
}

#[test]
fn upcoming_tracks_can_be_moved() {
    let mut p = rig();
    p.play(5, 0);
    p.move_upcoming(&[2, 3], 0);
    assert_eq!(p.upcoming(), ["t4", "t5", "t2", "t3"]);
    assert_eq!(p.next_id(), "t4");
}

#[test]
fn shuffle_plus_waits_for_its_recommendations() {
    let mut p = rig();
    p.play(3, 0);
    p.cycle_shuffle();
    assert_eq!(p.queue().shuffle(), ShuffleMode::Shuffle);
    p.cycle_shuffle();
    assert_eq!(p.queue().shuffle(), ShuffleMode::Shuffle, "still loading");
    let effects = p.take_effects();
    let Some(Effect::ShufflePlus { seeds, request, .. }) = effects.last() else {
        panic!("asks for recommendations");
    };
    assert_eq!(seeds.len(), 3);
    p.shuffle_plus_loaded(*request, tracks());
    assert_eq!(p.queue().shuffle(), ShuffleMode::Smart);
    assert_eq!(
        p.queue().upcoming_items().filter(|i| i.recommended).count(),
        0,
        "{:?}",
        p.upcoming()
    );
    p.play(9, 0);
    assert_eq!(p.queue().shuffle(), ShuffleMode::Shuffle, "a new context");
}

#[test]
fn recommendations_are_mixed_in_and_dropped_again() {
    let mut p = rig();
    p.play(7, 0);
    p.queue
        .set_shuffle(ShuffleMode::Smart, tracks(), ShuffleAlgorithm::Random);
    let recommended: Vec<_> = p.queue().upcoming_items().map(|i| i.recommended).collect();
    assert_eq!(
        recommended,
        [false, false, false, true, false, false, false, true]
    );
    p.set_shuffle(ShuffleMode::Off);
    assert_eq!(p.upcoming(), ["t2", "t3", "t4", "t5", "t6", "t7"]);
}

#[test]
fn a_late_answer_does_not_replace_what_was_started_since() {
    let mut p = rig();
    let ticket = p.play_or_toggle(&album()).unwrap();
    let playlist = PlayContext::new(ContextKind::Playlist, Some("p1"), "Mix");
    let later = p.play_or_toggle(&playlist).unwrap();
    p.play_loaded(later, first(3), None, playlist);
    p.play_loaded(ticket, one(9), None, album());
    assert_eq!(p.id(), "t1");
    assert!(p.is_context_playing(ContextKind::Playlist, Some("p1")));
    // The same button again pauses.
    let same = PlayContext::new(ContextKind::Playlist, Some("p1"), "Renamed");
    assert!(p.play_or_toggle(&same).is_none());
    assert!(!p.is_playing());
}

// --- Engine --------------------------------------------------------------------------------------

#[test]
fn a_start_loads_the_track_and_the_next_one() {
    let mut p = rig();
    p.play_tracks(first(3), 0, album());
    let effects = p.take_effects();
    let Effect::Engine(EngineCommand::Play { track, .. }) = &effects[0] else {
        panic!("plays first");
    };
    assert_eq!(track.album_key.as_deref(), Some("al1"));
    let SourceLocation::Http { cache_key, .. } = &track.location else {
        panic!("streams");
    };
    assert_eq!(cache_key, "srv1:t1:raw:0");
    assert_eq!(text(&effects[1]), format!("next {}", p.next_key()));
    assert_eq!(effects.len(), 2);
}

#[test]
fn downloads_play_from_the_disk() {
    let p = rig();
    p.app.downloaded.lock().insert("t1".into());
    let all = tracks();
    let kind = |n: usize| sources::location(&*p.app, &all[n]);
    assert!(matches!(kind(0), Some(SourceLocation::Local { .. })));
    assert!(matches!(kind(1), Some(SourceLocation::Http { .. })));
    p.go_offline();
    assert!(matches!(kind(0), Some(SourceLocation::Local { .. })));
    assert!(kind(1).is_none());
    *p.app.provider.lock() = None;
    assert!(kind(1).is_none());
}

#[test]
fn news_about_the_track_before_a_start_is_ignored() {
    let mut p = rig();
    p.play(4, 0);
    let second = p.next_key();
    let fourth = p.queue().upcoming(2).unwrap().key.clone();
    p.jump_to(&fourth);
    assert_eq!(p.id(), "t4");
    let _ = p.did();
    // The engine had just gone on to the second track by itself.
    p.engine_event(started(&second));
    p.engine_event(EngineEvent::StateChanged {
        state: PlaybackState::Stopped,
    });
    assert_eq!((p.id(), p.is_playing()), ("t4", true));
    assert!(p.did().is_empty());
}

#[test]
fn the_queue_follows_when_it_was_changed_just_as_the_engine_went_on() {
    let mut p = rig();
    p.play(3, 0);
    let second = p.next_key();
    p.play_next(one(9));
    p.engine_event(started(&second));
    assert_eq!(p.id(), "t2");
    assert_eq!(p.next_id(), "t9");
}

#[test]
fn a_next_track_that_is_gone_is_skipped_with_one_message() {
    let mut p = rig();
    p.play(3, 0);
    let (current, second) = (p.current().unwrap().key.clone(), p.next_key());
    p.engine_event(error(&second, ErrorKind::Server));
    p.engine_event(EngineEvent::NeedNext {
        id: current.to_string(),
    });
    let third = p.next_key();
    assert_eq!(p.next_id(), "t3");
    let gone = Message::TrackUnavailable {
        title: "Song 2".into(),
    };
    assert_eq!(p.did(), [format!("{gone:?}"), format!("next {third}")]);
    p.engine_event(started(&third));
    assert_eq!(p.id(), "t3");
}

#[test]
fn a_network_failure_keeps_the_queue_and_checks_the_connection() {
    let mut p = rig();
    p.play(3, 0);
    let second = p.next_key();
    p.engine_event(error(&second, ErrorKind::Network));
    assert_eq!(p.next_id(), "t2");
    assert_eq!(p.did().last().unwrap(), "check");
}

#[test]
fn stops_with_a_message_on_a_track_without_a_source() {
    let mut p = rig();
    p.play(3, 0);
    p.go_offline();
    p.next();
    let gone = Message::TrackUnavailable {
        title: "Song 2".into(),
    };
    assert_eq!(p.did(), ["stop".to_owned(), format!("{gone:?}")]);
    assert!(!p.is_playing());
}

#[test]
fn offline_the_next_downloaded_track_follows() {
    let mut p = rig();
    p.play(5, 0);
    p.go_offline();
    p.add_to_queue(one(9));
    assert_eq!(p.did(), ["next -"], "drops what was preloaded");
    p.app.downloaded.lock().insert("t4".into());
    let id = p.current().unwrap().key.to_string();
    p.engine_event(EngineEvent::NeedNext { id: id.clone() });
    assert_eq!(p.next_id(), "t4");
    assert_eq!(p.did().len(), 2, "one message, one next track");
    // Nothing else is there: the queue stays as it is.
    let t4 = p.next_key();
    p.engine_event(started(&t4));
    p.engine_event(EngineEvent::NeedNext { id });
    assert_eq!(p.upcoming(), ["t5"]);
}

#[test]
fn pause_resume_and_the_end_of_the_queue() {
    let mut p = rig();
    p.set_playing(true);
    assert!(!p.is_playing(), "nothing to play");
    p.play(1, 0);
    p.toggle_play();
    p.toggle_play();
    assert_eq!(p.did(), ["pause", "resume"]);
    p.position_event(100_000);
    p.engine_event(EngineEvent::StateChanged {
        state: PlaybackState::Stopped,
    });
    assert_eq!((p.is_playing(), p.position_ms()), (false, 0));
    let _ = p.did();
    p.toggle_play();
    assert_eq!(p.did()[0], "play 0", "loads it again");
}

#[test]
fn positions_from_before_a_seek_are_ignored() {
    let mut p = rig();
    p.play(1, 0);
    p.position_event(10_000);
    p.seek(120_000);
    p.position_event(10_200);
    assert_eq!(p.position_ms(), 120_000);
    p.position_event(120_100);
    assert_eq!(p.position_ms(), 120_100);
    p.position_event(120_300);
    p.seek(1_000_000);
    assert_eq!(p.position_ms(), 181_000, "not past the end");
}

#[test]
fn a_listen_is_reported_and_recorded() {
    let mut p = rig();
    p.play_tracks(first(2), 0, album());
    let key = p.current().unwrap().key.to_string();
    p.engine_event(started(&key));
    assert!(p.did().contains(&"report start t1".to_owned()));
    p.position_event(5_000);
    p.position_event(11_000);
    assert_eq!(p.did(), ["report progress t1"]);
    p.engine_event(ended(&key, 100_000));
    assert_eq!(
        p.did(),
        ["report stop t1", "report scrobble t1", "listened t1"]
    );
    p.engine_event(ended(&key, 100_000));
    assert!(p.did().is_empty(), "only once");
}

#[test]
fn after_a_switch_the_old_server_hears_of_its_track() {
    let mut p = rig();
    let old = p.app.provider.lock().clone().unwrap();
    p.play_tracks(first(1), 0, album());
    let key = p.current().unwrap().key.to_string();
    p.engine_event(started(&key));
    let mut server = crate::testing::server();
    server.id = "srv2".into();
    *p.app.provider.lock() = Some(Arc::new(FakeProvider {
        server,
        ..FakeProvider::default()
    }));
    p.reset_queue();
    let _ = p.did();
    p.engine_event(ended(&key, 10_000));
    let effects = p.take_effects();
    let Effect::Report(provider, _) = &effects[0] else {
        panic!("reports the end");
    };
    assert!(Arc::ptr_eq(provider, &old));
}

#[test]
fn what_counts_as_a_play() {
    assert!(!should_scrobble(29_000, 40_000));
    assert!(should_scrobble(30_000, 40_000));
    assert!(!should_scrobble(100_000, 300_000));
    assert!(should_scrobble(150_000, 300_000));
    assert!(should_scrobble(240_000, 900_000));
}

#[test]
fn autoplay_goes_on_with_similar_tracks() {
    let mut p = rig();
    p.play(2, 1);
    let need = EngineEvent::NeedNext { id: "t2".into() };
    p.engine_event(need.clone());
    let effects = p.take_effects();
    let Some(Effect::Autoplay { request, .. }) = effects.last() else {
        panic!("asks for similar tracks");
    };
    let request = *request;
    p.engine_event(need.clone());
    assert_eq!(p.did(), ["next -"], "asks once");
    p.autoplay_loaded(request, tracks());
    assert_eq!(p.next_id(), "t3", "without what is already there");
    assert!(p.did()[0].starts_with("next q"));

    // An answer for a queue that is gone changes nothing.
    p.play(1, 0);
    p.engine_event(need);
    let effects = p.take_effects();
    let Some(Effect::Autoplay { request, .. }) = effects.last() else {
        panic!("asks again");
    };
    p.play(2, 0);
    p.autoplay_loaded(*request, tracks());
    assert_eq!(p.upcoming(), ["t2"]);
}

// --- Saving ----------------------------------------------------------------------------------------

#[test]
fn the_queue_survives_a_restart() {
    let mut p = rig();
    p.play(3, 1);
    p.set_volume(0.4);
    p.add_to_queue(one(9));
    p.position_event(4_200);
    p.save_now();
    p.persist.flush();
    let app = p.app.clone();
    let mut again = Player::new(app, Persist::new(p.persist.dir().into()));
    assert_eq!(again.track().unwrap().id, "t2");
    assert_eq!((again.position_ms(), again.is_playing()), (4_200, false));
    assert_eq!(again.volume().level, 0.4);
    assert_eq!(again.queue().manual().len(), 1);
    assert_eq!(again.queue().upcoming_len(), 1);
    let _ = again.take_effects();
    again.set_playing(true);
    assert_eq!(text(&again.take_effects()[0]), "play 4200");
}

#[test]
fn reads_the_queue_of_musify_1() {
    let p = rig();
    let track = |n| {
        serde_json::json!({
            "id": format!("t{n}"), "serverId": "srv1", "title": "T", "artists": [], "artistLine": "",
            "albumArtists": [], "durationMs": 1000.5, "genres": [], "format": {}, "starred": false
        })
    };
    let item =
        |n| serde_json::json!({ "key": format!("qk{n}"), "track": track(n), "manual": false });
    let state = serde_json::json!({
        "context": { "type": "album", "id": "al1", "name": "A" },
        "contextItems": [item(1), item(2)], "order": [1, 0], "orderIndex": 0, "manualQueue": [],
        "current": item(2), "positionMs": 10.25, "durationMs": 1000.5, "volume": 1, "muted": false,
        "shuffle": "smart", "repeat": "all",
    });
    p.persist
        .write_state("player.json", "musify.player", &state, 1);
    let position = serde_json::json!({ "key": "qk2", "positionMs": 512.7, "durationMs": 1000.5 });
    p.persist
        .write("player.json", "musify.player.position", &position);
    let player = Player::new(p.app.clone(), p.persist.clone());
    assert_eq!(player.track().unwrap().id, "t2");
    assert_eq!((player.position_ms(), player.duration_ms()), (513, 1001));
    assert_eq!(player.queue().shuffle(), ShuffleMode::Smart);
    assert_eq!(player.queue().repeat(), RepeatMode::All);
    assert_eq!(player.queue().upcoming_len(), 1);
}

#[test]
fn the_server_gets_the_queue_after_a_pause_in_play_order() {
    let mut p = rig();
    p.play(4, 1);
    p.add_to_queue(one(6));
    let _ = p.did();
    p.save_if_due();
    assert!(p.did().is_empty());
    p.wait(2_000);
    p.save_if_due();
    assert_eq!(p.did(), ["save t1,t2,t6,t3,t4"]);
    p.save_if_due();
    assert!(p.did().is_empty(), "nothing new");
    p.wait(15_000);
    p.position_event(17_000);
    p.save_if_due();
    assert_eq!(p.did().last().unwrap(), "save t1,t2,t6,t3,t4");
}

fn saved(p: &Rig) -> SavedPlayQueue {
    SavedPlayQueue {
        tracks: tracks(),
        current_id: Some("t2".into()),
        position_ms: 42_000,
        changed_at: chrono::DateTime::from_timestamp_millis(p.app.now()).map(|t| t.to_rfc3339()),
        changed_by: Some("Phone ".into()),
        ..SavedPlayQueue::default()
    }
}

#[test]
fn takes_over_the_queue_of_another_device() {
    let mut p = rig();
    let ticket = p.begin_resume();
    let remote = saved(&p);
    p.finish_resume(ticket, Some(remote), 10, "Queue");
    assert_eq!(
        (p.id(), p.position_ms(), p.is_playing()),
        ("t2", 42_000, true)
    );
    let resumed = Message::Resumed {
        client: Some("Phone".into()),
        playing: true,
    };
    let did = p.did();
    assert_eq!(did[0], "play 42000");
    assert_eq!(did.last(), Some(&format!("{resumed:?}")));
}

#[test]
fn keeps_what_the_user_started_before_the_server_answered() {
    let mut p = rig();
    let ticket = p.begin_resume();
    p.play(9, 0);
    let remote = saved(&p);
    p.finish_resume(ticket, Some(remote), 10, "Queue");
    assert_eq!((p.id(), p.position_ms()), ("t1", 0));
}

#[test]
fn continues_by_itself_if_it_was_playing_just_now() {
    let mut p = rig();
    p.play(2, 0);
    p.position_event(30_000);
    p.save_now();
    p.persist.flush();
    let mut again = Player::new(p.app.clone(), p.persist.clone());
    let _ = again.take_effects();
    p.wait(60_000);
    let meta: ResumeMeta = again.resume_meta().unwrap();
    assert!(meta.was_playing);
    again.finish_resume(again.begin_resume(), None, 10, "Queue");
    assert_eq!(text(&again.take_effects()[0]), "play 30000");
}

#[test]
fn offers_of_the_server_are_only_taken_while_nothing_plays() {
    let mut p = rig();
    p.play(2, 0);
    p.save_now();
    p.wait(60_000);
    let ticket = p.begin_resume();
    let remote = saved(&p);
    p.offer_remote_queue(ticket, remote, "Queue");
    assert_eq!(p.id(), "t1");
    p.set_playing(false);
    let ticket = p.begin_resume();
    let remote = saved(&p);
    p.offer_remote_queue(ticket, remote, "Queue");
    assert_eq!((p.id(), p.is_playing()), ("t2", false));
}

// --- Network speakers --------------------------------------------------------------------------------

fn speaker(id: &str) -> SessionInfo {
    SessionInfo {
        device: NetworkDevice {
            id: id.into(),
            name: "Living room".into(),
            protocol: Protocol::Upnp,
            kind: DeviceKind::Speaker,
            model: None,
        },
        mimes: vec!["audio/flac".into(), "audio/mpeg".into()],
        max_sample_rate: None,
        volume: Some(0.25),
    }
}

/// Playing the first of three tracks at 0:42, on a speaker.
fn on_speaker() -> Rig {
    let mut p = rig();
    p.network_event(NetworkEvent::Devices(vec![
        speaker("one").device,
        speaker("two").device,
    ]));
    p.play(3, 0);
    p.position_event(42_000);
    let _ = p.did();
    p.connect_speaker("one");
    assert_eq!(p.did(), ["connect one"]);
    p.speaker_connected(Ok(speaker("one")));
    p
}

#[test]
fn playback_moves_to_the_speaker_at_its_position() {
    let mut p = on_speaker();
    let next = p.next_key();
    assert_eq!(
        p.did(),
        [
            "stop".to_owned(),
            "speaker play 42000".into(),
            format!("speaker next {next}")
        ]
    );
    assert_eq!(p.volume().level, 0.25, "the speaker's volume now");
    p.toggle_play();
    p.set_volume(0.5);
    assert_eq!(p.did(), ["speaker pause", "speaker volume 0.5"]);
}

#[test]
fn the_speaker_leads_and_the_engine_here_is_ignored() {
    let mut p = on_speaker();
    let current = p.current().unwrap().key.to_string();
    p.network_event(NetworkEvent::Engine(started(&current)));
    let next = p.next_key();
    p.network_event(NetworkEvent::Engine(started(&next)));
    assert_eq!(p.id(), "t2");
    p.engine_event(EngineEvent::StateChanged {
        state: PlaybackState::Stopped,
    });
    assert!(p.is_playing());
}

#[test]
fn back_on_this_computer_at_the_position_with_its_own_volume() {
    let mut p = on_speaker();
    p.set_volume(1.0);
    let _ = p.did();
    p.disconnect_speaker();
    assert_eq!(p.did(), ["disconnect"], "waits until the speaker is silent");
    assert!(p.speakers().active.is_none());
    p.speaker_disconnected();
    let did = p.did();
    assert_eq!(did[..2], ["volume 0.8", "play 42000"]);
    assert_eq!(p.volume().level, 0.8);
}

#[test]
fn a_lost_speaker_pauses_here_with_one_message() {
    let mut p = on_speaker();
    let _ = p.did();
    p.network_event(NetworkEvent::SessionEnded(EndReason::Lost {
        message: "timed out".into(),
    }));
    p.speaker_disconnected();
    let lost = Message::SpeakerLost {
        name: "Living room".into(),
    };
    let did = p.did();
    assert_eq!(did[0], format!("{lost:?}"));
    assert!(did.contains(&"play 42000 paused".to_owned()));
    assert!(!p.is_playing());
}

#[test]
fn a_failed_connection_changes_nothing() {
    let mut p = rig();
    p.play(3, 0);
    p.connect_speaker("one");
    p.speaker_connected(Err("refused".into()));
    assert!(p.speakers().active.is_none() && p.speakers().connecting.is_none());
    assert!(p.is_playing());
    assert!(!p.did().contains(&"stop".to_owned()));

    // The same when there is a speaker already: it plays on …
    let mut p = on_speaker();
    p.connect_speaker("two");
    p.speaker_connected(Err("refused".into()));
    assert!(p.speakers().active.is_some() && p.is_playing());

    // … unless its session is over by then.
    p.connect_speaker("two");
    p.network_event(NetworkEvent::SessionEnded(EndReason::Closed));
    p.speaker_connected(Err("refused".into()));
    assert!(p.speakers().active.is_none());
    p.speaker_disconnected();
    assert!(p.did().contains(&"play 42000 paused".to_owned()));
}

#[test]
fn the_volume_of_a_speaker_is_not_saved_as_ours() {
    let mut p = on_speaker();
    p.set_volume(1.0);
    p.persist.flush();
    let again = Player::new(p.app.clone(), Persist::new(p.persist.dir().into()));
    assert_eq!(again.volume().level, 0.8);
}
