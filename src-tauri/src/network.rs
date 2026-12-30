//! Tauri bridge to network speakers (`musify-cast`): the on/off switch, scans, the device list, and
//! one playback session at a time whose events reach the player like the local engine's.
//!
//! Everything starts switched off. Only `network_set_enabled` (the user's setting) opens the gate;
//! nothing received from the network can.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use musify_audio::api::EngineEvent;
use musify_cast::connect::{SessionInfo, connect};
use musify_cast::discovery::{SCAN_TIME, lan_client, scan};
use musify_cast::session::{EndReason, MediaHost, RemoteCommand, Session, SessionEvent};
use musify_cast::{FoundDevice, NetGate, NetworkDevice, Renderer};
use parking_lot::Mutex;
use serde::Serialize;
use tauri::ipc::Channel;

/// How long switching back (or turning off) waits for the device to stop.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long turning off waits for a session stuck in a device call before it closes the gate:
/// after that nothing can tell the device to stop.
const GATE_CLOSE_TIMEOUT: Duration = Duration::from_secs(15);
/// A device missing from this many scans in a row leaves the list.
const MISSED_SCANS: u64 = 2;

#[derive(Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NetworkEvent {
    Devices {
        devices: Vec<NetworkDevice>,
    },
    Scanning {
        active: bool,
    },
    /// Playback events of the session, in the local engine's format.
    Engine {
        event: EngineEvent,
    },
    SessionEnded {
        reason: EndReason,
    },
}

struct Known {
    device: FoundDevice,
    last_scan: u64,
}

struct Active {
    /// The device's address.
    ip: IpAddr,
    session: Session,
}

/// The speaker switch under way, if any.
#[derive(Default)]
struct Switch {
    connecting: bool,
    /// Why the old session ended meanwhile (often because of the connect itself: a group takes
    /// over its members). Reported only if the switch fails.
    ended: Option<EndReason>,
}

/// What a connect hands over: the renderer, what it fetches from, and the player's info.
type Link<T> = (Box<dyn Renderer>, Box<dyn MediaHost>, T);

#[derive(Default)]
struct Shared {
    subscriber: Mutex<Option<Channel<NetworkEvent>>>,
    devices: Mutex<HashMap<String, Known>>,
    active: Mutex<Option<Active>>,
    /// Id of the session whose events reach the player (0: none). Changed only while `active` is
    /// locked.
    current: AtomicU64,
    /// Locked after `active` where both are held.
    switch: Mutex<Switch>,
    /// Sessions that did not end within `CLOSE_TIMEOUT`; turning off waits for them.
    closing: Mutex<Vec<Receiver<()>>>,
}

impl Shared {
    fn emit(&self, event: NetworkEvent) {
        if let Some(channel) = self.subscriber.lock().as_ref() {
            let _ = channel.send(event);
        }
    }

