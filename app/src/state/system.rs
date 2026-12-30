//! Musify in Windows outside of its own window: the icon in the corner of the taskbar, media keys,
//! the buttons of the taskbar preview, notifications and Discord. And what closing the window does.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::prelude::*;
use gpui::{App, Context, Entity, Global, Task, Window};
use musify_core::cover_match::signature_from_bytes;
use musify_core::i18n::t;
use musify_core::model::{StarrableKind, Track};
use musify_core::player::MediaAction;
use musify_core::public_covers::public_cover_url;
use musify_core::session::SessionStatus;
use musify_core::{io, paths};
use musify_platform::discord::{Discord, Presence};
use musify_platform::media::{MediaControls, MediaTrack};
use musify_platform::notify;
use musify_platform::thumbbar::{ThumbBar, ThumbButton, ThumbLabels, ThumbState};
use musify_platform::tray::{Tray, TrayAction, TrayLabels, TrayState};
use musify_platform::window::NativeWindow;

use super::actions::{is_starred, set_starred};
use super::images::cover_bytes;
use super::{AppState as _, Models, Services, background, window};

/// Windows shows at most 127 characters beside the icon.
const MAX_TOOLTIP: usize = 120;
const MEDIA_COVER: u32 = 512;
const SIGNATURE_COVER: u32 = 64;
/// Playback that is this far from where it should be was moved by the user.
const JUMP: Duration = Duration::from_millis(1200);

/// What the app gets from outside.
pub type Events = UnboundedReceiver<Outside>;

/// What reaches the app from outside, on any thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outside {
    Show,
    Quit,
    Media(MediaAction),
    Thumb(ThumbButton),
}

/// Where what happens outside is sent to. Made before the app starts, for the second start of
/// Musify.
#[derive(Clone)]
pub struct Bell(UnboundedSender<Outside>);

impl Bell {
    pub fn new() -> (Self, Events) {
        let (sender, receiver) = unbounded();
        (Self(sender), receiver)
    }

    pub fn ring(&self, what: Outside) {
        let _ = self.0.unbounded_send(what);
    }
}

/// What playback looks like from outside.
#[derive(Clone, Debug, PartialEq)]
struct Playing {
    /// Key of the queue entry.
    key: Arc<str>,
    track: Arc<Track>,
    playing: bool,
}

/// Where playback was reported to be, and when.
struct Reported {
    position_ms: u64,
    at: Instant,
    playing: bool,
}

impl Reported {
    fn expected_ms(&self, now: Instant) -> u64 {
        let moved = if self.playing {
            now.saturating_duration_since(self.at).as_millis() as u64
        } else {
            0
        };
        self.position_ms + moved
    }

    fn is_jump(&self, position_ms: u64, now: Instant) -> bool {
        self.expected_ms(now).abs_diff(position_ms) > JUMP.as_millis() as u64
    }
}

pub struct System {
    window: NativeWindow,
    bell: Bell,
    tray: Option<Tray>,
    tray_state: TrayState,
    media: MediaControls,
    thumbs: ThumbBar,
    thumb_state: Option<ThumbState>,
    discord: Discord,
    shown: Option<Playing>,
    reported: Reported,
    /// What Discord shows was made with these settings (status on, covers on).
    presence: (bool, bool),
    /// Looks up the cover for Discord.
    looking_up: Option<Task<()>>,
    active: bool,
    quitting: bool,
}

struct GlobalSystem(Entity<System>);

impl Global for GlobalSystem {}

