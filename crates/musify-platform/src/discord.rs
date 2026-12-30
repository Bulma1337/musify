//! Discord Rich Presence: what is playing, with cover and progress bar.
//!
//! Talks to the local Discord client over its IPC pipe (`\\.\pipe\discord-ipc-N`). A worker thread
//! owns the connection, reconnects when Discord starts later and sends at most one update per
//! second (Discord allows five per 20 s), always the newest one. A presence on show is repeated now
//! and then, so a restarted Discord gets it again.

use std::io::{Read, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use parking_lot::Mutex;
use serde_json::{Value, json};

/// The "Musify" application in the Discord developer portal. Its name is what Discord shows
/// ("Listening to Musify"); the `musify` image asset is the small logo.
const CLIENT_ID: &str = "1561072844098764901";

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
/// Activity type "Listening" (shows a progress bar with start/end timestamps).
const LISTENING: u8 = 2;
const MIN_INTERVAL: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(15);
/// How long closing the app waits for Discord.
const CLOSE_WAIT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub title: String,
    pub artists: String,
    pub album: Option<String>,
    /// A public address. Never the music server's: that one carries the login.
    pub cover_url: Option<String>,
    pub duration_ms: Option<u64>,
    pub position_ms: u64,
    pub playing: bool,
    /// Shown instead of the artists while paused.
    pub paused_label: String,
}

/// A presence and when its position was true (Unix ms, taken as it arrives), so the progress bar
/// stays right however late it is sent. `None` clears the activity.
type Update = Option<(Presence, u64)>;

enum Message {
    Show(Update),
    /// Clear, answer and end.
    Close(Sender<()>),
}

#[derive(Default)]
struct Link {
    worker: Option<Sender<Message>>,
    closed: bool,
}

/// The connection to Discord, made on a thread of its own when there is something to show.
pub struct Discord {
    link: Mutex<Link>,
}

impl Discord {
    pub fn start() -> Self {
        Self {
            link: Mutex::new(Link::default()),
        }
    }

    /// `None` removes what is shown. Returns at once; only the newest one is sent.
    pub fn set(&self, presence: Option<Presence>) {
        let update = presence.map(|p| (p, now_ms()));
        let mut link = self.link.lock();
        if link.closed {
            return;
        }
        // Without a presence there was never anything to remove.
        if link.worker.is_none() && update.is_some() {
            link.worker = spawn_worker();
        }
        if let Some(worker) = &link.worker {
            // Fails only if the thread is gone, and then there is nobody to tell.
            let _ = worker.send(Message::Show(update));
        }
    }

    /// Removes what is shown and waits (shortly) until that is done. Before the app closes.
    pub fn close(&self) {
        let worker = {
            let mut link = self.link.lock();
            link.closed = true;
            link.worker.take()
        };
        let Some(worker) = worker else {
            return;
        };
        let (done, finished) = crossbeam_channel::bounded(1);
        if worker.send(Message::Close(done)).is_ok() && finished.recv_timeout(CLOSE_WAIT).is_err() {
            log::warn!("Discord did not answer in time while closing");
        }
    }
}

fn spawn_worker() -> Option<Sender<Message>> {
    let (messages, received) = crossbeam_channel::unbounded();
    std::thread::Builder::new()
        .name("musify-discord".into())
        .spawn(move || run(&received))
        .map_err(|e| log::warn!("Discord: no thread: {e}"))
        .ok()
        .map(|_| messages)
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn open_pipe(index: u8) -> std::io::Result<Box<dyn Pipe>> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(format!(r"\\.\pipe\discord-ipc-{index}"))?;
    Ok(Box::new(file))
}

struct Connection {
    pipe: Box<dyn Pipe>,
    nonce: u64,
}

