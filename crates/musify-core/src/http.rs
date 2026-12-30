//! HTTP for the server adapters and the few public services (blocking, on the I/O threads).

use std::collections::HashSet;
use std::io::Read as _;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::RwLock;
use reqwest::blocking::{Client, Response};
use serde::de::DeserializeOwned;
use url::Url;

use crate::provider::{ErrorKind, ProviderError, Result};

const TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// No answer of a music server or public service comes close; protects against endless ones.
const MAX_BODY: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Method {
    #[default]
    Get,
    Post,
    Put,
    Delete,
}

pub enum Body {
    Json(serde_json::Value),
    Form(Vec<(String, String)>),
    Bytes(Vec<u8>, &'static str),
}

#[derive(Default)]
pub struct Request {
    pub method: Method,
    pub headers: Vec<(String, String)>,
    pub body: Option<Body>,
    /// Default: 20 s for the whole request.
    pub timeout: Option<Duration>,
}

/// Servers whose certificates are not checked (self-signed, opt-in per server).
fn insecure_origins() -> &'static RwLock<HashSet<String>> {
    static ORIGINS: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    ORIGINS.get_or_init(RwLock::default)
}

fn origin(url: &str) -> Option<String> {
    Url::parse(url)
        .ok()
        .map(|u| u.origin().ascii_serialization())
}

/// Turns the certificate check for a server off or on again.
pub fn set_insecure_tls(server_url: &str, allowed: bool) {
    let Some(origin) = origin(server_url) else {
        return;
    };
    if allowed {
        insecure_origins().write().insert(origin);
    } else {
        insecure_origins().write().remove(&origin);
    }
}

pub fn allows_insecure_tls(url: &str) -> bool {
    origin(url).is_some_and(|o| insecure_origins().read().contains(&o))
}

fn client(insecure: bool) -> &'static Client {
    static SECURE: OnceLock<Client> = OnceLock::new();
    static INSECURE: OnceLock<Client> = OnceLock::new();
    let cell = if insecure { &INSECURE } else { &SECURE };
    cell.get_or_init(|| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("ring supports the default protocol versions");
        let tls = if insecure {
            tls.dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        } else {
            let verifier = rustls_platform_verifier::Verifier::new(provider)
                .expect("the system's certificate store is available");
            tls.dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
        };
        Client::builder()
            .use_preconfigured_tls(tls.with_no_client_auth())
            .user_agent(concat!("Musify/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(TIMEOUT)
            .build()
            .expect("the HTTP client can be built")
    })
}

/// Accepts every certificate, for servers the user allowed it for. Signatures are still checked.
#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Sends a request and returns the answer whatever its status is.
pub fn send(url: &str, request: Request) -> Result<Response> {
    let client = client(allows_insecure_tls(url));
    let method = match request.method {
        Method::Get => reqwest::Method::GET,
        Method::Post => reqwest::Method::POST,
        Method::Put => reqwest::Method::PUT,
        Method::Delete => reqwest::Method::DELETE,
    };
    let mut builder = client.request(method, url);
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    if let Some(timeout) = request.timeout {
        builder = builder.timeout(timeout);
    }
    builder = match request.body {
        Some(Body::Json(value)) => builder
            .header("Content-Type", "application/json")
            .body(value.to_string()),
        Some(Body::Form(pairs)) => {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.extend_pairs(pairs);
            builder
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(form.finish())
        }
        Some(Body::Bytes(bytes, content_type)) => {
            builder.header("Content-Type", content_type).body(bytes)
        }
        None => builder,
    };
    builder.send().map_err(|e| transport_error(&e, url))
}

/// Like `send`, but statuses other than 2xx are errors.
pub fn send_ok(url: &str, request: Request) -> Result<Response> {
    let response = send(url, request)?;
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(status_error(response.status().as_u16(), url))
    }
}

/// Requests JSON and reads it into `T`.
pub fn json<T: DeserializeOwned>(url: &str, mut request: Request) -> Result<T> {
    let accept = ("Accept".to_owned(), "application/json".to_owned());
    request.headers.insert(0, accept);
    let response = send_ok(url, request)?;
    let status = response.status().as_u16();
    serde_json::from_slice(&bytes(response, url)?).map_err(|e| {
        let message = format!("Invalid JSON from {}: {e}", redact_url(url));
        ProviderError::with_code(ErrorKind::InvalidResponse, message, status.into())
    })
}

