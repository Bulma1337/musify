//! "Continue where you left off": the queue and position are saved here and (for servers that support
//! it) on the server. At startup, and when the window comes back to the front while nothing plays, the
//! newest state wins: a queue another device saved later replaces the one here. If playback stopped
//! only a short time ago, it continues by itself at the exact position.

use serde::{Deserialize, Serialize};

use super::{ContextKind, Message, PlayContext, Player, Queue};
use crate::model::{SavedPlayQueue, Tracks};

/// Saved queue size around the current track (servers and URLs have limits).
const MAX_BEFORE: usize = 200;
const MAX_AFTER: usize = 800;
/// Two saves this close together are the same moment (clock differences between devices).
const SAME_MOMENT_MS: i64 = 5_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeMeta {
    /// When the state here was saved.
    pub saved_at: i64,
    pub was_playing: bool,
    #[serde(default)]
    pub server_id: Option<String>,
}

/// The queue as one flat list in play order, with the index of the current track.
pub(super) fn snapshot(queue: &Queue) -> Option<(Tracks, usize)> {
    let current = queue.current()?;
    let played = queue.order.iter().take(queue.order_index + 1);
    let mut before: Tracks = played
        .filter_map(|&i| queue.context_items.get(i))
        // While a track queued by hand plays, the context track at the index was already played.
        .filter(|i| i.key != current.key)
        .map(|i| i.track.clone())
        .collect();
    before.drain(..before.len().saturating_sub(MAX_BEFORE));
    let index = before.len();
    before.push(current.track.clone());
    let after = queue.manual().iter().chain(queue.upcoming_items());
    before.extend(after.take(MAX_AFTER).map(|i| i.track.clone()));
    Some((before, index))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decision {
    /// Take over the server's queue.
    Adopt {
        play: bool,
    },
    /// Go on playing what is loaded here.
    Continue,
    Nothing,
}

fn decide(
    local: Option<&ResumeMeta>,
    // When the server's queue was saved, if there is one other than what is loaded here.
    remote_at: Option<i64>,
    now: i64,
    window_min: u32,
) -> Decision {
    let window = i64::from(window_min) * 60_000;
    let recent = |at: i64| window > 0 && now - at <= window;
    let saved_at = local.map_or(0, |l| l.saved_at);
    match (remote_at, local) {
        (Some(at), _) if at > saved_at + SAME_MOMENT_MS => Decision::Adopt { play: recent(at) },
        (_, Some(local)) if local.was_playing && recent(local.saved_at) => Decision::Continue,
        _ => Decision::Nothing,
    }
}

/// What the user had done when the server was asked for its queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResumeTicket(u64);

fn saved_at(remote: &SavedPlayQueue) -> Option<i64> {
    let at = chrono::DateTime::parse_from_rfc3339(remote.changed_at.as_ref()?).ok()?;
    Some(at.timestamp_millis())
}

impl Player {
    /// Before asking the server (`remote::saved_queue`) at startup.
    pub fn begin_resume(&self) -> ResumeTicket {
        ResumeTicket(self.activity)
    }

    /// At startup, once per connection: continues here or takes over a newer queue of another device.
    /// `name` is what the queue is called then.
    pub fn finish_resume(
        &mut self,
        ticket: ResumeTicket,
        remote: Option<SavedPlayQueue>,
        window_min: u32,
        name: &str,
    ) {
        let Some(server) = self.env.provider().map(|p| p.server().id.clone()) else {
            return;
        };
        // The user was faster than the server: keep what they started.
        if ticket.0 != self.activity {
            return;
        }
        let local = self
            .resume_meta()
            .filter(|l| l.server_id.as_ref() == Some(&server));
        let remote = remote.filter(|r| !self.matches(r));
        let remote_at = remote.as_ref().and_then(saved_at);
        match decide(local.as_ref(), remote_at, self.env.now(), window_min) {
            Decision::Adopt { play } => {
                if let Some(remote) = remote {
                    self.adopt(remote, play, name);
                }
            }
            Decision::Continue => {
                if self.track().is_some_and(|t| t.server_id == server) {
                    self.set_playing(true);
                }
            }
            Decision::Nothing => {}
        }
    }

    /// Whether to look for a newer queue when the window comes back to the front.
    pub fn wants_remote_queue(&self) -> bool {
        !self.playing
    }

    /// Back at the computer while nothing plays: maybe another device went on in the meantime.
    pub fn offer_remote_queue(&mut self, ticket: ResumeTicket, remote: SavedPlayQueue, name: &str) {
        let newer = saved_at(&remote).is_some_and(|at| at > self.save.last + SAME_MOMENT_MS);
        if newer && !self.playing && ticket.0 == self.activity && !self.matches(&remote) {
            self.adopt(remote, false, name);
        }
    }

    /// The server's queue is what is loaded here: same track, about the same position.
    fn matches(&self, remote: &SavedPlayQueue) -> bool {
        let track = self.track();
        let same = track.is_some_and(|t| remote.current_id.as_ref() == Some(&t.id));
        same && (remote.position_ms.abs_diff(self.position_ms) as i64) < SAME_MOMENT_MS
    }

    fn adopt(&mut self, remote: SavedPlayQueue, play: bool, name: &str) {
        let Some(provider) = self.env.provider() else {
            return;
        };
        let mut tracks = remote.tracks;
        tracks.retain(|t| t.server_id == provider.server().id);
        if tracks.is_empty() {
            return;
        }
        let current =
            |t: &std::sync::Arc<crate::model::Track>| Some(&t.id) == remote.current_id.as_ref();
        let index = tracks.iter().position(current).unwrap_or(0);
        let context = PlayContext::new(ContextKind::Queue, None, name);
        self.restore_queue(tracks, index, remote.position_ms, context, play);
        let client = remote.changed_by.map(|c| c.trim().to_owned());
        self.message(Message::Resumed {
            client: client.filter(|c| !c.is_empty()),
            playing: play,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000;
    const NOW: i64 = 1_792_238_400_000;

    fn local(minutes_ago: i64, was_playing: bool) -> ResumeMeta {
        ResumeMeta {
            saved_at: NOW - minutes_ago * MIN,
            was_playing,
            server_id: Some("s".into()),
        }
    }

    #[test]
    fn continues_here_when_playback_stopped_within_the_window() {
        let decide = |meta: ResumeMeta, window| decide(Some(&meta), None, NOW, window);
        assert_eq!(decide(local(4, true), 10), Decision::Continue);
        assert_eq!(decide(local(11, true), 10), Decision::Nothing);
        assert_eq!(decide(local(1, false), 10), Decision::Nothing);
        assert_eq!(decide(local(1, true), 0), Decision::Nothing);
    }

    #[test]
    fn takes_over_a_newer_queue_and_plays_it_if_it_is_recent() {
        let local = local(60, true);
        let decide = |minutes| decide(Some(&local), Some(NOW - minutes * MIN), NOW, 10);
        assert_eq!(decide(3), Decision::Adopt { play: true });
        assert_eq!(decide(30), Decision::Adopt { play: false });
    }

    #[test]
    fn our_own_save_on_the_server_is_not_a_newer_queue() {
        let local = local(2, true);
        let remote = Some(local.saved_at + 1000);
        assert_eq!(decide(Some(&local), remote, NOW, 10), Decision::Continue);
    }
}
