//! What to send a network speaker: the original file or a server transcode.

use crate::model::{AudioFormat, StreamQuality};
use crate::quality::is_lossless;

/// MIME types a device may list for a file format (first = the one Musify announces).
fn mimes(name: &str) -> Option<&'static [&'static str]> {
    // The type annotation lets the arrays of different lengths become one slice type.
    let types: &'static [&'static str] = match name {
        "flac" => &["audio/flac", "audio/x-flac"],
        "mp3" => &["audio/mpeg", "audio/mp3", "audio/mpeg3"],
        "aac" => &["audio/mp4", "audio/aac", "audio/x-m4a", "audio/m4a"],
        "m4a" => &["audio/mp4", "audio/x-m4a", "audio/m4a", "audio/aac"],
        "alac" => &["audio/x-alac", "audio/alac"],
        "ogg" => &["audio/ogg", "audio/x-ogg", "audio/vorbis"],
        "opus" => &["audio/ogg", "audio/opus"],
        "wav" => &["audio/wav", "audio/x-wav", "audio/wave"],
        "aiff" | "aif" => &["audio/aiff", "audio/x-aiff"],
        _ => return None,
    };
    Some(types)
}

/// Formats nearly every device plays; assumed when a device doesn't list its formats.
const SAFE_WHEN_UNKNOWN: [&str; 2] = ["mp3", "flac"];

/// The fallback when a device can't play the original: the server transcodes to this.
pub const FALLBACK_QUALITY: StreamQuality = StreamQuality {
    max_bit_rate_kbps: Some(320),
    format: Some("mp3"),
};
pub const FALLBACK_MIME: &str = "audio/mpeg";

/// Normalized format name of a track: ALAC is told apart from AAC (both arrive as "m4a").
pub fn format_name(format: &AudioFormat) -> String {
    let codec = format.codec.as_deref().unwrap_or_default().to_lowercase();
    let container = format
        .container
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    if codec == "alac" || (container == "m4a" && is_lossless(format)) {
        return "alac".to_owned();
    }
    if mimes(&codec).is_some() || container.is_empty() {
        codec
    } else {
        container
    }
}

/// The MIME type to announce if the device plays `name`, otherwise `None`.
pub fn playable_mime(name: &str, device_mimes: &[String]) -> Option<&'static str> {
    let candidates = mimes(name)?;
    let usual = *candidates.first()?;
    let plays = if device_mimes.is_empty() {
        SAFE_WHEN_UNKNOWN.contains(&name)
    } else {
        // Announce our usual type, as long as the device lists any spelling of it.
        candidates
            .iter()
            .any(|c| device_mimes.iter().any(|m| m == c))
    };
    plays.then_some(usual)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteChoice {
    /// Quality to request from the server: the default = original.
    pub quality: StreamQuality,
    pub mime: &'static str,
    pub original: bool,
}