fn write_frame(pipe: &mut dyn Pipe, op: u32, body: &Value) -> std::io::Result<()> {
    let data = serde_json::to_vec(body)?;
    let mut frame = Vec::with_capacity(8 + data.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(data.len() as u32).to_le_bytes());
    frame.extend_from_slice(&data);
    pipe.write_all(&frame)?;
    pipe.flush()
}

fn read_frame(pipe: &mut dyn Pipe) -> std::io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header)?;
    let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut body = vec![0u8; len];
    pipe.read_exact(&mut body)?;
    let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Ok((op, value))
}

impl Connection {
    fn open(client_id: &str) -> std::io::Result<Self> {
        let mut last = std::io::Error::other("Discord is not running");
        for index in 0..10 {
            match open_pipe(index) {
                Ok(mut pipe) => {
                    write_frame(
                        pipe.as_mut(),
                        OP_HANDSHAKE,
                        &json!({ "v": 1, "client_id": client_id }),
                    )?;
                    let (op, _ready) = read_frame(pipe.as_mut())?;
                    if op == OP_CLOSE {
                        return Err(std::io::Error::other("Discord refused the connection"));
                    }
                    return Ok(Self { pipe, nonce: 0 });
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn set_activity(&mut self, activity: Option<Value>) -> std::io::Result<()> {
        self.nonce += 1;
        let body = json!({
            "cmd": "SET_ACTIVITY",
            "args": { "pid": std::process::id(), "activity": activity },
            "nonce": self.nonce.to_string(),
        });
        write_frame(self.pipe.as_mut(), OP_FRAME, &body)?;
        let (op, reply) = read_frame(self.pipe.as_mut())?;
        if op == OP_CLOSE || reply.get("evt").and_then(Value::as_str) == Some("ERROR") {
            return Err(std::io::Error::other("Discord rejected the activity"));
        }
        Ok(())
    }
}

/// Discord limits texts to 128 characters (and wants at least two).
fn text(value: &str) -> String {
    let mut t: String = value.chars().take(128).collect();
    while t.chars().count() < 2 {
        t.push(' ');
    }
    t
}

/// `at_ms`: when the presence's position was true.
fn activity(p: &Presence, at_ms: u64) -> Value {
    let mut assets = serde_json::Map::new();
    assets.insert(
        "large_image".into(),
        json!(p.cover_url.as_deref().unwrap_or("musify")),
    );
    assets.insert(
        "large_text".into(),
        json!(text(p.album.as_deref().unwrap_or(&p.title))),
    );
    assets.insert("small_image".into(), json!("musify"));
    assets.insert("small_text".into(), json!("Musify"));
    let mut activity = json!({
        "type": LISTENING,
        "details": text(&p.title),
        "state": text(if p.playing { &p.artists } else { &p.paused_label }),
        "assets": assets,
    });
    if p.playing
        && let Some(duration) = p.duration_ms.filter(|d| *d > 0)
    {
        let start = at_ms.saturating_sub(p.position_ms.min(duration));
        activity["timestamps"] = json!({ "start": start, "end": start.saturating_add(duration) });
    }
    activity
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct Worker {
    connection: Option<Connection>,
    /// The newest update, kept after sending for a Discord that restarts.
    latest: Update,
    /// `latest` still has to be sent.
    pending: bool,
    last_sent: Instant,
    retry_at: Instant,
}

impl Worker {
    fn new(now: Instant) -> Self {
        Self {
            connection: None,
            latest: None,
            pending: false,
            last_sent: now.checked_sub(MIN_INTERVAL).unwrap_or(now),
            retry_at: now,
        }
    }

    fn update(&mut self, update: Update) {
        self.latest = update;
        self.pending = true;
    }

    /// A shown presence is repeated: the only way to notice that Discord restarted.
    fn keeps_alive(&self) -> bool {
        self.connection.is_some() && self.latest.is_some()
    }

    /// How long to sleep without news.
    fn wait(&self, now: Instant) -> Duration {
        let since = now.saturating_duration_since(self.last_sent);
        let wait = if self.pending {
            let wait = MIN_INTERVAL.saturating_sub(since);
            if self.connection.is_some() {
                wait
            } else {
                // Without a connection nothing happens before the next attempt.
                wait.max(self.retry_at.saturating_duration_since(now))
            }
        } else if self.keeps_alive() {
            RETRY.saturating_sub(since)
        } else {
            Duration::from_secs(60)
        };
        wait.max(Duration::from_millis(50))
    }

    /// Sends what is due, connecting first with `open` if needed.
    fn step(&mut self, now: Instant, open: impl FnOnce() -> std::io::Result<Connection>) {
        let since = now.saturating_duration_since(self.last_sent);
        if self.keeps_alive() && since >= RETRY {
            self.pending = true;
        }
        if !self.pending || since < MIN_INTERVAL {
            return;
        }
        if self.connection.is_none() {
            // Nothing to clear: closing the pipe removed the activity, and while the presence is
            // switched off there is no reason to connect at all.
            if self.latest.is_none() {
                self.pending = false;
                return;
            }
            if now < self.retry_at {
                return;
            }
            match open() {
                Ok(c) => self.connection = Some(c),
                Err(e) => {
                    // Normal while Discord is not running, so not worth a warning.
                    log::debug!("Discord: no connection: {e}");
                    self.retry_at = now + RETRY;
                    return;
                }
            }
        }
        let Some(conn) = self.connection.as_mut() else {
            return;
        };
        let payload = self.latest.as_ref().map(|(p, at)| activity(p, *at));
        self.last_sent = now;
        match conn.set_activity(payload) {
            Ok(()) => self.pending = false,
            Err(e) => {
                // Discord was closed or restarted: reconnect for the next attempt.
                log::warn!("Discord: the status could not be set: {e}");
                self.connection = None;
                self.pending = true;
                self.retry_at = now + RETRY;
            }
        }
    }

    /// Takes the status back at once: no rate limit, there is no later.
    fn close(&mut self) {
        if let Some(mut conn) = self.connection.take()
            && let Err(e) = conn.set_activity(None)
        {
            log::warn!("Discord: the status could not be removed: {e}");
        }
    }
}

fn run(messages: &Receiver<Message>) {
    let mut worker = Worker::new(Instant::now());
    loop {
        match messages.recv_timeout(worker.wait(Instant::now())) {
            Ok(first) => {
                // Take everything queued: only the newest state matters.
                for message in std::iter::once(first).chain(messages.try_iter()) {
                    match message {
                        Message::Show(update) => worker.update(update),
                        Message::Close(done) => {
                            worker.close();
                            let _ = done.send(());
                            return;
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        worker.step(Instant::now(), || Connection::open(CLIENT_ID));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn presence(playing: bool) -> Presence {
        Presence {
            title: "Song".into(),
            artists: "A, B".into(),
            album: Some("Album".into()),
            cover_url: None,
            duration_ms: Some(180_000),
            position_ms: 30_000,
            playing,
            paused_label: "Paused".into(),
        }
    }

    #[test]
    fn listening_activity_with_progress_bar() {
        let a = activity(&presence(true), 1_000_000);
        assert_eq!(a["type"], 2);
        assert_eq!(a["details"], "Song");
        assert_eq!(a["state"], "A, B");
        assert_eq!(a["timestamps"]["start"], 970_000);
        assert_eq!(a["timestamps"]["end"], 1_150_000);
        assert_eq!(a["assets"]["large_image"], "musify");
        assert_eq!(a["assets"]["small_text"], "Musify");
    }

    #[test]
    fn paused_has_no_progress_bar() {
        let a = activity(&presence(false), 1_000_000);
        assert!(a.get("timestamps").is_none());
        assert_eq!(a["state"], "Paused");
    }

    #[test]
    fn texts_fit_discord_limits() {
        assert_eq!(text("x").chars().count(), 2);
        assert_eq!(text(&"y".repeat(300)).chars().count(), 128);
    }

    #[test]
    fn frames_round_trip() {
        let mut buffer = std::io::Cursor::new(Vec::new());
        write_frame(&mut buffer, OP_FRAME, &json!({ "a": 1 })).unwrap();
        buffer.set_position(0);
        let (op, value) = read_frame(&mut buffer).unwrap();
        assert_eq!(op, OP_FRAME);
        assert_eq!(value["a"], 1);
    }

    /// A Discord pipe that keeps what was written and accepts everything until it is `gone`.
    #[derive(Clone, Default)]
    struct FakeDiscord {
        written: Arc<Mutex<Vec<u8>>>,
        gone: Arc<AtomicBool>,
        reply: std::io::Cursor<Vec<u8>>,
    }

    impl Write for FakeDiscord {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            if self.gone.load(Ordering::SeqCst) {
                return Err(std::io::ErrorKind::BrokenPipe.into());
            }
            self.written.lock().extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Read for FakeDiscord {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.reply.position() == self.reply.get_ref().len() as u64 {
                self.reply = Default::default();
                write_frame(&mut self.reply, OP_FRAME, &json!({}))?;
                self.reply.set_position(0);
            }
            self.reply.read(buf)
        }
    }

    impl FakeDiscord {
        fn connect(&self) -> std::io::Result<Connection> {
            Ok(Connection {
                pipe: Box::new(self.clone()),
                nonce: 0,
            })
        }

        /// The activities sent so far.
        fn activities(&self) -> Vec<Value> {
            let written = self.written.lock().clone();
            let mut written = std::io::Cursor::new(written);
            std::iter::from_fn(|| read_frame(&mut written).ok())
                .map(|(_, body)| body["args"]["activity"].clone())
                .collect()
        }
    }

    fn closed() -> std::io::Result<Connection> {
        Err(std::io::Error::other("Discord is not running"))
    }

    #[test]
    fn a_late_update_keeps_the_time_of_its_position() {
        let t0 = Instant::now();
        let discord = FakeDiscord::default();
        let mut worker = Worker::new(t0);
        worker.update(Some((presence(true), 1_000_000)));
        worker.step(t0, closed);
        // Nothing to do before the next attempt, so the thread sleeps until then.
        assert_eq!(worker.wait(t0), RETRY);
        worker.step(t0 + Duration::from_secs(120), || discord.connect());
        assert_eq!(discord.activities()[0]["timestamps"]["start"], 970_000);
    }

    #[test]
    fn a_restarted_discord_gets_the_presence_again() {
        let t0 = Instant::now();
        let first = FakeDiscord::default();
        let second = FakeDiscord::default();
        let mut worker = Worker::new(t0);
        worker.update(Some((presence(true), 1_000_000)));
        worker.step(t0, || first.connect());
        assert_eq!(worker.wait(t0), RETRY);
        first.gone.store(true, Ordering::SeqCst);
        worker.step(t0 + RETRY, closed);
        worker.step(t0 + RETRY * 2, || second.connect());
        assert_eq!(second.activities(), first.activities());
    }

    #[test]
    fn a_clear_does_not_connect() {
        let t0 = Instant::now();
        let mut worker = Worker::new(t0);
        worker.update(None);
        worker.step(t0, || panic!("nothing to show"));
        assert_eq!(worker.wait(t0), Duration::from_secs(60));
    }

    #[test]
    fn closing_removes_the_status_at_once() {
        let t0 = Instant::now();
        let discord = FakeDiscord::default();
        let mut worker = Worker::new(t0);
        worker.update(Some((presence(true), 1_000_000)));
        worker.step(t0, || discord.connect());
        worker.close();
        assert_eq!(discord.activities().last(), Some(&Value::Null));
    }

    #[test]
    fn no_thread_without_a_presence() {
        let discord = Discord::start();
        discord.set(None);
        assert!(discord.link.lock().worker.is_none());
        discord.close();
    }
}
