//! Transfer tests against a tiny HTTP server running inside the test process, what the manager tests
//! in `queue` share with them, and the basics of the facade.

mod queue;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::transfer::{self, Source, TransferError};

// --- Test server ---------------------------------------------------------------------------------

#[derive(Clone)]
struct Behavior {
    /// Answer `Range` requests with 206 (otherwise always 200 with the full body).
    ranges: bool,
    /// Answer 500 to the first N requests of any path.
    fail_first: usize,
    /// Sleep this long after each 16 KiB of body.
    chunk_delay: Duration,
    /// The first response sends this many body bytes and then closes the connection.
    cut_first_after: Option<usize>,
    /// Fixed status for these paths.
    status: HashMap<String, u16>,
    content_type: &'static str,
    /// The first request is answered only once this is set.
    hold_first: Option<Arc<AtomicBool>>,
    /// Send the body chunked, without announcing its length (as a transcode).
    chunked: bool,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            ranges: true,
            fail_first: 0,
            chunk_delay: Duration::ZERO,
            cut_first_after: None,
            status: HashMap::new(),
            content_type: "audio/flac",
            hold_first: None,
            chunked: false,
        }
    }
}

struct ServerState {
    files: Mutex<HashMap<String, Vec<u8>>>,
    behavior: Mutex<Behavior>,
    requests: Mutex<Vec<(String, Option<String>)>>,
    served: AtomicUsize,
    concurrent: AtomicUsize,
    max_concurrent: AtomicUsize,
    stop: AtomicBool,
}

struct TestServer {
    addr: std::net::SocketAddr,
    state: Arc<ServerState>,
}

impl TestServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let state = Arc::new(ServerState {
            files: Mutex::new(HashMap::new()),
            behavior: Mutex::new(Behavior::default()),
            requests: Mutex::new(Vec::new()),
            served: AtomicUsize::new(0),
            concurrent: AtomicUsize::new(0),
            max_concurrent: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
        });
        let shared = Arc::clone(&state);
        thread::spawn(move || {
            while !shared.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        // On Windows an accepted socket inherits the listener's non-blocking mode;
                        // writes would then fail with WouldBlock whenever the client reads slowly
                        // and cut the response short.
                        let _ = stream.set_nonblocking(false);
                        let shared = Arc::clone(&shared);
                        thread::spawn(move || handle(stream, &shared));
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self { addr, state }
    }

    fn put(&self, path: &str, data: Vec<u8>) {
        self.state.files.lock().unwrap().insert(path.into(), data);
    }

    fn behave(&self, f: impl FnOnce(&mut Behavior)) {
        f(&mut self.state.behavior.lock().unwrap());
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn requests_for(&self, path: &str) -> Vec<Option<String>> {
        self.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == path)
            .map(|(_, r)| r.clone())
            .collect()
    }

    fn max_concurrent(&self) -> usize {
        self.state.max_concurrent.load(Ordering::SeqCst)
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Relaxed);
    }
}

fn handle(mut stream: TcpStream, state: &ServerState) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
        return;
    }
    let mut range = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(value) = line.to_lowercase().strip_prefix("range:") {
            range = Some(value.trim().to_string());
        }
    }
    let path = request_line
        .split_whitespace()
        .nth(1)
        .unwrap_or("/")
        .to_string();
    let serial = state.served.fetch_add(1, Ordering::SeqCst);
    state
        .requests
        .lock()
        .unwrap()
        .push((path.clone(), range.clone()));

    let now = state.concurrent.fetch_add(1, Ordering::SeqCst) + 1;
    state.max_concurrent.fetch_max(now, Ordering::SeqCst);
    respond(&mut stream, state, &path, range.as_deref(), serial);
    state.concurrent.fetch_sub(1, Ordering::SeqCst);
    close_gracefully(stream);
}

/// Ends the response with a FIN and drains what the client still sends, then closes. A plain
/// shutdown of both directions can turn into a reset on Windows that drops the last bytes in flight
/// (seen on slower CI machines), which looks like a cut connection to the downloader.
fn close_gracefully(mut stream: TcpStream) {
    use std::io::Read;
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut sink = [0u8; 1024];
    while matches!(stream.read(&mut sink), Ok(n) if n > 0) {}
}

