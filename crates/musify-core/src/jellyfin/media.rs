//! Where the audio of a track comes from: the original file or a transcode.

use musify_audio::api::{TimeOffsetParam, TimeOffsetUnit};

use crate::model::{StreamQuality, StreamSource, Track};
use crate::provider::Result;

use super::client::{Client, Params, item_path};

/// Codec and container of a transcode (`/Audio/{id}/universal`).
struct Transcode {
    name: String,
    codec: String,
    container: String,
}

fn transcode_format(requested: Option<&str>) -> Transcode {
    let name = requested.unwrap_or("mp3").to_ascii_lowercase();
    let (codec, container) = match name.as_str() {
        "mp3" => ("mp3", "mp3"),
        "opus" => ("opus", "ogg"),
        "ogg" | "vorbis" => ("vorbis", "ogg"),
        "aac" => ("aac", "aac"),
        "m4a" => ("aac", "mp4"),
        "flac" => ("flac", "flac"),
        other => {
            let plain = (1..=10).contains(&other.len())
                && other
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
            if !plain {
                return transcode_format(None);
            }
            (other, other)
        }
    };
    Transcode {
        codec: codec.to_owned(),
        container: container.to_owned(),
        name,
    }
}

/// Original quality is the untouched file (`static=true` stream, or `/Download`); a bitrate limit
/// goes through the universal endpoint, which always transcodes because no direct-play container
/// is offered. Credentials travel in the header only, never in the address.
pub fn media_source(
    client: &Client,
    download: bool,
    track: &Track,
    quality: StreamQuality,
) -> Result<StreamSource> {
    let server_id = &client.server.id;
    let headers = client.auth_headers();
    let Some(kbps) = quality.max_bit_rate_kbps.filter(|k| *k > 0) else {
        let url = if download {
            let path = item_path("/Items", &track.id, "/Download");
            client.url(&path, &Params::new())
        } else {
            let params = Params::new()
                .set("static", true)
                .set("mediaSourceId", &track.id);
            client.url(&item_path("/Audio", &track.id, "/stream"), &params)
        };
        return Ok(StreamSource {
            url,
            headers,
            cache_key: format!("{server_id}:{}:raw:0", track.id),
            transcoded: false,
            container: track.format.container.clone().filter(|c| !c.is_empty()),
            time_offset: None,
        });
    };

    let format = transcode_format(quality.format);
    let bits_per_second = u64::from(kbps) * 1000;
    let params = Params::new()
        .set("userId", client.user_id()?)
        .set("deviceId", &client.device_id)
        .set("mediaSourceId", &track.id)
        .set("audioCodec", &format.codec)
        .set("transcodingContainer", &format.container)
        .set("transcodingProtocol", "http")
        .set("audioBitRate", bits_per_second)
        .set("maxStreamingBitrate", bits_per_second);
    Ok(StreamSource {
        url: client.url(&item_path("/Audio", &track.id, "/universal"), &params),
        headers,
        cache_key: format!("{server_id}:{}:{}:{kbps}", track.id, format.name),
        transcoded: true,
        container: Some(format.container),
        time_offset: Some(TimeOffsetParam {
            param: "startTimeTicks".to_owned(),
            unit: TimeOffsetUnit::Ticks,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcode_formats() {
        let of = |requested| {
            let t = transcode_format(requested);
            (t.name, t.codec, t.container)
        };
        let is = |n: &str, c: &str, k: &str| (n.to_owned(), c.to_owned(), k.to_owned());
        assert_eq!(of(None), is("mp3", "mp3", "mp3"));
        assert_eq!(of(Some("OGG")), is("ogg", "vorbis", "ogg"));
        assert_eq!(of(Some("m4a")), is("m4a", "aac", "mp4"));
        assert_eq!(of(Some("wma")), is("wma", "wma", "wma"));
        assert_eq!(of(Some("a&b=c")), is("mp3", "mp3", "mp3"));
    }
}
