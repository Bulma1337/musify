//! Media keys and the media overlay of Windows (SMTC).
//!
//! The platform objects live on a thread of their own; calls reach it over a channel, so the UI
//! never waits for Windows (reading the cover file blocks).

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use souvlaki::{
    MediaControlEvent, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection,
};

pub use musify_core::player::MediaAction;

#[derive(Clone, Debug, PartialEq)]
pub struct MediaTrack {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    /// An image file on this computer.
    pub cover: Option<PathBuf>,
}

enum Command {
    Track(MediaTrack),
    Playback { playing: bool, position_ms: u64 },
    Clear,
}

/// The connection to the overlay. All calls return at once; the work is done on a thread of its own.
pub struct MediaControls {
    commands: Sender<Command>,
}

impl MediaControls {
    /// `window` is the raw window handle. `on_action` is called on another thread.
    pub fn new(window: isize, on_action: impl Fn(MediaAction) + Send + 'static) -> Self {
        let (commands, received) = crossbeam_channel::unbounded();
        let spawned = std::thread::Builder::new()
            .name("media-controls".into())
            .spawn(move || run(window, on_action, &received));
        if let Err(e) = spawned {
            log::warn!("media controls: no thread: {e}");
        }
        Self { commands }
    }

    pub fn set_track(&self, track: MediaTrack) {
        self.send(Command::Track(track));
    }

    pub fn set_playback(&self, playing: bool, position_ms: u64) {
        self.send(Command::Playback {
            playing,
            position_ms,
        });
    }

    /// Nothing is loaded any more.
    pub fn clear(&self) {
        self.send(Command::Clear);
    }

    fn send(&self, command: Command) {
        // Fails only without the thread, and why that is so has been logged by then.
        let _ = self.commands.send(command);
    }
}

fn action_for(event: MediaControlEvent) -> Option<MediaAction> {
    Some(match event {
        MediaControlEvent::Play => MediaAction::Play,
        MediaControlEvent::Pause => MediaAction::Pause,
        MediaControlEvent::Toggle => MediaAction::Toggle,
        MediaControlEvent::Next => MediaAction::Next,
        MediaControlEvent::Previous => MediaAction::Previous,
        MediaControlEvent::Stop => MediaAction::Stop,
        MediaControlEvent::SetPosition(MediaPosition(position)) => {
            MediaAction::SeekTo(position.as_millis() as u64)
        }
        MediaControlEvent::SeekBy(direction, by) => {
            let ms = by.as_millis() as i64;
            MediaAction::SeekBy(if direction == SeekDirection::Backward {
                -ms
            } else {
                ms
            })
        }
        _ => return None,
    })
}

/// The system overlay (`souvlaki` in the app, a fake in tests).
trait Overlay {
    fn set_metadata(&mut self, track: &MediaTrack);
    fn set_playback(&mut self, playback: MediaPlayback);
}

/// The addresses to try for a cover file. The first is the form version 1 handed over. `souvlaki`
/// only cuts off `file://` and Windows is picky about what is left, so the plain Windows path
/// follows in case the first one is refused.
fn cover_urls(path: &Path) -> [String; 2] {
    let path = path.to_string_lossy();
    let forward = path.replace('\\', "/");
    [
        format!("file:///{}", forward.trim_start_matches('/')),
        format!("file://{}", path.replace('/', "\\")),
    ]
}

fn metadata<'a>(track: &'a MediaTrack, cover_url: Option<&'a str>) -> MediaMetadata<'a> {
    MediaMetadata {
        title: Some(&track.title),
        artist: Some(&track.artist),
        album: track.album.as_deref(),
        cover_url,
        duration: track.duration_ms.map(Duration::from_millis),
    }
}

struct SystemOverlay(souvlaki::MediaControls);

impl Overlay for SystemOverlay {
    fn set_metadata(&mut self, track: &MediaTrack) {
        let urls = track.cover.as_deref().map(cover_urls);
        for url in urls.into_iter().flatten() {
            match self.0.set_metadata(metadata(track, Some(&url))) {
                Ok(()) => return,
                Err(e) => log::warn!("media controls: the cover was not taken: {e:?}"),
            }
        }
        // A cover that fails stops the whole update, so title and artist are sent without it.
        if let Err(e) = self.0.set_metadata(metadata(track, None)) {
            log::warn!("media controls: the track could not be shown: {e:?}");
        }
    }

    fn set_playback(&mut self, playback: MediaPlayback) {
        if let Err(e) = self.0.set_playback(playback) {
            log::warn!("media controls: the play state could not be shown: {e:?}");
        }
    }
}

/// The play state `elapsed` after it was reported: the position has moved on while playing.
fn playback_after(playing: bool, position_ms: u64, elapsed: Duration) -> MediaPlayback {
    let moved = if playing { elapsed } else { Duration::ZERO };
    let progress = Some(MediaPosition(Duration::from_millis(position_ms) + moved));
    if playing {
        MediaPlayback::Playing { progress }
    } else {
        MediaPlayback::Paused { progress }
    }
}