/// The body of an answer, with a limit to its size.
pub fn bytes(response: Response, url: &str) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    response
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|e| {
            let kind = match e.kind() {
                std::io::ErrorKind::TimedOut => ErrorKind::Timeout,
                _ => ErrorKind::Network,
            };
            ProviderError::new(kind, format!("Reading {} failed", redact_url(url)))
        })?;
    Ok(body)
}

fn transport_error(error: &reqwest::Error, url: &str) -> ProviderError {
    // reqwest's own text contains the full URL, and with it the credentials.
    if error.is_timeout() {
        let message = format!("Request timed out: {}", redact_url(url));
        ProviderError::new(ErrorKind::Timeout, message)
    } else {
        ProviderError::new(
            ErrorKind::Network,
            format!("Network error: {}", redact_url(url)),
        )
    }
}

pub fn status_error(status: u16, url: &str) -> ProviderError {
    let kind = match status {
        401 | 403 => ErrorKind::Auth,
        404 => ErrorKind::NotFound,
        _ => ErrorKind::Server,
    };
    let message = format!("HTTP {status} from {}", redact_url(url));
    ProviderError::with_code(kind, message, status.into())
}

const SECRET_PARAMS: [&str; 7] = ["p", "t", "s", "apiKey", "api_key", "token", "ApiKey"];

/// The URL with credentials blanked out, for logs and errors.
pub fn redact_url(url: &str) -> String {
    let Ok(mut parsed) = Url::parse(url) else {
        return "<invalid url>".into();
    };
    if !parsed.username().is_empty() || parsed.password().is_some() {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
    }
    if parsed.query().is_some() {
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| {
                let secret = SECRET_PARAMS.contains(&k.as_ref());
                (
                    k.into_owned(),
                    if secret { "***".into() } else { v.into_owned() },
                )
            })
            .collect();
        parsed.query_pairs_mut().clear().extend_pairs(pairs);
    }
    parsed.into()
}

/// The typed address as a base URL: https unless given, without trailing slashes.
pub fn normalize_server_url(input: &str) -> Result<String> {
    let mut value = input.trim().to_owned();
    let lower = value.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        value.insert_str(0, "https://");
    }
    let invalid = || ProviderError::new(ErrorKind::InvalidResponse, "Invalid address");
    let url = Url::parse(&value).map_err(|_| invalid())?;
    let host = url.host_str().ok_or_else(invalid)?;
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let path = url.path().trim_end_matches('/');
    Ok(format!("{}://{host}{port}{path}", url.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_reach_a_message() {
        let url = "https://u:pw@music.example/rest/ping?u=me&t=abc&s=salt&p=enc:1&apiKey=k&v=1";
        let shown = redact_url(url);
        for secret in ["pw", "abc", "salt", "enc:1", "=k"] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
        assert!(shown.contains("u=me") && shown.contains("v=1"));
        assert_eq!(redact_url("not a url"), "<invalid url>");
    }

    #[test]
    fn addresses_are_normalized() {
        for (input, expected) in [
            (" music.example/ ", "https://music.example"),
            ("HTTP://Music.example:4533//", "http://music.example:4533"),
            (
                "https://example.com/navidrome/",
                "https://example.com/navidrome",
            ),
            ("https://example.com:443", "https://example.com"),
        ] {
            assert_eq!(normalize_server_url(input).as_deref(), Ok(expected));
        }
        assert!(normalize_server_url("http://").is_err());
    }

    #[test]
    fn insecure_tls_is_per_server() {
        set_insecure_tls("https://self-signed.test/music", true);
        assert!(allows_insecure_tls("https://self-signed.test/rest/ping"));
        assert!(!allows_insecure_tls("https://self-signed.test:8443/"));
        set_insecure_tls("https://self-signed.test", false);
        assert!(!allows_insecure_tls("https://self-signed.test/rest/ping"));
    }
}
