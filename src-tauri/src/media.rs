//! System media controls: the Windows media overlay (SMTC) with title, artist and cover, and the
//! keyboard media keys (play/pause, next, previous), which Windows routes to the active session.
//! macOS (Now Playing) and Linux (MPRIS) come for free through the same crate.
//!
//! The controls live on their own thread (the platform objects are not `Send`); commands reach it
//! over a channel. Covers are downloaded on threads of their own, so a slow server never delays a
//! command. Button presses are emitted to the frontend as `media-control` events.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
};
use tauri::{Emitter, Manager};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackInfo {
    title: String,
    artist: String,
    album: Option<String>,
    duration_ms: Option<u64>,
    /// Cover image URL. Fetched here and handed to the OS as a local file; the URL itself (it may
    /// carry credentials) is never stored or logged.
    cover_url: Option<String>,
    #[serde(default)]
    allow_insecure_tls: bool,
}

enum Command {
    Track(TrackInfo),
    /// The downloaded cover of the `track`th track.
    Cover {
        track: u64,
        image: Vec<u8>,
    },
    Playback {
        playing: bool,
        position_ms: Option<u64>,
    },
    Clear,
}

/// What a media button asks for, sent to the frontend.
#[derive(Clone, Serialize)]
#[serde(tag = "action", rename_all = "camelCase")]
enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Stop,
    /// Absolute position in ms.
    SeekTo {
        position_ms: u64,
    },
    /// Relative jump in ms (negative = back).
    SeekBy {
        offset_ms: i64,
    },
}

pub struct MediaState {
    tx: Sender<Command>,
}

impl MediaState {
    pub fn start(app: &tauri::AppHandle) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        let app = app.clone();
        let covers = tx.clone();
        let _ = std::thread::Builder::new()
            .name("media-controls".into())
            .spawn(move || run(app, rx, covers));
        Self { tx }
    }
}

fn cover_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("media-cover.img"))
}

/// Downloads a cover image.
fn fetch_cover(url: &str, insecure: bool) -> Option<Vec<u8>> {
    let client = musify_audio::source::build_http_client(insecure).ok()?;
    let response = client
        .get(url)
        .timeout(Duration::from_secs(10))
        .send()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    Some(response.bytes().ok()?.to_vec())
}

/// Writes the cover to the cache file and returns its `file://` URL. Only the controls thread
/// writes it, so a late download of an older track never replaces the current one.
fn store_cover(app: &tauri::AppHandle, image: &[u8]) -> Option<String> {
    let path = cover_path(app)?;
    std::fs::write(&path, image).ok()?;
    Some(file_url(&path))
}

/// `souvlaki` only cuts off `file://`, and Windows wants a plain path with backslashes after that:
/// it refuses what is left of a proper `file:///C:/…`.
fn file_url(path: &Path) -> String {
    let path = path.to_string_lossy();
    if cfg!(windows) {
        format!("file://{}", path.replace('/', "\\"))
    } else {
        format!("file://{path}")
    }
}

/// Downloads the cover of the `track`th track in the background and sends it back.
fn request_cover(tx: &Sender<Command>, track: u64, url: String, insecure: bool) {
    let tx = tx.clone();
    let _ = std::thread::Builder::new()
        .name("media-cover".into())
        .spawn(move || {
            if let Some(image) = fetch_cover(&url, insecure) {
                let _ = tx.send(Command::Cover { track, image });
            }
        });
}

/// The system overlay (`MediaControls` in the app, a fake in tests).
trait Overlay {
    fn set_metadata(&mut self, info: &TrackInfo, cover: Option<&[u8]>);
    fn set_playback(&mut self, playback: MediaPlayback);
}

struct SystemOverlay {
    app: tauri::AppHandle,
    controls: MediaControls,
}

impl Overlay for SystemOverlay {
    fn set_metadata(&mut self, info: &TrackInfo, cover: Option<&[u8]>) {
        let cover = cover.and_then(|image| store_cover(&self.app, image));
        log_failure(self.controls.set_metadata(MediaMetadata {
            title: Some(&info.title),
            artist: Some(&info.artist),
            album: info.album.as_deref(),
            cover_url: cover.as_deref(),
            duration: info.duration_ms.map(Duration::from_millis),
        }));
    }

