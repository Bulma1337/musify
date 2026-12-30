//! Where the engine or a network speaker gets a track from.

use musify_audio::api::{ReplayGainInfo, SourceLocation, TrackSource};
use musify_cast::connect::SessionInfo;
use musify_cast::session::{RemoteCover, RemoteMeta, RemoteTrack};

use super::Environment;
use crate::model::{StreamQuality, StreamSource, Track};
use crate::network_format::{choose_remote_format, playable_mime};
use crate::provider::MusicProvider;

/// Edge length in px of the cover a speaker shows.
const REMOTE_COVER: u32 = 600;

fn http(source: StreamSource, provider: &dyn MusicProvider) -> SourceLocation {
    SourceLocation::Http {
        url: source.url,
        headers: source.headers,
        cache_key: source.cache_key,
        transcoded: source.transcoded,
        container_hint: source.container,
        time_offset: source.time_offset,
        allow_insecure_tls: provider.server().allow_insecure_tls.unwrap_or(false),
    }
}

/// The server a track comes from, if it is the connected one: ids mean nothing to another server.
fn provider_of(env: &dyn Environment, track: &Track) -> Option<super::Provider> {
    env.provider().filter(|p| p.server().id == track.server_id)
}

fn stream(env: &dyn Environment, track: &Track, quality: StreamQuality) -> Option<SourceLocation> {
    let provider = provider_of(env, track)?;
    // Offline mode: tracks that are not downloaded cannot be played.
    let source = provider.stream_source(track, quality).ok()?;
    Some(http(source, &*provider))
}

/// The downloaded file if there is one, otherwise the stream.
pub fn location(env: &dyn Environment, track: &Track) -> Option<SourceLocation> {
    match env.local_path(track) {
        Some(path) => Some(SourceLocation::Local { path }),
        None => stream(env, track, env.settings().quality),
    }
}

/// `album`: the track plays as part of its album, so its neighbors stay gapless.
pub fn local_source(
    env: &dyn Environment,
    id: &str,
    track: &Track,
    album: bool,
) -> Option<TrackSource> {
    Some(TrackSource {
        id: id.to_owned(),
        location: location(env, track)?,
        gain: track.replay_gain.map(|gain| ReplayGainInfo {
            track_gain_db: gain.track_gain,
            album_gain_db: gain.album_gain,
            track_peak: gain.track_peak,
            album_peak: gain.album_peak,
        }),
        duration_hint_ms: Some(track.duration_ms).filter(|&d| d > 0),
        album_key: track.album.as_ref().filter(|_| album).map(|a| a.id.clone()),
    })
}

/// The source for a network speaker: the original where the device plays it (downloaded file or
/// stream), otherwise a transcode by the server; plus what the device shows. The URLs may carry
/// credentials; the device only ever gets those of the local proxy.
pub fn remote_track(
    env: &dyn Environment,
    id: &str,
    track: &Track,
    device: &SessionInfo,
) -> Option<RemoteTrack> {
    let choice = choose_remote_format(
        &track.format,
        &device.mimes,
        device.max_sample_rate,
        env.settings().quality,
    );
    let downloaded = env.local_path(track).map(|path| {
        // Downloads may be stored transcoded: their own extension says what they are.
        let extension = path.extension().unwrap_or_default().to_string_lossy();
        let mime = playable_mime(&extension.to_lowercase(), &device.mimes);
        (SourceLocation::Local { path }, mime)
    });
    let (location, mime) = match downloaded {
        Some((file, Some(mime))) if choice.original => (file, mime),
        // Offline only the file can play, even in a format the device may not list.
        Some((file, mime)) => match stream(env, track, choice.quality) {
            Some(stream) => (stream, choice.mime),
            None => (file, mime.unwrap_or(choice.mime)),
        },
        None => (stream(env, track, choice.quality)?, choice.mime),
    };
    let artists: Vec<&str> = track.artists.iter().map(|a| a.name.as_str()).collect();
    let cover = provider_of(env, track)
        .zip(track.cover.as_ref())
        .map(|(provider, cover)| RemoteCover {
            url: provider.cover_url(cover, Some(REMOTE_COVER)),
            headers: Vec::new(),
            allow_insecure_tls: provider.server().allow_insecure_tls.unwrap_or(false),
        });
    Some(RemoteTrack {
        id: id.to_owned(),
        location,
        duration_hint_ms: Some(track.duration_ms).filter(|&d| d > 0),
        remote: RemoteMeta {
            mime: mime.to_owned(),
            title: track.title.clone(),
            artist: Some(artists.join(", ")).filter(|a| !a.is_empty()),
            album: track.album.as_ref().map(|a| a.name.clone()),
            cover,
        },
    })
}