fn respond(
    stream: &mut TcpStream,
    state: &ServerState,
    path: &str,
    range: Option<&str>,
    serial: usize,
) {
    let behavior = state.behavior.lock().unwrap().clone();
    if serial == 0
        && let Some(release) = &behavior.hold_first
    {
        while !release.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(5));
        }
    }
    let simple = |stream: &mut TcpStream, code: u16, text: &str| {
        let _ = write!(
            stream,
            "HTTP/1.1 {code} {text}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    };
    if serial < behavior.fail_first {
        return simple(stream, 500, "Internal Server Error");
    }
    if let Some(code) = behavior.status.get(path) {
        return simple(stream, *code, "Error");
    }
    let Some(data) = state.files.lock().unwrap().get(path).cloned() else {
        return simple(stream, 404, "Not Found");
    };
    let total = data.len();
    if behavior.chunked {
        // A cut response ends before the closing chunk.
        let cut = behavior.cut_first_after.filter(|_| serial == 0);
        let body = &data[..cut.unwrap_or(total).min(total)];
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n",
            behavior.content_type,
            body.len()
        );
        let _ = stream.write_all(body);
        let _ = stream.write_all(b"\r\n");
        if cut.is_none() {
            let _ = stream.write_all(b"0\r\n\r\n");
        }
        return;
    }
    let start = range
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.strip_suffix('-'))
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|_| behavior.ranges);
    let (head, body): (String, &[u8]) = match start {
        Some(start) if start >= total => {
            return {
                let _ = write!(
                    stream,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            };
        }
        Some(start) => (
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: {}\r\nContent-Range: bytes {start}-{}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                behavior.content_type,
                total - 1,
                total - start
            ),
            &data[start..],
        ),
        None => (
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n",
                behavior.content_type
            ),
            &data[..],
        ),
    };
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let limit = if serial == 0 {
        behavior.cut_first_after
    } else {
        None
    };
    let mut sent = 0;
    let chunks = body.chunks(16 * 1024).count();
    for (index, chunk) in body.chunks(16 * 1024).enumerate() {
        let chunk = match limit {
            Some(max) if sent + chunk.len() > max => &chunk[..max.saturating_sub(sent)],
            _ => chunk,
        };
        if stream.write_all(chunk).is_err() {
            return;
        }
        sent += chunk.len();
        if limit.is_some_and(|max| sent >= max) {
            return;
        }
        if !behavior.chunk_delay.is_zero() && index + 1 < chunks {
            thread::sleep(behavior.chunk_delay);
        }
    }
}