    fn set_playback(&mut self, playback: MediaPlayback) {
        log_failure(self.controls.set_playback(playback));
    }
}

fn log_failure<E: std::fmt::Debug>(result: Result<(), E>) {
    if let Err(e) = result {
        log::debug!("media controls update failed: {e:?}");
    }
}

/// The play state `elapsed` after it was reported: the position has moved on while playing.
fn playback_after(playing: bool, position_ms: Option<u64>, elapsed: Duration) -> MediaPlayback {
    let moved = if playing { elapsed } else { Duration::ZERO };
    let progress = position_ms.map(|ms| MediaPosition(Duration::from_millis(ms) + moved));
    if playing {
        MediaPlayback::Playing { progress }
    } else {
        MediaPlayback::Paused { progress }
    }
}

/// What the overlay shows, so that a cover arriving later lands on its own track only.
#[derive(Default)]
struct Shown {
    /// Counts the tracks; a cover belongs to the one it was requested for.
    track: u64,
    info: Option<TrackInfo>,
    /// Play state, position and when they arrived.
    playback: Option<(bool, Option<u64>, Instant)>,
}

impl Shown {
    /// Never waits: `request` only starts a cover download, which comes back as `Command::Cover`.
    fn apply(
        &mut self,
        overlay: &mut impl Overlay,
        command: Command,
        now: Instant,
        request: impl FnOnce(u64, &TrackInfo),
    ) {
        match command {
            Command::Track(info) => {
                self.track += 1;
                self.playback = None;
                overlay.set_metadata(&info, None);
                request(self.track, &info);
                self.info = Some(info);
            }
            Command::Cover { track, image } => {
                let Some(info) = self.info.as_ref().filter(|_| track == self.track) else {
                    return;
                };
                overlay.set_metadata(info, Some(&image));
                // The metadata was sent anew: put the timeline where it is by now.
                if let Some((playing, position_ms, at)) = self.playback {
                    let elapsed = now.saturating_duration_since(at);
                    overlay.set_playback(playback_after(playing, position_ms, elapsed));
                }
            }
            Command::Playback {
                playing,
                position_ms,
            } => {
                self.playback = Some((playing, position_ms, now));
                overlay.set_playback(playback_after(playing, position_ms, Duration::ZERO));
            }
            Command::Clear => {
                self.track += 1;
                self.info = None;
                self.playback = None;
                overlay.set_playback(MediaPlayback::Stopped);
            }
        }
    }
}

fn run(app: tauri::AppHandle, rx: Receiver<Command>, covers: Sender<Command>) {
    #[cfg(windows)]
    let hwnd = {
        let Some(window) = app.get_webview_window("main") else {
            log::warn!("media controls: no main window");
            return;
        };
        match window.hwnd() {
            Ok(hwnd) => Some(hwnd.0),
            Err(e) => {
                log::warn!("media controls: no window handle: {e}");
                return;
            }
        }
    };
    #[cfg(not(windows))]
    let hwnd = None;

    let config = PlatformConfig {
        dbus_name: "musify",
        display_name: "Musify",
        hwnd,
    };
    let mut controls = match MediaControls::new(config) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("media controls unavailable: {e:?}");
            return;
        }
    };
    let events = app.clone();
    let attached = controls.attach(move |event: MediaControlEvent| {
        let action = match event {
            MediaControlEvent::Play => Action::Play,
            MediaControlEvent::Pause => Action::Pause,
            MediaControlEvent::Toggle => Action::Toggle,
            MediaControlEvent::Next => Action::Next,
            MediaControlEvent::Previous => Action::Previous,
            MediaControlEvent::Stop => Action::Stop,
            MediaControlEvent::SetPosition(MediaPosition(position)) => Action::SeekTo {
                position_ms: position.as_millis() as u64,
            },
            MediaControlEvent::SeekBy(direction, by) => {
                let ms = by.as_millis() as i64;
                Action::SeekBy {
                    offset_ms: if matches!(direction, souvlaki::SeekDirection::Backward) {
                        -ms
                    } else {
                        ms
                    },
                }
            }
            _ => return,
        };
        let _ = events.emit("media-control", action);
    });
    if let Err(e) = attached {
        log::warn!("media controls: cannot attach: {e:?}");
        return;
    }

    let mut overlay = SystemOverlay { app, controls };
    let mut shown = Shown::default();
    while let Ok(command) = rx.recv() {
        shown.apply(&mut overlay, command, Instant::now(), |track, info| {
            if let Some(url) = &info.cover_url {
                request_cover(&covers, track, url.clone(), info.allow_insecure_tls);
            }
        });
    }
}

