//! Authenticated requests and media addresses of one Subsonic server.

use md5::{Digest as _, Md5};
use serde_json::Value;

use super::wire::{integer, object, text};
use crate::http::{self, Body, Method, Request};
use crate::model::{AuthMode, ServerConfig};
use crate::provider::{ErrorKind, ProviderError, Result};

pub(super) const API_VERSION: &str = "1.16.1";
pub(super) const CLIENT_NAME: &str = "Musify";

/// Query parameters in the order they are sent; lists repeat their key.
#[derive(Default)]
pub(super) struct Params(Vec<(String, String)>);

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(mut self, key: &str, value: impl ToString) -> Self {
        self.0.push((key.to_owned(), value.to_string()));
        self
    }

    /// Left out without a value.
    pub fn opt(self, key: &str, value: Option<impl ToString>) -> Self {
        match value {
            Some(value) => self.set(key, value),
            None => self,
        }
    }

    pub fn each<T: ToString>(self, key: &str, values: impl IntoIterator<Item = T>) -> Self {
        values
            .into_iter()
            .fold(self, |params, value| params.set(key, value))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random_salt() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        // A salt only has to differ from earlier ones, which the clock does as well.
        let now = chrono::Utc::now();
        bytes = now.timestamp_nanos_opt().unwrap_or_default().to_le_bytes();
    }
    hex(&bytes)
}

/// Subsonic token: lowercase hex md5(password + salt).
fn make_token(password: &str, salt: &str) -> String {
    hex(&Md5::digest(format!("{password}{salt}").as_bytes()))
}

fn encode(pairs: &[(String, String)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

/// Maps a Subsonic API error code onto a `ProviderError`.
fn subsonic_error(code: i64, message: Option<String>) -> ProviderError {
    let text = message
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| format!("Subsonic error {code}"));
    let kind = match code {
        40..=44 | 50 => ErrorKind::Auth,
        70 => ErrorKind::NotFound,
        _ => ErrorKind::Server,
    };
    ProviderError::with_code(kind, text, code)
}

/// The `subsonic-response` body if `json` is a Subsonic envelope.
pub(super) fn read_envelope(json: &Value) -> Option<&Value> {
    object(json, "subsonic-response")
        .filter(|body| body.get("status").is_some_and(Value::is_string))
}

/// Checks the envelope and turns `status: "failed"` into an error.
fn unwrap_envelope(mut json: Value, context: &str) -> Result<Value> {
    let Some(body) = read_envelope(&json) else {
        let message = format!("Not a Subsonic {context}");
        return Err(ProviderError::new(ErrorKind::InvalidResponse, message));
    };
    if text(body, "status").as_deref() == Some("failed") {
        let error = &body["error"];
        let code = integer(error, "code").unwrap_or(0);
        return Err(subsonic_error(code, text(error, "message")));
    }
    Ok(json["subsonic-response"].take())
}

pub(super) struct SubsonicClient {
    server: ServerConfig,
    secret: String,
    base: String,
    /// One salt per instance, so that media URLs are stable and cacheable.
    stable_salt: String,
}

impl SubsonicClient {
    pub fn new(server: ServerConfig, secret: &str) -> Self {
        let base = format!("{}/rest", server.url.trim_end_matches('/'));
        Self {
            server,
            secret: secret.to_owned(),
            base,
            stable_salt: random_salt(),
        }
    }

    pub fn server(&self) -> &ServerConfig {
        &self.server
    }

    /// Credentials, protocol version and client name.
    fn base_params(&self, salt: &str) -> Params {
        let username = &self.server.username;
        let params = match self.server.auth_mode.unwrap_or(AuthMode::Token) {
            AuthMode::ApiKey => Params::new().set("apiKey", &self.secret),
            AuthMode::Password => Params::new()
                .set("u", username)
                .set("p", format!("enc:{}", hex(self.secret.as_bytes()))),
            AuthMode::Token => Params::new()
                .set("u", username)
                .set("t", make_token(&self.secret, salt))
                .set("s", salt),
        };
        params.set("v", API_VERSION).set("c", CLIENT_NAME)
    }

    /// Authenticated API call with a fresh salt; returns the body of the envelope.
    pub fn call(&self, endpoint: &str, params: Params) -> Result<Value> {
        self.request(endpoint, params, false)
    }

    /// `post` sends the parameters as a form, for id lists too long for an address.
    pub fn request(&self, endpoint: &str, params: Params, post: bool) -> Result<Value> {
        let mut all = self.base_params(&random_salt()).set("f", "json").0;
        all.extend(params.0);
        let url = format!("{}/{endpoint}", self.base);
        let json: Value = if post {
            let request = Request {
                method: Method::Post,
                body: Some(Body::Form(all)),
                ..Request::default()
            };
            http::json(&url, request)?
        } else {
            http::json(&format!("{url}?{}", encode(&all)), Request::default())?
        };
        unwrap_envelope(json, endpoint)
    }

    /// Address for images and the audio engine, using the instance's stable credentials.
    pub fn media_url(&self, endpoint: &str, params: Params) -> String {
        let mut all = params.0;
        all.extend(self.base_params(&self.stable_salt).0);
        format!("{}/{endpoint}?{}", self.base, encode(&all))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn failed(code: i64) -> Value {
        json!({"subsonic-response": {"status": "failed", "error": {"code": code, "message": "failed"}}})
    }

    #[test]
    fn token_matches_the_vector_from_the_api_docs() {
        assert_eq!(
            make_token("sesame", "c19b2d"),
            "26719a1196d2a940705a59634eb18eab"
        );
    }

    #[test]
    fn salts_are_sixteen_hex_digits_and_differ() {
        let salt = random_salt();
        assert_eq!(salt.len(), 16);
        assert!(salt.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(salt, random_salt());
    }

    #[test]
    fn error_codes_map_to_kinds() {
        let kind_of = |code| unwrap_envelope(failed(code), "response").map_err(|e| e.kind);
        for code in [40, 41, 42, 43, 44, 50] {
            assert_eq!(kind_of(code), Err(ErrorKind::Auth), "{code}");
        }
        assert_eq!(kind_of(70), Err(ErrorKind::NotFound));
        for code in [0, 10, 20, 30, 60] {
            assert_eq!(kind_of(code), Err(ErrorKind::Server), "{code}");
        }
        let silent = json!({"subsonic-response": {"status": "failed"}});
        let error = unwrap_envelope(silent, "ping").map_err(|e| (e.message, e.code));
        assert_eq!(error, Err(("Subsonic error 0".to_owned(), Some(0))));
    }

    #[test]
    fn anything_but_an_envelope_is_rejected() {
        for json in [
            json!({"foo": 1}),
            json!(null),
            json!({"subsonic-response": {}}),
        ] {
            let error = unwrap_envelope(json, "ping").map_err(|e| e.kind);
            assert_eq!(error, Err(ErrorKind::InvalidResponse));
        }
    }

    #[test]
    fn parameters_are_form_encoded_and_lists_repeat() {
        let params = Params::new()
            .set("q", "a b&c")
            .opt("no", None::<u32>)
            .opt("yes", Some(true))
            .each("id", ["1", "2"]);
        assert_eq!(encode(&params.0), "q=a+b%26c&yes=true&id=1&id=2");
    }
}
