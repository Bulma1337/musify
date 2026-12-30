//! What plays next: the play context, its order (shuffle), the tracks queued by hand and repeat.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::model::{Track, Tracks};
use crate::player_shuffle::{Random, interleave, shuffle_order};
use crate::reorder::move_items;
use crate::settings::ShuffleAlgorithm;

const MAX_HISTORY: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ContextKind {
    Album,
    Playlist,
    Artist,
    Liked,
    Search,
    Genre,
    Queue,
    Mix,
}

impl ContextKind {
    /// As stored in the listening history.
    pub fn name(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Playlist => "playlist",
            Self::Artist => "artist",
            Self::Liked => "liked",
            Self::Search => "search",
            Self::Genre => "genre",
            Self::Queue => "queue",
            Self::Mix => "mix",
        }
    }
}

/// Where the current queue came from ("Next from: …", and the "now playing" marks).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlayContext {
    #[serde(rename = "type")]
    pub kind: ContextKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
}

impl PlayContext {
    pub fn new(kind: ContextKind, id: Option<&str>, name: &str) -> Self {
        Self {
            kind,
            id: id.map(str::to_owned),
            name: name.to_owned(),
        }
    }

    /// The same album, playlist … whatever its name is by now.
    pub fn is_same(&self, kind: ContextKind, id: Option<&str>) -> bool {
        self.kind == kind && self.id.as_deref() == id
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShuffleMode {
    #[default]
    Off,
    Shuffle,
    /// Shuffle+: with recommendations mixed in.
    Smart,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QueueItem {
    /// Unique per queue entry (the same track may appear twice). Never contains `#`.
    pub key: Arc<str>,
    pub track: Arc<Track>,
    /// Added by hand: plays before the context continues.
    #[serde(default)]
    pub manual: bool,
    /// Added by Shuffle+ or autoplay, not part of the original context.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recommended: bool,
    /// Removed from the upcoming list by the user: stays out when the order is rebuilt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

impl QueueItem {
    fn new(track: Arc<Track>) -> Self {
        // Keys are saved with the queue, so they have to stay unique across restarts.
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let now = chrono::Utc::now().timestamp_millis();
        Self {
            key: format!("q{now:x}-{count:x}").into(),
            track,
            manual: false,
            recommended: false,
            removed: false,
        }
    }

    fn manual(track: Arc<Track>) -> Self {
        Self {
            manual: true,
            ..Self::new(track)
        }
    }

    fn recommended(track: Arc<Track>) -> Self {
        Self {
            recommended: true,
            ..Self::new(track)
        }
    }
}

/// The step after the current item.
#[derive(Clone, Debug, PartialEq)]
struct Step {
    item: QueueItem,
    order_index: usize,
}

/// The lists are shared with the snapshots that get saved, so taking one costs nothing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Queue {
    pub context: Option<PlayContext>,
    /// Tracks of the context in its order, recommendations appended at the end.
    pub(super) context_items: Arc<Vec<QueueItem>>,
    /// Playback order over `context_items` (their own order unless shuffled).
    pub(super) order: Arc<Vec<usize>>,
    /// Position in `order` of the current context track.
    pub(super) order_index: usize,
    pub(super) manual_queue: Arc<Vec<QueueItem>>,
    pub(super) current: Option<QueueItem>,
    /// Played before, newest first.
    #[serde(skip)]
    pub(super) history: Vec<QueueItem>,
    pub(super) shuffle: ShuffleMode,
    pub(super) repeat: RepeatMode,
}

impl Queue {
    pub fn current(&self) -> Option<&QueueItem> {
        self.current.as_ref()
    }

    pub fn shuffle(&self) -> ShuffleMode {
        self.shuffle
    }

    pub fn repeat(&self) -> RepeatMode {
        self.repeat
    }

    /// Tracks queued by hand, in play order.
    pub fn manual(&self) -> &[QueueItem] {
        &self.manual_queue
    }

    pub fn history(&self) -> &[QueueItem] {
        &self.history
    }

    /// Number of context tracks after the current one.
    pub fn upcoming_len(&self) -> usize {
        self.order.len().saturating_sub(self.order_index + 1)
    }

    /// The context track at `index` after the current one, in play order.
    pub fn upcoming(&self, index: usize) -> Option<&QueueItem> {
        self.at(self.order_index + 1 + index)
    }

    pub fn upcoming_items(&self) -> impl Iterator<Item = &QueueItem> {
        (0..self.upcoming_len()).filter_map(|i| self.upcoming(i))
    }

    fn at(&self, order_index: usize) -> Option<&QueueItem> {
        self.context_items.get(*self.order.get(order_index)?)
    }

    /// A saved queue whose parts do not belong together must not crash the app.
    pub(super) fn repair(&mut self) {
        let len = self.context_items.len();
        if self.order.iter().any(|&i| i >= len) {
            self.order = Arc::new((0..len).collect());
        }
        self.order_index = self.order_index.min(self.order.len().saturating_sub(1));
    }

    fn remember_current(&mut self) {
        if let Some(current) = self.current.clone() {
            self.history.insert(0, current);
            self.history.truncate(MAX_HISTORY);
        }
    }

    fn play_order(items: &[Arc<Track>], first: usize, algorithm: ShuffleAlgorithm) -> Vec<usize> {
        shuffle_order(items, first, algorithm, &mut Random::from_entropy())
    }

    /// A new context, starting with the track at `start`.
    pub(super) fn start(
        &mut self,
        tracks: Tracks,
        start: usize,
        context: PlayContext,
        algorithm: ShuffleAlgorithm,
    ) {
        let start = start.min(tracks.len().saturating_sub(1));
        self.remember_current();
        // Shuffle+ recommendations belong to one context; a new one starts as plain shuffle.
        if self.shuffle == ShuffleMode::Smart {
            self.shuffle = ShuffleMode::Shuffle;
        }
        let order = match self.shuffle {
            ShuffleMode::Off => (0..tracks.len()).collect(),
            _ => Self::play_order(&tracks, start, algorithm),
        };
        self.order_index = order.iter().position(|&i| i == start).unwrap_or(0);
        self.order = Arc::new(order);
        self.context = Some(context);
        self.set_items(tracks.into_iter().map(QueueItem::new).collect());
        self.current = self.at(self.order_index).cloned();
    }

    /// A saved queue in its order, without shuffle.
    pub(super) fn restore(&mut self, tracks: Tracks, index: usize, context: PlayContext) {
        self.shuffle = ShuffleMode::Off;
        self.manual_queue = Arc::default();
        self.start(tracks, index, context, ShuffleAlgorithm::Random);
    }

    fn set_items(&mut self, items: Vec<QueueItem>) {
        self.context_items = Arc::new(items);
    }

    pub(super) fn clear(&mut self) {
        *self = Self {
            shuffle: self.shuffle,
            repeat: self.repeat,
            ..Self::default()
        };
    }

    /// Where the queue goes after the current item, ignoring repeat-one (that repeats the item, see
    /// `peek_next`). At the end the context starts over with repeat-all; a skip by the user also
    /// starts over with repeat-one, since repeat is on either way.
    fn following(&self, user_skip: bool) -> Option<Step> {
        if let Some(item) = self.manual_queue.first() {
            return Some(Step {
                item: item.clone(),
                order_index: self.order_index,
            });
        }
        let mut order_index = self.order_index + 1;
        if order_index >= self.order.len() {
            let loops =
                self.repeat == RepeatMode::All || (user_skip && self.repeat == RepeatMode::One);
            if !loops {
                return None;
            }
            order_index = 0;
        }
        Some(Step {
            item: self.at(order_index)?.clone(),
            order_index,
        })
    }

    /// The item to preload after the current one (repeat-one repeats the current item).
    pub fn peek_next(&self) -> Option<QueueItem> {
        let current = self.current.as_ref()?;
        if self.repeat == RepeatMode::One {
            return Some(current.clone());
        }
        Some(self.following(false)?.item)
    }

    fn take(&mut self, step: Step) {
        self.remember_current();
        if step.item.manual {
            Arc::make_mut(&mut self.manual_queue).remove(0);
        }
        self.order_index = step.order_index;
        self.current = Some(step.item);
    }

    /// The user skips forward. False at the end of the queue.
    pub(super) fn next(&mut self) -> bool {
        let Some(step) = self.following(true) else {
            return false;
        };
        self.take(step);
        true
    }

    /// One track back. At the first track, repeat (all or one) goes on with the last one. False when
    /// the current track should start over instead.
    pub(super) fn previous(&mut self) -> bool {
        let at_start = self.order_index == 0;
        let wraps = at_start && self.repeat != RepeatMode::Off && self.order.len() > 1;
        if self.current.as_ref().is_none_or(|c| c.manual) || (at_start && !wraps) {
            return false;
        }
        let order_index = if at_start {
            self.order.len() - 1
        } else {
            self.order_index - 1
        };
        let Some(item) = self.at(order_index).cloned() else {
            return false;
        };
        self.order_index = order_index;
        self.current = Some(item);
        true
    }

    /// Goes to a queued item, skipping everything before it.
    pub(super) fn jump_to(&mut self, key: &str) -> bool {
        if let Some(index) = self.manual_queue.iter().position(|i| &*i.key == key) {
            self.remember_current();
            self.current = Arc::make_mut(&mut self.manual_queue)
                .drain(..=index)
                .next_back();
            return true;
        }
        let position = |&i: &usize| self.context_items.get(i).is_some_and(|c| &*c.key == key);
        let Some(order_index) = self.order.iter().position(position) else {
            return false;
        };
        self.remember_current();
        self.order_index = order_index;
        self.current = self.at(order_index).cloned();
        true
    }

    /// The engine moved on to `key` by itself (gapless, crossfade). Usually that is the next item; if
    /// the queue was changed at that very moment it is another one, and the queue follows.
    pub(super) fn advance_to(&mut self, key: &str) -> bool {
        match self.following(false) {
            Some(step) if &*step.item.key == key => {
                self.take(step);
                true
            }
            _ => self.jump_to(key),
        }
    }

    /// The item after the current one cannot be played: step over it without playing it.
    pub(super) fn skip_upcoming(&mut self, key: &str) -> bool {
        let Some(step) = self.following(false).filter(|s| &*s.item.key == key) else {
            return false;
        };
        if self.current.as_ref().is_some_and(|c| &*c.key == key) {
            return false;
        }
        if step.item.manual {
            Arc::make_mut(&mut self.manual_queue).remove(0);
        } else {
            self.order_index = step.order_index;
        }
        true
    }

    /// `recommendations` are mixed in for Shuffle+.
    pub(super) fn set_shuffle(
        &mut self,
        mode: ShuffleMode,
        recommendations: Tracks,
        algorithm: ShuffleAlgorithm,
    ) {
        self.shuffle = mode;
        // Where the context stands: at the current track or, while a queued one plays, the last one
        // before it.
        let cursor = self
            .current
            .as_ref()
            .filter(|c| !c.manual)
            .or_else(|| self.at(self.order_index))
            .map(|c| c.key.clone());
        let is_cursor = |item: &QueueItem| Some(&item.key) == cursor.as_ref();
        // Drop earlier recommendations (they are always at the end), but not the one the queue stands
        // at. Removed entries stay listed, outside the order.
        let mut items: Vec<QueueItem> = self
            .context_items
            .iter()
            .filter(|i| !i.recommended || is_cursor(i))
            .cloned()
            .collect();
        let live: Vec<usize> = (0..items.len()).filter(|&i| !items[i].removed).collect();
        if live.is_empty() {
            return;
        }
        let at = items.iter().position(is_cursor).unwrap_or(0);
        let mut order = if mode == ShuffleMode::Off {
            live
        } else {
            let tracks: Vec<_> = live.iter().map(|&i| items[i].track.clone()).collect();
            let first = live.iter().position(|&i| i == at).unwrap_or(0);
            Self::play_order(&tracks, first, algorithm)
                .into_iter()
                .map(|i| live[i])
                .collect()
        };
        if mode == ShuffleMode::Off && items[at].recommended {
            // A recommendation has no place in the context: go on after the last context track heard.
            let heard = (0..self.order_index)
                .rev()
                .filter_map(|i| self.at(i))
                .find(|i| !i.recommended)
                .map(|i| i.key.clone());
            order.retain(|&i| i != at);
            let after = order
                .iter()
                .position(|&i| Some(&items[i].key) == heard.as_ref());
            order.insert(after.map_or(0, |i| i + 1), at);
        }
        if mode == ShuffleMode::Smart {
            let from = items.len();
            for track in recommendations {
                // Also drops repeats among the recommendations themselves.
                if items.iter().all(|i| i.track.id != track.id) {
                    items.push(QueueItem::recommended(track));
                }
            }
            let extra: Vec<usize> = (from..items.len()).collect();
            if !extra.is_empty() {
                let rest = interleave(&order[1..], &extra, 3);
                order.truncate(1);
                order.extend(rest);
            }
        }
        self.order_index = order.iter().position(|&i| i == at).unwrap_or(0);
        self.order = Arc::new(order);
        self.set_items(items);
    }

    pub(super) fn cycle_repeat(&mut self) {
        self.repeat = match self.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
    }

    pub(super) fn add_to_queue(&mut self, tracks: Tracks) {
        Arc::make_mut(&mut self.manual_queue).extend(tracks.into_iter().map(QueueItem::manual));
    }

    pub(super) fn play_next(&mut self, tracks: Tracks) {
        let items = tracks.into_iter().map(QueueItem::manual);
        Arc::make_mut(&mut self.manual_queue).splice(0..0, items);
    }

    /// Reorders the tracks queued by hand (`to` is an insertion index in the current list).
    pub(super) fn move_manual(&mut self, from: &[usize], to: usize) {
        self.manual_queue = Arc::new(move_items(&self.manual_queue, from, to));
    }

    /// Reorders the upcoming context tracks (indices as in `upcoming`).
    pub(super) fn move_upcoming(&mut self, from: &[usize], to: usize) {
        let head = (self.order_index + 1).min(self.order.len());
        let moved = move_items(&self.order[head..], from, to);
        Arc::make_mut(&mut self.order).splice(head.., moved);
    }

    pub(super) fn remove(&mut self, keys: &[Arc<str>]) {
        let drop = |item: &QueueItem| keys.contains(&item.key);
        if self.manual_queue.iter().any(drop) {
            Arc::make_mut(&mut self.manual_queue).retain(|i| !drop(i));
        }
        let head = (self.order_index + 1).min(self.order.len());
        let gone: Vec<usize> = self.order[head..]
            .iter()
            .copied()
            .filter(|&i| drop(&self.context_items[i]))
            .collect();
        if gone.is_empty() {
            return;
        }
        let items = Arc::make_mut(&mut self.context_items);
        for &i in &gone {
            // Marked, so that rebuilding the order (shuffle) does not bring them back.
            items[i].removed = true;
        }
        let order = Arc::make_mut(&mut self.order);
        let upcoming: Vec<usize> = order.drain(head..).collect();
        order.extend(upcoming.into_iter().filter(|&i| !items[i].removed));
    }

    pub(super) fn clear_manual(&mut self) {
        self.manual_queue = Arc::default();
    }

    /// Appends autoplay recommendations after the context, without what was already played.
    pub(super) fn append_recommendations(&mut self, tracks: Tracks) -> bool {
        let from = self.context_items.len();
        for track in tracks {
            let known = |i: &QueueItem| i.track.id == track.id;
            if !self.context_items.iter().any(known) && !self.history.iter().any(known) {
                Arc::make_mut(&mut self.context_items).push(QueueItem::recommended(track));
            }
        }
        let to = self.context_items.len();
        Arc::make_mut(&mut self.order).extend(from..to);
        to > from
    }

    /// Tracks of the context itself: no recommendations, nothing the user removed.
    pub(super) fn originals(&self) -> impl Iterator<Item = &QueueItem> {
        self.context_items
            .iter()
            .filter(|i| !i.recommended && !i.removed)
    }
}
