//! Lyrics of tracks, and a clock that runs as smoothly as they have to move.

use std::time::{Duration, Instant};

use gpui::App;
use musify_core::lyrics::clock::PlaybackClock;
use musify_core::lyrics::{Resolved, resolve};
use musify_core::model::Track;

use super::{AppState as _, Query};

/// Lyrics don't change while the app runs.
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// What could not be looked up completely is tried again on a later visit.
const SOON: Duration = Duration::from_secs(5 * 60);
/// Reports further from the shown position than this are a jump, not a delay.
const JUMP_MS: u64 = 400;

/// The lyrics of a track: from the file next to its download, the server or LRCLIB.
pub fn lyrics(track: &Track, cx: &mut App) -> Query<Resolved> {
    let online = cx.settings().online_lyrics;
    let name = format!("lyrics/{}/{online}", track.id);
    let asked = track.clone();
    let load = move |stale: Duration, cx: &mut App| {
        let track = asked.clone();
        cx.query(name.clone(), stale, move |fetch| {
            let services = &fetch.services;
            let path = services.downloads.local_path(&track.server_id, &track.id);
            resolve(&*fetch.provider, &track, path.as_deref(), online)
        })
    };
    let known = load(DAY, cx);
    match &known.data {
        Some(found) if !found.complete => load(SOON, cx),
        _ => known,
    }
}

/// The playback position between the player's reports, for views that call `follow_progress` and
/// draw themselves again in between.
#[derive(Default)]
pub struct LyricsClock {
    clock: PlaybackClock,
    /// The last report: queue key, position, running.
    last: Option<(String, u64, bool)>,
}

impl LyricsClock {
    /// The position to show now. Call it once per drawing.
    pub fn position_ms(&mut self, cx: &App) -> u64 {
        let player = cx.player();
        let now = Instant::now();
        let Some(current) = player.current() else {
            self.last = None;
            return 0;
        };
        let position = cx.progress().position_ms;
        let running = is_running(cx);
        let report = (current.key.to_string(), position, running);
        if self.last.as_ref() != Some(&report) {
            let same = self.last.as_ref().is_some_and(|last| last.0 == report.0);
            let jump = !same || self.clock.now(now).abs_diff(position) > JUMP_MS;
            self.clock.update(position, running, now, jump);
            self.last = Some(report);
        }
        self.clock.now(now)
    }
}

/// Whether the position moves: playing, and not waiting for data.
pub fn is_running(cx: &App) -> bool {
    let player = cx.player();
    player.current().is_some() && player.is_playing() && !player.is_buffering()
}