fn data(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

// --- Transfer ------------------------------------------------------------------------------------

fn client() -> musify_audio::source::BlockingClient {
    musify_audio::source::build_http_client(false).unwrap()
}

fn source(server: &TestServer, path: &str) -> Source {
    Source {
        url: server.url(path),
        headers: vec![],
        allow_insecure_tls: false,
    }
}

#[test]
fn transfer_resumes_with_a_range_request() {
    let server = TestServer::start();
    let bytes = data(100_000, 1);
    server.put("/a", bytes.clone());
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    std::fs::write(&part, &bytes[..40_000]).unwrap();

    let mut last = (0, None);
    let fetched = transfer::fetch_to_part(
        &client(),
        &source(&server, "/a"),
        &part,
        &AtomicBool::new(false),
        &mut |done, total| last = (done, total),
    )
    .unwrap();

    assert_eq!(fetched.bytes, 100_000);
    assert_eq!(std::fs::read(&part).unwrap(), bytes);
    assert_eq!(
        server.requests_for("/a"),
        vec![Some("bytes=40000-".to_string())]
    );
    assert_eq!(last, (100_000, Some(100_000)));
    assert_eq!(fetched.content_type.as_deref(), Some("audio/flac"));
}

#[test]
fn transfer_restarts_when_the_server_answers_200_to_a_range() {
    let server = TestServer::start();
    server.behave(|b| b.ranges = false);
    let bytes = data(50_000, 2);
    server.put("/a", bytes.clone());
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    // Garbage from an earlier attempt must not end up in the file.
    std::fs::write(&part, vec![0xEE; 20_000]).unwrap();

    transfer::fetch_to_part(
        &client(),
        &source(&server, "/a"),
        &part,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap();

    assert_eq!(std::fs::read(&part).unwrap(), bytes);
}

#[test]
fn transfer_accepts_a_complete_partial_file_via_416() {
    let server = TestServer::start();
    let bytes = data(10_000, 3);
    server.put("/a", bytes.clone());
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    std::fs::write(&part, &bytes).unwrap();

    let fetched = transfer::fetch_to_part(
        &client(),
        &source(&server, "/a"),
        &part,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(fetched.bytes, 10_000);
    assert_eq!(std::fs::read(&part).unwrap(), bytes);
}

#[test]
fn transfer_drops_an_oversized_partial_file_and_reports_incomplete() {
    let server = TestServer::start();
    server.put("/a", data(1_000, 4));
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    std::fs::write(&part, vec![1; 5_000]).unwrap();

    let err = transfer::fetch_to_part(
        &client(),
        &source(&server, "/a"),
        &part,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap_err();
    assert_eq!(err, TransferError::Incomplete);
    assert!(err.retryable());
    assert!(!part.exists());
}

#[test]
fn transfer_reports_a_cut_connection_as_incomplete_and_keeps_the_bytes() {
    let server = TestServer::start();
    server.behave(|b| b.cut_first_after = Some(30_000));
    server.put("/a", data(100_000, 5));
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");

    let err = transfer::fetch_to_part(
        &client(),
        &source(&server, "/a"),
        &part,
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap_err();
    assert!(err.retryable(), "{err:?}");
    let kept = std::fs::metadata(&part).unwrap().len();
    assert!((1..100_000).contains(&kept), "kept {kept}");
}

#[test]
fn transfer_errors_do_not_contain_the_url() {
    let server = TestServer::start();
    let dir = tempfile::tempdir().unwrap();
    let secret = Source {
        url: format!(
            "http://127.0.0.1:1/stream?t=supersecret&s=salt{}",
            server.addr.port()
        ),
        headers: vec![],
        allow_insecure_tls: false,
    };
    let err = transfer::fetch_to_part(
        &client(),
        &secret,
        &dir.path().join("x.part"),
        &AtomicBool::new(false),
        &mut |_, _| {},
    )
    .unwrap_err();
    let message = err.message();
    assert!(
        !message.contains("supersecret") && !message.contains("salt"),
        "{message}"
    );
}

#[test]
fn transfer_of_unknown_length_is_complete_only_with_the_closing_chunk() {
    let server = TestServer::start();
    server.behave(|b| {
        b.chunked = true;
        b.cut_first_after = Some(30_000);
    });
    let bytes = data(100_000, 28);
    server.put("/a", bytes.clone());
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    let fetch = || {
        transfer::fetch_to_part(
            &client(),
            &source(&server, "/a"),
            &part,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
    };

    let err = fetch().unwrap_err();
    assert!(err.retryable(), "{err:?}");
    assert_eq!(fetch().unwrap().bytes, 100_000);
    assert_eq!(std::fs::read(&part).unwrap(), bytes);
}

#[test]
fn transfer_does_not_resume_onto_a_file_that_changed_on_the_server() {
    let server = TestServer::start();
    server.behave(|b| b.cut_first_after = Some(30_000));
    server.put("/a", data(100_000, 29));
    let dir = tempfile::tempdir().unwrap();
    let part = dir.path().join("a.part");
    let fetch = || {
        transfer::fetch_to_part(
            &client(),
            &source(&server, "/a"),
            &part,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
    };

    assert!(fetch().is_err());
    let replaced = data(90_000, 30);
    server.put("/a", replaced.clone());
    assert_eq!(fetch().unwrap_err(), TransferError::Incomplete);
    assert!(!part.exists());
    assert_eq!(fetch().unwrap().bytes, 90_000);
    assert_eq!(std::fs::read(&part).unwrap(), replaced);
}

/// Navidrome answers a download of a track that is gone with 200 and this JSON.
const GONE: &[u8] =
    br#"{"subsonic-response":{"status":"failed","error":{"code":70,"message":"data not found"}}}"#;

#[test]
fn transfer_refuses_a_server_error_document() {
    // With the honest content type, and with a server that claims the error is audio.
    for content_type in ["application/json", "audio/flac"] {
        let server = TestServer::start();
        server.put("/gone", GONE.to_vec());
        server.behave(|b| b.content_type = content_type);
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("gone.part");
        let err = transfer::fetch_to_part(
            &client(),
            &source(&server, "/gone"),
            &part,
            &AtomicBool::new(false),
            &mut |_, _| {},
        )
        .unwrap_err();
        assert_eq!(
            err,
            TransferError::Server("data not found (code 70)".into()),
            "{content_type}"
        );
        assert!(!err.retryable());
        assert!(!part.exists(), "{content_type}");
    }
}

// --- Facade --------------------------------------------------------------------------------------

#[test]
fn the_downloads_of_a_server_are_read_once_unless_asked_again() {
    let f = super::testing::Fixture::new();
    f.seed_done(1, true);
    assert_eq!(f.downloads.local_path("srv1", "t1"), None, "not loaded yet");
    f.downloads.load("srv1").unwrap();
    f.seed_done(2, true);
    f.downloads.load("srv1").unwrap();
    assert!(f.downloads.entry("srv1", "t2").is_none());
    f.downloads.reload("srv1").unwrap();
    assert!(f.downloads.entry("srv1", "t2").is_some());
    assert_eq!(f.downloads.summary("srv1").done, 2);
    assert_eq!(f.downloads.summary("other").done, 0);
}

#[test]
fn local_paths_follow_a_moved_folder() {
    let f = super::testing::Fixture::new();
    f.seed_done(1, true);
    let old = f.downloads.dir().join("Test Server/x/t1.flac");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "audio").unwrap();
    f.downloads.load("srv1").unwrap();
    assert_eq!(f.downloads.local_path("srv1", "t1"), Some(old.clone()));

    let target = f.downloads.dir().parent().unwrap().join("moved");
    f.downloads.move_folder(&target, &mut |_| {}).unwrap();

    assert_eq!(
        f.downloads.local_path("srv1", "t1"),
        Some(target.join("Test Server/x/t1.flac"))
    );
    assert!(!old.exists());
    let info = f.downloads.storage_info().unwrap();
    assert_eq!(
        (info.dir, info.track_count, info.downloads_bytes, info.busy),
        (target, 1, 30_000_000, false)
    );
}
