//! The connection to one Jellyfin server: the `Authorization` header, addresses and requests.
//! Credentials travel in the header only, never in an address.

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::http::{self, Body, Method, Request};
use crate::model::ServerConfig;
use crate::provider::{ErrorKind, ProviderError, Result};

pub const CLIENT_NAME: &str = "Musify";
pub const DEVICE_NAME: &str = "Musify Desktop";
/// Shown by the server next to the device. 1.x sent a fixed "0.1.0" that was never updated.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// `MediaBrowser Client="…", Device="…", DeviceId="…", Version="…"[, Token="…"]`
pub fn authorization_header(device_id: &str, token: Option<&str>) -> String {
    // Quotes and backslashes would break out of the value.
    let quote = |value: &str| format!("\"{}\"", value.replace(['"', '\\'], ""));
    let mut header = format!(
        "MediaBrowser Client={}, Device={}, DeviceId={}, Version={}",
        quote(CLIENT_NAME),
        quote(DEVICE_NAME),
        quote(device_id),
        quote(APP_VERSION),
    );
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        header.push_str(", Token=");
        header.push_str(&quote(token));
    }
    header
}

/// Query parameters in order.
#[derive(Default)]
pub struct Params(Vec<(&'static str, String)>);

impl Params {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(mut self, key: &'static str, value: impl ToString) -> Self {
        self.0.push((key, value.to_string()));
        self
    }

    pub fn maybe(self, key: &'static str, value: Option<impl ToString>) -> Self {
        match value {
            Some(value) => self.set(key, value),
            None => self,
        }
    }

    /// Lists are sent comma-joined, the form Jellyfin expects for ids, types and fields. An empty
    /// list is left out.
    pub fn list<T: ToString>(self, key: &'static str, values: &[T]) -> Self {
        if values.is_empty() {
            return self;
        }
        let joined: Vec<String> = values.iter().map(ToString::to_string).collect();
        self.set(key, joined.join(","))
    }

    pub fn and(mut self, more: Params) -> Self {
        self.0.extend(more.0);
        self
    }
}

/// `{prefix}/{id}{suffix}` with the id encoded as one path segment.
pub fn item_path(prefix: &str, id: &str, suffix: &str) -> String {
    format!("{prefix}/{}{suffix}", encode_segment(id))
}

/// The same set of characters stays readable as with `encodeURIComponent`.
fn encode_segment(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub struct Client {
    pub server: ServerConfig,
    pub device_id: String,
    base: String,
    authorization: String,
}

impl Client {
    pub fn new(server: ServerConfig, token: Option<&str>, device_id: String) -> Self {
        let base = server.url.trim_end_matches('/').to_owned();
        let authorization = authorization_header(&device_id, token);
        Self {
            server,
            device_id,
            base,
            authorization,
        }
    }

    /// Needed for per-user data such as favorites and play counts.
    pub fn user_id(&self) -> Result<&str> {
        self.server
            .user_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| ProviderError::new(ErrorKind::Auth, "Jellyfin user id is missing"))
    }

    /// Request headers for the app's own calls and for the audio engine and the downloader.
    pub fn auth_headers(&self) -> Vec<(String, String)> {
        vec![("Authorization".to_owned(), self.authorization.clone())]
    }

    /// Absolute address without any credentials.
    pub fn url(&self, path: &str, params: &Params) -> String {
        let mut address = format!("{}{path}", self.base);
        if !params.0.is_empty() {
            let query = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(&params.0)
                .finish();
            address.push('?');
            address.push_str(&query);
        }
        address
    }

    fn request(&self, method: Method, body: Option<Value>) -> Request {
        Request {
            method,
            headers: self.auth_headers(),
            body: body.map(Body::Json),
            timeout: None,
        }
    }

    pub fn get_json<T: DeserializeOwned>(&self, path: &str, params: &Params) -> Result<T> {
        http::json(&self.url(path, params), self.request(Method::Get, None))
    }

    pub fn post_json<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        let address = self.url(path, &Params::new());
        http::json(&address, self.request(Method::Post, Some(body)))
    }

    /// For calls whose answer is not read (most answer 204 No Content).
    pub fn send(
        &self,
        method: Method,
        path: &str,
        params: &Params,
        body: Option<Value>,
    ) -> Result<()> {
        let mut request = self.request(method, body);
        let accept = ("Accept".to_owned(), "application/json".to_owned());
        request.headers.push(accept);
        http::send_ok(&self.url(path, params), request).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_quotes_every_value_and_ends_with_the_token() {
        let start = format!(
            "MediaBrowser Client=\"Musify\", Device=\"Musify Desktop\", DeviceId=\"dev1\", \
             Version=\"{APP_VERSION}\""
        );
        assert_eq!(authorization_header("dev1", None), start);
        assert_eq!(authorization_header("dev1", Some("")), start);
        assert_eq!(
            authorization_header("dev1", Some("tok")),
            format!("{start}, Token=\"tok\"")
        );
    }

    #[test]
    fn the_header_drops_characters_that_would_break_it() {
        let header = authorization_header("d\"1", Some("to\\\"k"));
        assert!(header.contains("DeviceId=\"d1\""), "{header}");
        assert!(header.ends_with("Token=\"tok\""), "{header}");
    }

    #[test]
    fn addresses_encode_ids_and_join_lists() {
        let server = ServerConfig {
            id: "s".into(),
            kind: crate::model::ServerKind::Jellyfin,
            name: "n".into(),
            url: "https://jf.test/base//".into(),
            username: String::new(),
            user_id: None,
            server_type: None,
            server_version: None,
            allow_insecure_tls: None,
            auth_mode: None,
            added_at: String::new(),
        };
        let client = Client::new(server, Some("secret"), "dev".into());
        assert_eq!(item_path("/Items", "a b/c", "/x"), "/Items/a%20b%2Fc/x");
        let params = Params::new()
            .list("fields", &["A", "B"])
            .list::<String>("ids", &[])
            .maybe("genres", None::<&str>)
            .set("searchTerm", "a b&c");
        assert_eq!(
            client.url("/Items", &params),
            "https://jf.test/base/Items?fields=A%2CB&searchTerm=a+b%26c"
        );
        assert_eq!(
            client.url("/Items", &Params::new()),
            "https://jf.test/base/Items"
        );
        assert!(client.user_id().is_err());
    }
}