/// Once the window is open.
pub fn start(bell: Bell, mut events: Events, window: &mut Window, cx: &mut App) {
    let Some(native) = window::native(window) else {
        log::warn!("no window handle: media keys and the tray icon don't work");
        return;
    };
    notify::init(&paths::identifier(), "Musify");
    io::run(give_notifications_a_picture);
    let system = cx.new(|cx| {
        cx.observe_window_activation(window, |this: &mut System, window, _| {
            this.active = window.is_window_active();
        })
        .detach();
        let mut system = System::new(native, bell, cx);
        // Not at all when started in the corner of the taskbar.
        system.active = window.is_window_active();
        system
    });
    cx.set_global(GlobalSystem(system));
    window.on_window_should_close(cx, |_, cx| close_requested(cx));
    window
        .spawn(cx, async move |cx| {
            while let Some(event) = events.next().await {
                if cx.update(|_, cx| handle(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
}

fn system(cx: &App) -> Option<Entity<System>> {
    cx.try_global::<GlobalSystem>().map(|it| it.0.clone())
}

/// Whether the window may close. With "keep running in the background" it is only hidden.
fn close_requested(cx: &mut App) -> bool {
    let Some(system) = system(cx) else {
        return true;
    };
    let quitting = system.read(cx).quitting;
    if quitting || !cx.settings().close_to_tray || system.read(cx).tray.is_none() {
        return true;
    }
    let native = system.read(cx).window;
    // Later: the window is in the middle of handling the click.
    cx.spawn(async move |_| native.hide()).detach();
    false
}

/// The app closes: takes back what others show.
pub fn shut_down(cx: &mut App) {
    if let Some(system) = system(cx) {
        system.update(cx, |system, _| {
            system.tray = None;
            system.media.clear();
            system.discord.close();
        });
    }
}

fn handle(event: Outside, cx: &mut App) {
    match event {
        Outside::Show => {
            if let Some(system) = system(cx) {
                let native = system.read(cx).window;
                cx.spawn(async move |_| native.show()).detach();
            }
        }
        Outside::Quit => {
            if let Some(system) = system(cx) {
                system.update(cx, |system, _| system.quitting = true);
            }
            cx.quit();
        }
        Outside::Media(action) => cx.update_player(|player| player.media_action(action)),
        Outside::Thumb(ThumbButton::Like) => {
            if let Some(track) = cx.player().track().cloned() {
                let on = is_starred(StarrableKind::Track, &track.id, track.starred, cx);
                set_starred(StarrableKind::Track, vec![track.id.clone()], !on, cx);
            }
        }
        Outside::Thumb(ThumbButton::Previous) => cx.update_player(|player| player.previous()),
        Outside::Thumb(ThumbButton::Toggle) => cx.update_player(|player| player.toggle_play()),
        Outside::Thumb(ThumbButton::Next) => cx.update_player(|player| player.next()),
    }
}

fn tooltip(track: Option<&Track>) -> String {
    let Some(track) = track else {
        return "Musify".into();
    };
    let line = format!("{} – {}", track.title, track.artist_line);
    if line.chars().count() <= MAX_TOOLTIP {
        return line;
    }
    let mut short: String = line.chars().take(MAX_TOOLTIP - 1).collect();
    short.push('…');
    short
}

fn tray_state(cx: &App) -> TrayState {
    let player = cx.player();
    TrayState {
        labels: TrayLabels {
            open: t("tray.open"),
            play: t("player.play"),
            pause: t("player.pause"),
            next: t("player.next"),
            previous: t("player.previous"),
            quit: t("tray.quit"),
        },
        playing: player.is_playing(),
        has_track: player.current().is_some(),
        tooltip: tooltip(player.track().map(|track| &**track)),
    }
}

/// The buttons are there while a server is connected.
fn thumb_state(cx: &App) -> Option<ThumbState> {
    if cx.session().status != SessionStatus::Ready {
        return None;
    }
    let player = cx.player();
    let liked = player
        .track()
        .is_some_and(|track| is_starred(StarrableKind::Track, &track.id, track.starred, cx));
    Some(ThumbState {
        playing: player.is_playing(),
        liked,
        has_track: player.current().is_some(),
        labels: ThumbLabels {
            like: t("menu.addToLiked"),
            unlike: t("menu.removeFromLiked"),
            play: t("player.play"),
            pause: t("player.pause"),
            previous: t("player.previous"),
            next: t("player.next"),
        },
    })
}

fn playing(cx: &App) -> Option<Playing> {
    let player = cx.player();
    player.current().map(|item| Playing {
        key: item.key.clone(),
        track: item.track.clone(),
        playing: player.is_playing(),
    })
}

impl System {
    fn new(window: NativeWindow, bell: Bell, cx: &mut Context<Self>) -> Self {
        let state = tray_state(cx);
        let icon = include_bytes!("../../../packaging/windows/icon.ico");
        let ring = bell.clone();
        let tray = Tray::new(icon, &state, move |action| {
            ring.ring(match action {
                TrayAction::Open => Outside::Show,
                TrayAction::Quit => Outside::Quit,
                TrayAction::TogglePlay => Outside::Media(MediaAction::Toggle),
                TrayAction::Next => Outside::Media(MediaAction::Next),
                TrayAction::Previous => Outside::Media(MediaAction::Previous),
            });
        });
        let (keys, buttons) = (bell.clone(), bell.clone());
        let mut this = Self {
            window,
            bell,
            tray: tray
                .map_err(|e| log::warn!("no icon in the corner of the taskbar: {e}"))
                .ok(),
            tray_state: state,
            media: MediaControls::new(window.handle(), move |action| {
                keys.ring(Outside::Media(action));
            }),
            thumbs: ThumbBar::new(window.handle(), move |button| {
                buttons.ring(Outside::Thumb(button));
            }),
            thumb_state: None,
            discord: Discord::start(),
            shown: None,
            reported: Reported {
                position_ms: 0,
                at: Instant::now(),
                playing: false,
            },
            presence: (false, false),
            looking_up: None,
            active: false,
            quitting: false,
        };
        let models = cx.global::<Models>().clone();
        cx.observe(&models.player, |this, _, cx| this.update(cx))
            .detach();
        cx.observe(&models.settings, |this, _, cx| this.update(cx))
            .detach();
        cx.observe(&models.session, |this, _, cx| this.update(cx))
            .detach();
        cx.observe(&models.changes, |this, _, cx| this.update(cx))
            .detach();
        cx.observe(&models.progress, |this, _, cx| this.moved(cx))
            .detach();
        this.update(cx);
        this
    }

    /// Passes on what has changed.
    fn update(&mut self, cx: &mut Context<Self>) {
        let state = tray_state(cx);
        if state != self.tray_state {
            if let Some(tray) = &mut self.tray {
                tray.update(&state);
            }
            self.tray_state = state;
        }
        let state = thumb_state(cx);
        if state != self.thumb_state {
            match &state {
                Some(state) => self.thumbs.update(state),
                None => self.thumbs.clear(),
            }
            self.thumb_state = state;
        }

        let now = playing(cx);
        let settings = cx.settings();
        let presence = (settings.discord_presence, settings.discord_covers);
        let new_presence = std::mem::replace(&mut self.presence, presence) != presence;
        if now == self.shown && !new_presence {
            return;
        }
        let before = std::mem::replace(&mut self.shown, now);
        let key = |playing: &Option<Playing>| playing.as_ref().map(|playing| playing.key.clone());
        let new_track = key(&before) != key(&self.shown);
        if new_track {
            self.show_track(cx);
            self.notify(cx);
        }
        self.show_position(cx);
        self.show_presence(cx);
    }

    /// The position changed: only jumps matter to the others, they go on counting themselves.
    fn moved(&mut self, cx: &mut Context<Self>) {
        let position = cx.progress().position_ms;
        if self.shown.is_some() && self.reported.is_jump(position, Instant::now()) {
            self.show_position(cx);
            self.show_presence(cx);
        }
    }

    /// Title and cover for the media overlay.
    fn show_track(&self, cx: &mut Context<Self>) {
        let Some(shown) = &self.shown else {
            self.media.clear();
            return;
        };
        let track = shown.track.clone();
        let info = MediaTrack {
            title: track.title.clone(),
            artist: track.artist_line.clone(),
            album: track.album.as_ref().map(|album| album.name.clone()),
            duration_ms: Some(track.duration_ms).filter(|ms| *ms > 0),
            cover: None,
        };
        self.media.set_track(info.clone());
        let services = cx.services().clone();
        let (this, key) = (cx.weak_entity(), shown.key.clone());
        background(
            cx,
            move || {
                let image = own_cover(&track, MEDIA_COVER, &services)?;
                store(&paths::cache_dir().join("media-cover.img"), &image)
            },
            move |cover, cx| {
                let Some(cover) = cover else { return };
                let _ = this.update(cx, |this, cx| {
                    if this.shown.as_ref().is_some_and(|shown| shown.key == key) {
                        this.media.set_track(MediaTrack {
                            cover: Some(cover),
                            ..info
                        });
                        this.show_position(cx);
                    }
                });
            },
        );
    }

    fn show_position(&mut self, cx: &Context<Self>) {
        let Some(shown) = &self.shown else { return };
        self.reported = Reported {
            position_ms: cx.progress().position_ms,
            at: Instant::now(),
            playing: shown.playing,
        };
        self.media
            .set_playback(shown.playing, self.reported.position_ms);
    }

    fn notify(&self, cx: &Context<Self>) {
        let Some(shown) = &self.shown else { return };
        if shown.playing && !self.active && cx.settings().notify_track_change {
            let bell = self.bell.clone();
            notify::show(&shown.track.title, &shown.track.artist_line, move || {
                bell.ring(Outside::Show);
            });
        }
    }

    fn show_presence(&mut self, cx: &mut Context<Self>) {
        self.looking_up = None;
        let (on, covers) = self.presence;
        let Some(shown) = self.shown.clone().filter(|_| on) else {
            self.discord.set(None);
            return;
        };
        if !covers {
            self.send_presence(&shown, None, cx);
            return;
        }
        let services = cx.services().clone();
        let track = shown.track.clone();
        let (sender, found) = futures::channel::oneshot::channel();
        io::run(move || {
            let own = || signature_from_bytes(&own_cover(&track, SIGNATURE_COVER, &services)?);
            let _ = sender.send(public_cover_url(&track, own));
        });
        self.looking_up = Some(cx.spawn(async move |this, cx| {
            let cover = found.await.ok().flatten();
            // The position is read afterwards, because looking up can take seconds.
            let _ = this.update(cx, |this, cx| this.send_presence(&shown, cover, cx));
        }));
    }

    fn send_presence(&self, shown: &Playing, cover: Option<String>, cx: &Context<Self>) {
        let progress = cx.progress();
        let track = &shown.track;
        let duration = Some(progress.duration_ms)
            .filter(|ms| *ms > 0)
            .unwrap_or(track.duration_ms);
        self.discord.set(Some(Presence {
            title: track.title.clone(),
            artists: track.artist_line.clone(),
            album: track.album.as_ref().map(|album| album.name.clone()),
            cover_url: cover,
            duration_ms: Some(duration).filter(|ms| *ms > 0),
            position_ms: progress.position_ms,
            playing: shown.playing,
            paused_label: t("player.pausedState"),
        }));
    }
}

/// Windows wants a file for the picture beside the app's name.
fn give_notifications_a_picture() {
    let picture = include_bytes!("../../../packaging/windows/icon.png");
    let path = paths::cache_dir().join("notification.png");
    let there = path
        .metadata()
        .is_ok_and(|file| file.len() == picture.len() as u64);
    if !there && let Err(e) = std::fs::write(&path, picture) {
        log::info!("notifications have no picture: {e}");
        return;
    }
    notify::set_icon(&path);
}

/// The cover of a track as the music server has it. Blocks.
fn own_cover(track: &Track, size: u32, services: &Services) -> Option<Vec<u8>> {
    let provider = services.session.state().provider.clone()?;
    if provider.server().id != track.server_id {
        return None;
    }
    cover_bytes(&*provider, track.cover.as_deref()?, size, services)
}

/// Two names in turn: Windows keeps showing the old picture of a file it has seen.
fn store(path: &Path, image: &[u8]) -> Option<std::path::PathBuf> {
    static TURN: AtomicU64 = AtomicU64::new(0);
    let turn = TURN.fetch_add(1, Ordering::Relaxed) % 2;
    let path = path.with_extension(format!("{turn}.img"));
    std::fs::write(&path, image)
        .map_err(|e| log::info!("the cover for the media overlay could not be saved: {e}"))
        .ok()
        .map(|()| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_are_cut_beside_the_icon() {
        assert_eq!(tooltip(None), "Musify");
        let track = |title: String| Track {
            title,
            artist_line: "B".into(),
            ..Track::default()
        };
        assert_eq!(tooltip(Some(&track("A".into()))), "A – B");
        let long = tooltip(Some(&track("ä".repeat(300))));
        assert_eq!(long.chars().count(), MAX_TOOLTIP);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn jumps_are_told_apart_from_normal_playback() {
        let at = Instant::now();
        let later = at + Duration::from_secs(10);
        let reported = |playing| Reported {
            position_ms: 5_000,
            at,
            playing,
        };
        assert!(!reported(true).is_jump(15_100, later));
        assert!(reported(true).is_jump(5_000, later));
        assert!(!reported(false).is_jump(5_000, later));
        assert!(reported(false).is_jump(60_000, later));
    }
}