    fn device_list(&self) -> Vec<NetworkDevice> {
        let mut list: Vec<NetworkDevice> = self
            .devices
            .lock()
            .values()
            .map(|k| k.device.device.clone())
            .collect();
        list.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then(a.id.cmp(&b.id))
        });
        list
    }

    fn emit_devices(&self) {
        self.emit(NetworkEvent::Devices {
            devices: self.device_list(),
        });
    }

    /// Ends the active session, if any (outside the lock: closing waits for its thread).
    fn close_session(&self) {
        let active = {
            let mut active = self.active.lock();
            self.current.store(0, Ordering::SeqCst);
            self.switch.lock().ended = None;
            active.take()
        };
        if let Some(active) = active {
            self.close(active.session);
        }
    }

    /// Closes on a thread of its own: a hung device call can outlast the wait here, and turning
    /// speakers off must still be able to wait for the `Stop` that follows it.
    fn close(&self, session: Session) {
        let (done_tx, done) = crossbeam_channel::bounded(1);
        let spawned = std::thread::Builder::new()
            .name("musify-cast-close".into())
            .spawn(move || {
                session.close(GATE_CLOSE_TIMEOUT);
                let _ = done_tx.send(());
            });
        if spawned.is_ok() && done.recv_timeout(CLOSE_TIMEOUT).is_err() {
            let mut closing = self.closing.lock();
            closing.retain(|older| matches!(older.try_recv(), Err(TryRecvError::Empty)));
            closing.push(done);
        }
    }

    /// Waits for the sessions that are still closing, so their devices get the `Stop`.
    fn wait_for_closing(&self) {
        let closing = self.closing.lock().clone();
        let deadline = Instant::now() + GATE_CLOSE_TIMEOUT;
        for done in closing {
            let _ = done.recv_deadline(deadline);
        }
    }

    /// Connects the next speaker and hands the player over to it. The old one keeps playing until
    /// its successor's session runs, so a failed connect changes nothing.
    fn switch_session<T>(
        self: &Arc<Self>,
        id: u64,
        ip: IpAddr,
        gate: Arc<NetGate>,
        connect: impl FnOnce() -> Result<Link<T>, String>,
    ) -> Result<T, String> {
        *self.switch.lock() = Switch {
            connecting: true,
            ended: None,
        };
        // The same device again (it may be listed once per protocol): the old session has to stop
        // first, or closing it would disturb the new one.
        if self.active.lock().as_ref().is_some_and(|a| a.ip == ip) {
            self.close_session();
            // Gone already: should the connect fail, the player has to know.
            self.switch.lock().ended = Some(EndReason::Lost {
                message: "the speaker could not be reached again".into(),
            });
        }
        let result = connect().and_then(|(renderer, host, info)| {
            self.start_session(id, ip, renderer, host, gate)?;
            Ok(info)
        });
        if result.is_err() {
            let ended = std::mem::take(&mut *self.switch.lock()).ended;
            if let Some(reason) = ended {
                self.emit(NetworkEvent::SessionEnded { reason });
            }
        }
        result
    }

    /// Starts session `id` and makes it the current one; a session it replaces is closed then.
    fn start_session(
        self: &Arc<Self>,
        id: u64,
        ip: IpAddr,
        renderer: Box<dyn Renderer>,
        host: Box<dyn MediaHost>,
        gate: Arc<NetGate>,
    ) -> Result<(), String> {
        let sink_shared = Arc::downgrade(self);
        let replaced = {
            // Locked across the start, so an end reported right away finds its session here.
            let mut active = self.active.lock();
            let session = Session::start(
                renderer,
                host,
                gate,
                Box::new(move |event| {
                    if let Some(shared) = sink_shared.upgrade() {
                        shared.session_event(id, event);
                    }
                }),
            )
            .map_err(|e| e.to_string())?;
            self.current.store(id, Ordering::SeqCst);
            *self.switch.lock() = Switch::default();
            active.replace(Active { ip, session })
        };
        if let Some(old) = replaced {
            self.close(old.session);
        }
        Ok(())
    }

    /// Passes a session's event on to the player. Only the current session speaks for it: one that
    /// was replaced or closed may answer late, and then only its listening history still counts.
    fn session_event(&self, id: u64, event: SessionEvent) {
        match event {
            SessionEvent::Engine(event) => {
                if self.current.load(Ordering::SeqCst) == id
                    || matches!(event, EngineEvent::TrackEnded { .. })
                {
                    self.emit(NetworkEvent::Engine { event });
                }
            }
            SessionEvent::Ended(reason) => {
                let mut active = self.active.lock();
                if self.current.load(Ordering::SeqCst) != id {
                    return;
                }
                self.current.store(0, Ordering::SeqCst);
                *active = None;
                let mut switch = self.switch.lock();
                if switch.connecting {
                    switch.ended = Some(reason);
                    return;
                }
                drop(switch);
                drop(active);
                self.emit(NetworkEvent::SessionEnded { reason });
            }
        }
    }
}

pub struct NetworkState {
    gate: Arc<NetGate>,
    shared: Arc<Shared>,
    scanning: Arc<AtomicBool>,
    scans: Arc<AtomicU64>,
    sessions: AtomicU64,
    /// Counts `network_set_enabled` calls, so an "off" still waiting does not undo a later "on".
    toggles: Arc<AtomicU64>,
}