/// The original when the device plays it (and its sample rate), otherwise a server transcode. A
/// transcoding stream preset keeps its bit rate and uses its format if the device plays that.
pub fn choose_remote_format(
    format: &AudioFormat,
    device_mimes: &[String],
    max_sample_rate: Option<u32>,
    preset: StreamQuality,
) -> RemoteChoice {
    let preset_format = preset.format.filter(|f| !f.is_empty());
    let preset_bit_rate = preset.max_bit_rate_kbps.filter(|&r| r > 0);
    let fallback = |quality| RemoteChoice {
        quality,
        mime: FALLBACK_MIME,
        original: false,
    };
    if preset_format.is_none() && preset_bit_rate.is_none() {
        let mime = playable_mime(&format_name(format), device_mimes);
        let rate_ok = match (max_sample_rate, format.sample_rate) {
            (Some(max), Some(rate)) if max > 0 => rate <= max,
            _ => true,
        };
        return match mime {
            Some(mime) if rate_ok => RemoteChoice {
                quality: StreamQuality::default(),
                mime,
                original: true,
            },
            _ => fallback(FALLBACK_QUALITY),
        };
    }
    match preset_format.and_then(|f| playable_mime(f, device_mimes)) {
        Some(mime) => RemoteChoice {
            quality: preset,
            mime,
            original: false,
        },
        None => fallback(StreamQuality {
            max_bit_rate_kbps: preset
                .max_bit_rate_kbps
                .or(FALLBACK_QUALITY.max_bit_rate_kbps),
            ..FALLBACK_QUALITY
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(mimes: &[&str]) -> Vec<String> {
        mimes.iter().map(|m| (*m).to_owned()).collect()
    }

    fn flac_device() -> Vec<String> {
        list(&["audio/x-flac", "audio/mpeg", "audio/mp4"])
    }

    fn cast_like() -> Vec<String> {
        list(&["audio/flac", "audio/mpeg", "audio/mp4", "audio/ogg"])
    }

    fn format(container: &str) -> AudioFormat {
        AudioFormat {
            container: Some(container.to_owned()),
            ..AudioFormat::default()
        }
    }

    fn flac_at(rate: u32) -> AudioFormat {
        AudioFormat {
            sample_rate: Some(rate),
            ..format("flac")
        }
    }

    #[test]
    fn tells_alac_from_aac() {
        let aac = AudioFormat {
            codec: Some("aac".to_owned()),
            bit_rate: Some(256.0),
            ..format("m4a")
        };
        assert_eq!(format_name(&aac), "aac");
        let alac = AudioFormat {
            bit_depth: Some(16),
            ..format("m4a")
        };
        assert_eq!(format_name(&alac), "alac");
        assert_eq!(format_name(&format("flac")), "flac");
    }

    #[test]
    fn announces_the_usual_mime_type_for_any_spelling_the_device_lists() {
        assert_eq!(
            playable_mime("flac", &list(&["audio/x-flac"])),
            Some("audio/flac")
        );
        assert_eq!(playable_mime("opus", &list(&["audio/mpeg"])), None);
        // Unknown device formats: only what nearly everything plays.
        assert_eq!(playable_mime("mp3", &[]), Some("audio/mpeg"));
        assert_eq!(playable_mime("ogg", &[]), None);
    }

    #[test]
    fn sends_the_original_when_the_device_plays_it() {
        let choice = choose_remote_format(
            &flac_at(44_100),
            &flac_device(),
            None,
            StreamQuality::default(),
        );
        assert_eq!(
            choice,
            RemoteChoice {
                quality: StreamQuality::default(),
                mime: "audio/flac",
                original: true,
            }
        );
    }

    #[test]
    fn lets_the_server_transcode_what_the_device_cannot_play() {
        let original = StreamQuality::default();
        let choose = |format: &AudioFormat| {
            choose_remote_format(format, &cast_like(), Some(96_000), original)
        };
        let alac = AudioFormat {
            bit_depth: Some(24),
            ..format("m4a")
        };
        assert_eq!(
            choose(&alac),
            RemoteChoice {
                quality: FALLBACK_QUALITY,
                mime: "audio/mpeg",
                original: false,
            }
        );
        // FLAC above the device's highest sample rate.
        assert!(!choose(&flac_at(192_000)).original);
        assert!(choose(&flac_at(96_000)).original);
    }

    #[test]
    fn keeps_a_transcoding_presets_bit_rate() {
        let preset = StreamQuality {
            max_bit_rate_kbps: Some(192),
            format: Some("opus"),
        };
        assert_eq!(
            choose_remote_format(&format("flac"), &cast_like(), Some(96_000), preset),
            RemoteChoice {
                quality: preset,
                mime: "audio/ogg",
                original: false,
            }
        );
        assert_eq!(
            choose_remote_format(&format("flac"), &flac_device(), None, preset),
            RemoteChoice {
                quality: StreamQuality {
                    max_bit_rate_kbps: Some(192),
                    format: Some("mp3"),
                },
                mime: "audio/mpeg",
                original: false,
            }
        );
    }
}