/// What the overlay shows.
#[derive(Default)]
struct Shown {
    track: Option<MediaTrack>,
    /// Play state, position and when they arrived.
    playback: Option<(bool, u64, Instant)>,
}

impl Shown {
    fn apply(&mut self, overlay: &mut impl Overlay, command: Command, now: Instant) {
        match command {
            Command::Track(track) => {
                // The same track again means its cover has arrived.
                let again = self.track.as_ref().is_some_and(|old| {
                    old.title == track.title
                        && old.artist == track.artist
                        && old.album == track.album
                        && old.duration_ms == track.duration_ms
                });
                if !again {
                    self.playback = None;
                }
                overlay.set_metadata(&track);
                // The metadata was sent anew: put the timeline where it is by now.
                if let Some((playing, position_ms, at)) = self.playback {
                    let elapsed = now.saturating_duration_since(at);
                    overlay.set_playback(playback_after(playing, position_ms, elapsed));
                }
                self.track = Some(track);
            }
            Command::Playback {
                playing,
                position_ms,
            } => {
                self.playback = Some((playing, position_ms, now));
                overlay.set_playback(playback_after(playing, position_ms, Duration::ZERO));
            }
            Command::Clear => {
                self.track = None;
                self.playback = None;
                overlay.set_playback(MediaPlayback::Stopped);
            }
        }
    }
}

/// The thread of its own: it owns the platform objects until the last sender is gone.
fn run(
    window: isize,
    on_action: impl Fn(MediaAction) + Send + 'static,
    commands: &Receiver<Command>,
) {
    let config = PlatformConfig {
        dbus_name: "musify",
        display_name: "Musify",
        // `souvlaki` takes the HWND as an untyped pointer.
        hwnd: Some(window as *mut c_void),
    };
    let mut controls = match souvlaki::MediaControls::new(config) {
        Ok(controls) => controls,
        Err(e) => {
            log::warn!("media controls unavailable: {e:?}");
            return;
        }
    };
    let attached = controls.attach(move |event| {
        if let Some(action) = action_for(event) {
            on_action(action);
        }
    });
    if let Err(e) = attached {
        log::warn!("media controls: cannot attach: {e:?}");
        return;
    }

    let mut overlay = SystemOverlay(controls);
    let mut shown = Shown::default();
    while let Ok(command) = commands.recv() {
        shown.apply(&mut overlay, command, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake(Vec<String>);

    impl Overlay for Fake {
        fn set_metadata(&mut self, track: &MediaTrack) {
            self.0
                .push(format!("{} cover:{}", track.title, track.cover.is_some()));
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

    fn track(title: &str, cover: Option<&str>) -> Command {
        Command::Track(MediaTrack {
            title: title.into(),
            artist: "A".into(),
            album: None,
            duration_ms: Some(180_000),
            cover: cover.map(PathBuf::from),
        })
    }

    #[test]
    fn a_late_cover_keeps_the_timeline_and_a_new_track_drops_it() {
        let (mut shown, mut overlay) = (Shown::default(), Fake::default());
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(2);
        let playing = Command::Playback {
            playing: true,
            position_ms: 1000,
        };
        shown.apply(&mut overlay, track("1", None), t0);
        shown.apply(&mut overlay, playing, t0);
        shown.apply(&mut overlay, track("1", Some("c.img")), later);
        shown.apply(&mut overlay, track("2", None), later);
        shown.apply(&mut overlay, Command::Clear, later);
        assert_eq!(
            overlay.0,
            [
                "1 cover:false",
                "playing 1000",
                "1 cover:true",
                "playing 3000",
                "2 cover:false",
                "stopped"
            ]
        );
    }

    #[test]
    fn a_paused_position_does_not_move() {
        assert_eq!(
            playback_after(false, 500, Duration::from_secs(9)),
            MediaPlayback::Paused {
                progress: Some(MediaPosition(Duration::from_millis(500)))
            }
        );
    }

    #[test]
    fn cover_address_has_the_form_of_version_1() {
        let [first, second] = cover_urls(Path::new(r"C:\Users\x\cache\media-cover.0.img"));
        assert_eq!(first, "file:///C:/Users/x/cache/media-cover.0.img");
        assert_eq!(second, r"file://C:\Users\x\cache\media-cover.0.img");
    }

    #[test]
    fn buttons_become_actions() {
        let by = Duration::from_secs(5);
        assert_eq!(
            action_for(MediaControlEvent::SeekBy(SeekDirection::Backward, by)),
            Some(MediaAction::SeekBy(-5000))
        );
        assert_eq!(
            action_for(MediaControlEvent::SetPosition(MediaPosition(by))),
            Some(MediaAction::SeekTo(5000))
        );
        assert_eq!(action_for(MediaControlEvent::Raise), None);
    }
}