/// The track shown in the system media overlay changed.
#[tauri::command]
pub fn media_track(state: tauri::State<'_, MediaState>, track: TrackInfo) {
    let _ = state.tx.send(Command::Track(track));
}

/// Play/pause state and position (the overlay keeps counting on its own while playing).
#[tauri::command]
pub fn media_playback(
    state: tauri::State<'_, MediaState>,
    playing: bool,
    position_ms: Option<u64>,
) {
    let _ = state.tx.send(Command::Playback {
        playing,
        position_ms,
    });
}

/// Nothing is loaded any more.
#[tauri::command]
pub fn media_clear(state: tauri::State<'_, MediaState>) {
    let _ = state.tx.send(Command::Clear);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn the_cover_address_is_a_plain_windows_path() {
        let url = file_url(Path::new(r"C:\Users\x/cache\media-cover.img"));
        assert_eq!(url, r"file://C:\Users\x\cache\media-cover.img");
    }

    #[derive(Default)]
    struct Fake(Vec<String>);

    impl Overlay for Fake {
        fn set_metadata(&mut self, info: &TrackInfo, cover: Option<&[u8]>) {
            self.0
                .push(format!("{} cover:{}", info.title, cover.is_some()));
        }

        fn set_playback(&mut self, playback: MediaPlayback) {
            let ms = |p: Option<MediaPosition>| p.map_or(0, |p| p.0.as_millis());
            self.0.push(match playback {
                MediaPlayback::Playing { progress } => format!("playing {}", ms(progress)),
                MediaPlayback::Paused { progress } => format!("paused {}", ms(progress)),
                MediaPlayback::Stopped => "stopped".into(),
            });
        }
    }

    fn track(title: &str) -> Command {
        Command::Track(TrackInfo {
            title: title.into(),
            artist: "A".into(),
            album: None,
            duration_ms: Some(180_000),
            cover_url: None,
            allow_insecure_tls: false,
        })
    }

    #[test]
    fn commands_do_not_wait_for_the_cover_and_a_late_one_is_dropped() {
        let (mut shown, mut overlay) = (Shown::default(), Fake::default());
        let t0 = Instant::now();
        let playing = |ms| Command::Playback {
            playing: true,
            position_ms: Some(ms),
        };
        let mut requested = Vec::new();
        for command in [track("1"), playing(1000), track("2")] {
            shown.apply(&mut overlay, command, t0, |n, _| requested.push(n));
        }
        // Everything is shown although no cover has arrived yet.
        assert_eq!(
            overlay.0,
            ["1 cover:false", "playing 1000", "2 cover:false"]
        );

        overlay.0.clear();
        let cover = |n| Command::Cover {
            track: n,
            image: vec![1],
        };
        shown.apply(&mut overlay, cover(requested[0]), t0, |_, _| {});
        assert!(overlay.0.is_empty());

        shown.apply(&mut overlay, playing(0), t0, |_, _| {});
        let later = t0 + Duration::from_secs(2);
        shown.apply(&mut overlay, cover(requested[1]), later, |_, _| {});
        assert_eq!(overlay.0, ["playing 0", "2 cover:true", "playing 2000"]);
    }
}
