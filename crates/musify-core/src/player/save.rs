//! Saving the queue and the position, on this computer and on the server.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::resume::{ResumeMeta, snapshot};
use super::{Effect, Player, Queue, Volume};
use crate::model::SavedPlayQueue;

const FILE: &str = "player.json";
const KEY: &str = "musify.player";
const VERSION: u32 = 1;
/// The position changes many times a second and the queue can be large: it has a file of its own.
/// Musify 1.x kept both in `player.json`.
const POSITION_FILE: &str = "position.json";
const POSITION_KEY: &str = "musify.player.position";
const META_KEY: &str = "resume";

/// While playing, the position is written at most this often.
const POSITION_EVERY_MS: i64 = 5_000;
/// While playing, the server gets the position this often.
const SERVER_EVERY_MS: i64 = 15_000;
/// The server gets a new track, pause or seek after this pause …
const TRANSPORT_DELAY_MS: i64 = 300;
/// … and changes of the queue after this one.
const QUEUE_DELAY_MS: i64 = 2_000;

#[derive(Clone, Copy, Default)]
pub(super) struct SaveState {
    position_at: i64,
    /// When the last full save was made.
    pub(super) last: i64,
    /// When the next full save is due.
    due: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedPlayer {
    #[serde(flatten)]
    queue: Queue,
    #[serde(default)]
    position_ms: f64,
    #[serde(default)]
    duration_ms: f64,
    #[serde(default = "default_volume")]
    volume: f64,
    #[serde(default)]
    muted: bool,
}

fn default_volume() -> f64 {
    0.8
}

/// Belongs to the queue item `key`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedPosition {
    key: Option<String>,
    position_ms: f64,
    duration_ms: f64,
}

/// Milliseconds as Musify 1.x saved them (with fractions).
fn whole(ms: f64) -> u64 {
    ms.max(0.0).round() as u64
}

impl Player {
    pub(super) fn restore_saved(&mut self) {
        let Some((state, _)) = self.persist.read_state(FILE, KEY) else {
            return;
        };
        let saved: SavedPlayer = match serde_json::from_value(state) {
            Ok(saved) => saved,
            Err(e) => return log::warn!("the saved queue is unreadable: {e}"),
        };
        self.queue = saved.queue;
        self.queue.repair();
        self.volume = Volume {
            level: saved.volume.clamp(0.0, 1.0),
            muted: saved.muted,
        };
        self.position_ms = whole(saved.position_ms);
        self.duration_ms = whole(saved.duration_ms);
        let position: Option<SavedPosition> = self.read_position(POSITION_KEY);
        let key = self.current().map(|c| &*c.key);
        if let Some(saved) = position.filter(|p| p.key.is_some() && p.key.as_deref() == key) {
            self.position_ms = whole(saved.position_ms);
            self.duration_ms = whole(saved.duration_ms);
        }
    }

    fn read_position<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let read = |file| self.persist.read(file, key);
        read(POSITION_FILE).or_else(|| read(FILE))
    }

    /// When and how this computer last played.
    pub(super) fn resume_meta(&self) -> Option<ResumeMeta> {
        self.read_position(META_KEY)
    }

    // --- Called by everything that changes the state -------------------------------------------------

    /// The queue, its modes or the volume changed.
    pub(super) fn queue_changed(&mut self) {
        self.revision += 1;
        self.save_queue();
        self.save_position();
        self.schedule(QUEUE_DELAY_MS);
    }

    /// Something was started, paused or sought.
    pub(super) fn transport_changed(&mut self) {
        self.revision += 1;
        self.save_position();
        self.schedule(TRANSPORT_DELAY_MS);
    }

    /// The position moved on while playing.
    pub(super) fn progressed(&mut self) {
        let now = self.env.now();
        if !self.playing || now - self.save.position_at >= POSITION_EVERY_MS {
            self.save_position();
        }
        if self.playing && now - self.save.last >= SERVER_EVERY_MS {
            self.schedule(0);
        }
    }

    fn save_queue(&self) {
        // Lists are shared, so this is cheap; the background thread writes them out.
        // A network speaker's volume must not become this computer's after a restart.
        let volume = self.local_volume.unwrap_or(self.volume);
        let saved = SavedPlayer {
            queue: self.queue.clone(),
            position_ms: self.position_ms as f64,
            duration_ms: self.duration_ms as f64,
            volume: volume.level,
            muted: volume.muted,
        };
        self.persist.write_later(FILE, KEY, move || {
            let envelope = json!({ "state": saved, "version": VERSION });
            serde_json::to_string(&envelope).map(Value::String)
        });
    }

    fn save_position(&mut self) {
        self.save.position_at = self.env.now();
        let position = SavedPosition {
            key: self.current().map(|c| c.key.to_string()),
            position_ms: self.position_ms as f64,
            duration_ms: self.duration_ms as f64,
        };
        self.persist.write(POSITION_FILE, POSITION_KEY, &position);
    }

    // --- The full save, with the server ----------------------------------------------------------------

    fn schedule(&mut self, delay: i64) {
        if self.current().is_some() {
            self.save.due = Some(self.env.now() + delay);
        }
    }

    /// When `save_if_due` has something to do.
    pub fn next_save(&self) -> Option<i64> {
        self.save.due
    }

    pub fn save_if_due(&mut self) {
        if self.save.due.is_some_and(|due| due <= self.env.now()) {
            self.save_now();
        }
    }

    /// Saves everything, also on the server (before the app closes, and now and then).
    pub fn save_now(&mut self) {
        let now = self.env.now();
        self.save.due = None;
        self.save.last = now;
        let provider = self.env.provider();
        let meta = ResumeMeta {
            saved_at: now,
            was_playing: self.playing,
            server_id: provider.as_ref().map(|p| p.server().id.clone()),
        };
        self.persist.write(POSITION_FILE, META_KEY, &meta);
        if self.current().is_some() {
            self.save_position();
        }
        let Some(provider) = provider
            .filter(|p| p.capabilities().play_queue_sync && !p.is_offline())
            .filter(|_| self.env.settings().sync_queue)
        else {
            return;
        };
        let Some((tracks, index)) = snapshot(&self.queue) else {
            return;
        };
        let current = &tracks[index];
        if current.server_id != provider.server().id {
            return;
        }
        let queue = SavedPlayQueue {
            track_ids: tracks.iter().map(|t| t.id.clone()).collect(),
            current_id: Some(current.id.clone()),
            position_ms: self.position_ms,
            ..SavedPlayQueue::default()
        };
        self.effects.push(Effect::SaveQueue(provider, queue));
    }
}
