//! Subsonic / OpenSubsonic servers: probing, signing in and connecting.

mod client;
mod mappers;
mod provider;
mod wire;

use std::sync::Arc;

use serde_json::Value;
use url::Url;

use self::client::{API_VERSION, CLIENT_NAME, Params, SubsonicClient, read_envelope};
use self::provider::SubsonicProvider;
use self::wire::{filled, flag, list, objects, text};
use crate::http::{self, Request};
use crate::model::{AuthMode, Capabilities, PlaylistReorder, ServerConfig, ServerKind};
use crate::provider::{
    ErrorKind, LoginInput, LoginResult, MusicProvider, ProviderFactory, Result, ServerProbe,
};

/// Error code of a server without token authentication.
const TOKEN_AUTH_UNSUPPORTED: i64 = 41;

/// Signs in to and connects to Subsonic and OpenSubsonic servers.
pub struct SubsonicFactory;

impl ProviderFactory for SubsonicFactory {
    fn probe(&self, url: &str) -> Result<Option<ServerProbe>> {
        // Without credentials: any envelope, even a complaining one, tells what answers here.
        let base = url.trim_end_matches('/');
        let ping = format!("{base}/rest/ping?v={API_VERSION}&c={CLIENT_NAME}&f=json");
        let json: Value = match http::json(&ping, Request::default()) {
            Ok(json) => json,
            // Not reaching the server is a real failure; an HTTP error or a page that is not JSON
            // only means "not Subsonic".
            Err(e) if matches!(e.kind, ErrorKind::Network | ErrorKind::Timeout) => return Err(e),
            Err(_) => return Ok(None),
        };
        Ok(read_envelope(&json).map(|body| ServerProbe {
            kind: ServerKind::Subsonic,
            server_type: filled(body, "type"),
            server_version: filled(body, "serverVersion"),
            url: base.to_owned(),
        }))
    }

    fn login(&self, input: &LoginInput, probe: &ServerProbe) -> Result<LoginResult> {
        let username = input.username.trim().to_owned();
        let api_key = username.is_empty();
        let name = input.name.clone().filter(|name| !name.is_empty());
        let mut server = ServerConfig {
            id: uuid::Uuid::new_v4().to_string(),
            kind: ServerKind::Subsonic,
            name: name.unwrap_or_else(|| default_name(probe)),
            url: probe.url.clone(),
            username,
            user_id: None,
            server_type: probe.server_type.clone(),
            server_version: probe.server_version.clone(),
            allow_insecure_tls: None,
            auth_mode: Some(if api_key {
                AuthMode::ApiKey
            } else {
                AuthMode::Token
            }),
            added_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        };

        let ping = |server: &ServerConfig| {
            SubsonicClient::new(server.clone(), &input.password).call("ping", Params::new())
        };
        if let Err(error) = ping(&server) {
            if api_key || error.code != Some(TOKEN_AUTH_UNSUPPORTED) {
                return Err(error);
            }
            server.auth_mode = Some(AuthMode::Password);
            ping(&server)?;
        }
        Ok(LoginResult {
            server,
            secret: input.password.clone(),
        })
    }

    fn connect(&self, server: &ServerConfig, secret: &str) -> Result<Arc<dyn MusicProvider>> {
        // Only ever switched on here: whoever turns it off does so through `http`.
        if server.allow_insecure_tls == Some(true) {
            http::set_insecure_tls(&server.url, true);
        }
        let client = SubsonicClient::new(server.clone(), secret);
        let ping = client.call("ping", Params::new())?;

        // Extensions are optional; wrong credentials would already have failed the ping.
        let extensions = if flag(&ping, "openSubsonic") {
            client
                .call("getOpenSubsonicExtensions", Params::new())
                .unwrap_or_default()
        } else {
            Value::Null
        };
        let find = |name: &str| {
            objects(&extensions, "openSubsonicExtensions")
                .find(|e| text(e, "name").as_deref() == Some(name))
        };
        let song_lyrics = find("songLyrics");
        let server_type = text(&ping, "type")
            .or_else(|| server.server_type.clone())
            .unwrap_or_default()
            .to_lowercase();

        let capabilities = Capabilities {
            lyrics: true,
            synced_lyrics: song_lyrics.is_some(),
            word_synced_lyrics: song_lyrics.is_some_and(has_word_timing),
            similar_tracks: true,
            artist_info: true,
            top_tracks: true,
            play_queue_sync: true,
            transcode_offset: find("transcodeOffset").is_some(),
            playlist_reorder: if server_type == "navidrome" {
                PlaylistReorder::Replace
            } else {
                PlaylistReorder::RemoveAdd
            },
            public_playlists: true,
            ratings: true,
            transcoding: true,
        };
        let form_post = find("formPost").is_some();
        Ok(Arc::new(SubsonicProvider::new(
            client,
            capabilities,
            form_post,
        )))
    }
}

/// Version 2 of the `songLyrics` extension adds word timing.
fn has_word_timing(extension: &Value) -> bool {
    list(extension, "versions")
        .iter()
        .any(|version| version.as_i64() == Some(2) || version.as_str() == Some("2"))
}

/// "Navidrome (music.example.com)"
fn default_name(probe: &ServerProbe) -> String {
    let software = probe.server_type.as_deref().unwrap_or("Subsonic");
    let mut letters = software.chars();
    let software: String = match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => String::new(),
    };
    let host = Url::parse(&probe.url)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?;
            Some(match url.port() {
                Some(port) => format!("{host}:{port}"),
                None => host.to_owned(),
            })
        })
        .unwrap_or_else(|| probe.url.clone());
    format!("{software} ({host})")
}
