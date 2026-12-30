//! A tiny HTTP server for adapter tests: it answers what the test says and records every request.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use url::Url;

#[derive(Clone, Debug)]
pub struct Call {
    pub method: String,
    pub path: String,
    /// Last path segment, e.g. "ping" for ".../rest/ping".
    pub endpoint: String,
    /// Query parameters, followed by those of a form-encoded body.
    pub params: Vec<(String, String)>,
    pub content_type: String,
}

impl Call {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.all(key).first().copied()
    }

    pub fn all(&self, key: &str) -> Vec<&str> {
        self.params
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
}

pub struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    pub fn json(value: Value) -> Self {
        Self::text(&value.to_string())
    }

    /// Status 200 with any body.
    pub fn text(body: &str) -> Self {
        Self {
            status: 200,
            body: body.to_owned(),
        }
    }

    pub fn status(status: u16) -> Self {
        Self {
            status,
            body: "x".to_owned(),
        }
    }
}

type Responder = Box<dyn FnMut(&Call) -> Reply + Send>;

pub struct MockServer {
    /// Base URL without a trailing slash.
    pub url: String,
    calls: Arc<Mutex<Vec<Call>>>,
    responder: Arc<Mutex<Responder>>,
}

impl MockServer {
    /// Answers 404 until told otherwise. The thread ends with the test process.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
        let address = listener.local_addr().expect("the bound address");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let not_found: Responder = Box::new(|_: &Call| Reply::status(404));
        let responder = Arc::new(Mutex::new(not_found));
        let (seen, answers) = (calls.clone(), responder.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // A broken connection only concerns the request that used it.
                let _ = serve(stream, &seen, &answers);
            }
        });
        Self {
            url: format!("http://{address}"),
            calls,
            responder,
        }
    }

    pub fn respond(&self, responder: impl FnMut(&Call) -> Reply + Send + 'static) {
        *self.responder.lock() = Box::new(responder);
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().clone()
    }

    pub fn last_call(&self) -> Call {
        self.calls.lock().last().cloned().expect("a request")
    }

    pub fn clear(&self) {
        self.calls.lock().clear();
    }
}

fn serve(
    stream: TcpStream,
    calls: &Mutex<Vec<Call>>,
    responder: &Mutex<Responder>,
) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return Ok(());
    };

    let mut length = 0;
    let mut content_type = String::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim_end().is_empty() {
            break;
        }
        if let Some((name, value)) = header.trim_end().split_once(':') {
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "content-type" => content_type = value.trim().to_owned(),
                _ => {}
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let url = Url::parse(&format!("http://localhost{target}")).map_err(std::io::Error::other)?;
    let mut params: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    if content_type == "application/x-www-form-urlencoded" {
        params.extend(url::form_urlencoded::parse(&body).into_owned());
    }
    let call = Call {
        method: method.to_owned(),
        path: url.path().to_owned(),
        endpoint: url.path().rsplit('/').next().unwrap_or_default().to_owned(),
        params,
        content_type,
    };
    calls.lock().push(call.clone());
    let reply = {
        let mut responder = responder.lock();
        (*responder)(&call)
    };

    let mut stream = reader.into_inner();
    let response = format!(
        "HTTP/1.1 {} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{}",
        reply.status,
        reply.body.len(),
        reply.body,
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}