impl NetworkState {
    pub fn new() -> Self {
        Self {
            gate: Arc::new(NetGate::new()),
            shared: Arc::new(Shared::default()),
            scanning: Arc::new(AtomicBool::new(false)),
            scans: Arc::new(AtomicU64::new(0)),
            sessions: AtomicU64::new(0),
            toggles: Arc::new(AtomicU64::new(0)),
        }
    }
}

/// Receives device lists and session events until a newer subscription replaces this one.
#[tauri::command]
pub fn network_subscribe(state: tauri::State<'_, NetworkState>, on_event: Channel<NetworkEvent>) {
    *state.shared.subscriber.lock() = Some(on_event);
    state.shared.emit_devices();
}

/// The user's setting. Off ends any session (the device is told to stop first), forgets all
/// devices and closes the gate, so no socket is created until it is switched on again.
#[tauri::command]
pub async fn network_set_enabled(
    state: tauri::State<'_, NetworkState>,
    enabled: bool,
) -> Result<(), String> {
    let toggle = state.toggles.fetch_add(1, Ordering::SeqCst) + 1;
    if enabled {
        state.gate.set_open(true);
        return Ok(());
    }
    let gate = state.gate.clone();
    let shared = state.shared.clone();
    let toggles = state.toggles.clone();
    tauri::async_runtime::spawn_blocking(move || {
        shared.close_session();
        shared.wait_for_closing();
        // Switched on again while waiting: the gate stays open.
        if toggles.load(Ordering::SeqCst) != toggle {
            return;
        }
        gate.set_open(false);
        shared.devices.lock().clear();
        shared.emit_devices();
    })
    .await
    .map_err(|e| e.to_string())
}

/// Looks for devices for a few seconds; the list arrives as `Devices` events.
#[tauri::command]
pub fn network_scan(state: tauri::State<'_, NetworkState>) -> Result<(), String> {
    state.gate.check().map_err(|e| e.to_string())?;
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    let gate = state.gate.clone();
    let shared = state.shared.clone();
    let scanning = state.scanning.clone();
    let scan_number = state.scans.fetch_add(1, Ordering::SeqCst) + 1;
    let spawned = std::thread::Builder::new()
        .name("musify-cast-scan".into())
        .spawn(move || {
            shared.emit(NetworkEvent::Scanning { active: true });
            let result = lan_client()
                .map_err(std::io::Error::other)
                .and_then(|client| {
                    scan(&gate, &client, SCAN_TIME, &mut |found| {
                        let id = found.device.id.clone();
                        shared.devices.lock().insert(
                            id,
                            Known {
                                device: found,
                                last_scan: scan_number,
                            },
                        );
                        shared.emit_devices();
                    })
                });
            if let Err(e) = result {
                log::info!("network speakers: scan failed: {e}");
            }
            if gate.is_open() {
                shared
                    .devices
                    .lock()
                    .retain(|_, known| known.last_scan + MISSED_SCANS > scan_number);
            } else {
                shared.devices.lock().clear();
            }
            shared.emit_devices();
            shared.emit(NetworkEvent::Scanning { active: false });
            scanning.store(false, Ordering::SeqCst);
        });
    if let Err(e) = spawned {
        state.scanning.store(false, Ordering::SeqCst);
        return Err(e.to_string());
    }
    Ok(())
}

