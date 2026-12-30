//! Jellyfin servers: recognizing an address, signing in and connecting.

mod client;
mod mappers;
mod media;
mod moves;
mod provider;
mod wire;

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Value, json};
use url::Url;

use crate::http::{self, Request};
use crate::model::{Capabilities, PlaylistReorder, ServerConfig, ServerKind};
use crate::persist::Persist;
use crate::provider::{
    ErrorKind, LoginInput, LoginResult, MusicProvider, ProviderError, ProviderFactory, Result,
    ServerProbe,
};

use client::{Client, Params};
use provider::JellyfinProvider;
use wire::{WireAuthResult, WireItem};

const DEVICE_FILE: &str = "device.json";
const DEVICE_KEY: &str = "deviceId";

/// Everything below is available in Jellyfin 12.x (lyric cues, playlist Move, InstantMix, …).
fn capabilities() -> Capabilities {
    Capabilities {
        lyrics: true,
        synced_lyrics: true,
        word_synced_lyrics: true,
        similar_tracks: true,
        artist_info: true,
        top_tracks: true,
        play_queue_sync: false,
        transcode_offset: true,
        playlist_reorder: PlaylistReorder::Move,
        public_playlists: true,
        ratings: false,
        transcoding: true,
    }
}

/// Creates Jellyfin providers. The store keeps the id this installation shows to servers.
pub struct JellyfinFactory {
    pub persist: Persist,
}

impl JellyfinFactory {
    /// One random id per installation, kept so the server shows one device across restarts.
    fn device_id(&self) -> String {
        // Two first connections at the same moment must not make two ids.
        static CREATING: Mutex<()> = Mutex::new(());
        let _creating = CREATING.lock();
        let stored: Option<String> = self.persist.read(DEVICE_FILE, DEVICE_KEY);
        if let Some(id) = stored.filter(|id| !id.is_empty()) {
            return id;
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        self.persist.write(DEVICE_FILE, DEVICE_KEY, &id);
        id
    }
}

impl ProviderFactory for JellyfinFactory {
    fn probe(&self, url: &str) -> Result<Option<ServerProbe>> {
        let base = url.trim_end_matches('/');
        let address = format!("{base}/System/Info/Public");
        let request = Request {
            headers: vec![("Accept".to_owned(), "application/json".to_owned())],
            ..Request::default()
        };
        // HTTP errors and other bodies just mean "not Jellyfin"; network and timeout errors are
        // passed on.
        let response = http::send(&address, request)?;
        if !response.status().is_success() {
            return Ok(None);
        }
        let body = http::bytes(response, &address)?;
        let Ok(info) = serde_json::from_slice::<Value>(&body) else {
            return Ok(None);
        };
        if !looks_like_jellyfin(&info) {
            return Ok(None);
        }
        Ok(Some(ServerProbe {
            kind: ServerKind::Jellyfin,
            server_type: Some("jellyfin".to_owned()),
            server_version: text(&info, "Version").map(str::to_owned),
            url: base.to_owned(),
        }))
    }

    fn login(&self, input: &LoginInput, probe: &ServerProbe) -> Result<LoginResult> {
        let username = input.username.trim().to_owned();
        let name = match input.name.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => name.to_owned(),
            None => format!("Jellyfin ({})", host_with_port(&probe.url)?),
        };
        let mut server = ServerConfig {
            id: uuid::Uuid::new_v4().to_string(),
            kind: ServerKind::Jellyfin,
            name,
            url: probe.url.clone(),
            username: username.clone(),
            user_id: None,
            server_type: Some("jellyfin".to_owned()),
            server_version: probe.server_version.clone(),
            allow_insecure_tls: None,
            auth_mode: None,
            added_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        };

        let client = Client::new(server.clone(), None, self.device_id());
        let auth: WireAuthResult = client.post_json(
            "/Users/AuthenticateByName",
            json!({ "Username": username, "Pw": input.password }),
        )?;
        let token = auth.access_token.filter(|t| !t.is_empty());
        let user_id = auth.user.and_then(|u| u.id).filter(|id| !id.is_empty());
        let (Some(token), Some(user_id)) = (token, user_id) else {
            let message = "Jellyfin login returned no token";
            return Err(ProviderError::new(ErrorKind::InvalidResponse, message));
        };
        server.user_id = Some(user_id);
        Ok(LoginResult {
            server,
            secret: token,
        })
    }

    fn connect(&self, server: &ServerConfig, secret: &str) -> Result<Arc<dyn MusicProvider>> {
        if server.allow_insecure_tls == Some(true) {
            http::set_insecure_tls(&server.url, true);
        }
        let device_id = self.device_id();
        let mut config = server.clone();
        if config.user_id.as_deref().is_none_or(str::is_empty) {
            // Configs created before the user id was stored: ask who the token belongs to.
            let client = Client::new(config.clone(), Some(secret), device_id.clone());
            let me: WireItem = client.get_json("/Users/Me", &Params::new())?;
            if me.id.is_empty() {
                let message = "Jellyfin returned no user id";
                return Err(ProviderError::new(ErrorKind::InvalidResponse, message));
            }
            config.user_id = Some(me.id);
        }
        let client = Client::new(config, Some(secret), device_id);
        let provider = JellyfinProvider::new(client, capabilities());
        provider.ping()?;
        Ok(Arc::new(provider))
    }
}

/// A field of the public server info that is a text with something in it.
fn text<'a>(info: &'a Value, key: &str) -> Option<&'a str> {
    info.get(key)?.as_str().filter(|s| !s.is_empty())
}

fn looks_like_jellyfin(info: &Value) -> bool {
    let product = text(info, "ProductName");
    product.is_some_and(|name| name.to_ascii_lowercase().contains("jellyfin"))
        || (text(info, "Id").is_some() && text(info, "Version").is_some())
}

/// `host[:port]` as shown in the default server name; default ports are left out.
fn host_with_port(url: &str) -> Result<String> {
    let invalid = || ProviderError::new(ErrorKind::InvalidResponse, "Invalid address");
    let parsed = Url::parse(url).map_err(|_| invalid())?;
    let host = parsed.host_str().ok_or_else(invalid)?;
    Ok(match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_name_shows_host_and_port() {
        assert_eq!(host_with_port("https://jf.test").as_deref(), Ok("jf.test"));
        assert_eq!(
            host_with_port("http://192.168.0.5:8096/jellyfin").as_deref(),
            Ok("192.168.0.5:8096")
        );
        assert!(host_with_port("nonsense").is_err());
    }
}