/// Connects to a listed device and starts a session on it (replacing any previous one).
#[tauri::command]
pub async fn network_connect(
    state: tauri::State<'_, NetworkState>,
    device_id: String,
) -> Result<SessionInfo, String> {
    state.gate.check().map_err(|e| e.to_string())?;
    let found = state
        .shared
        .devices
        .lock()
        .get(&device_id)
        .map(|k| k.device.clone())
        .ok_or_else(|| "unknown device".to_string())?;
    let gate = state.gate.clone();
    let shared = state.shared.clone();
    let id = state.sessions.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn_blocking(move || {
        shared.switch_session(id, found.ip, gate.clone(), || {
            let connected = connect(&gate, &found)?;
            let host: Box<dyn MediaHost> = Box::new(connected.host);
            Ok((connected.renderer, host, connected.info))
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Stops playback on the device and ends the session (back to this computer).
#[tauri::command]
pub async fn network_disconnect(state: tauri::State<'_, NetworkState>) -> Result<(), String> {
    let shared = state.shared.clone();
    tauri::async_runtime::spawn_blocking(move || shared.close_session())
        .await
        .map_err(|e| e.to_string())
}

/// A playback command for the active session (ignored without one).
#[tauri::command]
pub fn network_send(state: tauri::State<'_, NetworkState>, command: RemoteCommand) {
    if let Some(active) = state.shared.active.lock().as_ref() {
        active.session.send(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::{Sender, unbounded};
    use musify_audio::api::SourceLocation;
    use musify_cast::MediaItem;
    use musify_cast::renderer::{RendererError, RendererStatus, TransportState};
    use musify_cast::session::{RemoteMeta, RemoteTrack};
    use tauri::ipc::InvokeResponseBody;

    const WAIT: Duration = Duration::from_secs(5);

    /// A speaker that notes `pause` and `close`. With `hang`, its status call blocks until the
    /// sender is dropped.
    struct Speaker {
        calls: Sender<&'static str>,
        hang: Option<Receiver<()>>,
    }

    impl Renderer for Speaker {
        fn supported_mimes(&self) -> Vec<String> {
            Vec::new()
        }
        fn load(&mut self, _: &MediaItem, _: u64, _: bool) -> Result<(), RendererError> {
            Ok(())
        }
        fn set_next(&mut self, _: Option<&MediaItem>) -> Result<(), RendererError> {
            Err(RendererError::Unsupported)
        }
        fn play(&mut self) -> Result<(), RendererError> {
            Ok(())
        }
        fn pause(&mut self) -> Result<(), RendererError> {
            let _ = self.calls.send("pause");
            Ok(())
        }
        fn stop(&mut self) -> Result<(), RendererError> {
            Ok(())
        }
        fn seek(&mut self, _: u64) -> Result<(), RendererError> {
            Ok(())
        }
        fn set_volume(&mut self, _: f64) -> Result<(), RendererError> {
            Ok(())
        }
        fn status(&mut self) -> Result<RendererStatus, RendererError> {
            if let Some(hang) = &self.hang {
                let _ = self.calls.send("status");
                let _ = hang.recv();
            }
            Ok(RendererStatus {
                state: TransportState::Playing,
                position_ms: Some(0),
                duration_ms: None,
                current_url: None,
                volume: None,
            })
        }
        fn close(&mut self) {
            let _ = self.calls.send("close");
        }
    }

    struct Host;

    impl MediaHost for Host {
        fn publish(&mut self, track: &RemoteTrack, _: u64) -> Result<MediaItem, String> {
            Ok(MediaItem {
                url: "http://127.0.0.1/media".into(),
                mime: track.remote.mime.clone(),
                title: track.remote.title.clone(),
                artist: None,
                album: None,
                cover_url: None,
                duration_ms: None,
                seekable: true,
            })
        }
        fn retain(&mut self, _: &[&MediaItem]) {}
    }

    struct Rig {
        shared: Arc<Shared>,
        gate: Arc<NetGate>,
        /// What reached the player, as JSON.
        events: Receiver<String>,
    }

    impl Rig {
        fn new() -> Self {
            let shared = Arc::new(Shared::default());
            let (tx, events) = unbounded();
            *shared.subscriber.lock() = Some(Channel::new(move |body: InvokeResponseBody| {
                if let InvokeResponseBody::Json(json) = body {
                    let _ = tx.send(json);
                }
                Ok(())
            }));
            let gate = Arc::new(NetGate::new());
            gate.set_open(true);
            Self {
                shared,
                gate,
                events,
            }
        }

        /// Switches to a fake speaker at `ip`; returns what it is asked to do.
        fn switch(&self, id: u64, ip: &str, hang: Option<Receiver<()>>) -> Receiver<&'static str> {
            let (calls, seen) = unbounded();
            self.shared
                .switch_session(id, ip.parse().unwrap(), self.gate.clone(), || {
                    let renderer: Box<dyn Renderer> = Box::new(Speaker { calls, hang });
                    let host: Box<dyn MediaHost> = Box::new(Host);
                    Ok((renderer, host, ()))
                })
                .unwrap();
            seen
        }

        fn fail(&self, id: u64, ip: &str, meanwhile: impl FnOnce()) {
            let result: Result<(), String> =
                self.shared
                    .switch_session(id, ip.parse().unwrap(), self.gate.clone(), || {
                        meanwhile();
                        Err("no answer".into())
                    });
            assert!(result.is_err());
        }

        fn send(&self, command: RemoteCommand) {
            let active = self.shared.active.lock();
            active.as_ref().expect("a session").session.send(command);
        }

        fn events(&self) -> Vec<String> {
            self.events.try_iter().collect()
        }
    }

    fn play() -> RemoteCommand {
        RemoteCommand::Play {
            track: RemoteTrack {
                id: "a".into(),
                location: SourceLocation::Local {
                    path: "a.flac".into(),
                },
                duration_hint_ms: Some(60_000),
                remote: RemoteMeta {
                    mime: "audio/flac".into(),
                    title: "A".into(),
                    artist: None,
                    album: None,
                    cover: None,
                },
            },
            start_ms: 0,
            paused: false,
        }
    }

    #[test]
    fn a_failed_switch_keeps_the_old_speaker() {
        let rig = Rig::new();
        let a = rig.switch(1, "10.0.0.1", None);
        rig.send(play());
        rig.fail(2, "10.0.0.2", || {});
        rig.send(RemoteCommand::Pause);
        assert_eq!(a.recv_timeout(WAIT), Ok("pause"));
        assert!(rig.events().iter().all(|e| !e.contains("sessionEnded")));
    }

    #[test]
    fn a_replaced_speaker_that_answers_late_only_reports_its_listening_history() {
        let rig = Rig::new();
        let (release, hang) = unbounded::<()>();
        let a = rig.switch(1, "10.0.0.1", Some(hang));
        rig.send(play());
        assert_eq!(a.recv_timeout(WAIT), Ok("status"));
        let _b = rig.switch(2, "10.0.0.2", None);
        drop(release);
        rig.shared.wait_for_closing();
        let events = rig.events();
        assert!(!events.is_empty());
        assert!(
            events.iter().all(|e| e.contains("trackEnded")),
            "{events:?}"
        );
        assert!(rig.shared.active.lock().is_some());
    }

    #[test]
    fn a_hung_speaker_is_still_told_to_stop_before_the_gate_closes() {
        let rig = Rig::new();
        let (release, hang) = unbounded::<()>();
        let a = rig.switch(1, "10.0.0.1", Some(hang));
        rig.send(play());
        assert_eq!(a.recv_timeout(WAIT), Ok("status"));
        // Switching back gives up waiting; turning off right after must not.
        rig.shared.close_session();
        assert!(a.try_recv().is_err());
        drop(release);
        rig.shared.wait_for_closing();
        assert!(a.try_iter().any(|call| call == "close"));
    }

    #[test]
    fn an_end_during_a_switch_is_reported_only_if_the_switch_fails() {
        let rig = Rig::new();
        let _a = rig.switch(1, "10.0.0.1", None);
        rig.fail(2, "10.0.0.2", || {
            let ended = SessionEvent::Ended(EndReason::TakenOver);
            rig.shared.session_event(1, ended);
            assert!(rig.events().is_empty());
        });
        assert!(rig.events().iter().any(|e| e.contains("takenOver")));
    }

    #[test]
    fn a_failed_reconnect_to_the_same_device_ends_the_session() {
        let rig = Rig::new();
        let _a = rig.switch(1, "10.0.0.1", None);
        rig.fail(2, "10.0.0.1", || {});
        assert!(rig.shared.active.lock().is_none());
        assert!(rig.events().iter().any(|e| e.contains("sessionEnded")));
    }
}
