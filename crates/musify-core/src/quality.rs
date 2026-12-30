//! The quality badge of a track.

use crate::model::AudioFormat;

const LOSSLESS: [&str; 9] = [
    "flac", "alac", "wav", "aiff", "aif", "ape", "wv", "dsf", "dff",
];

pub fn is_lossless(format: &AudioFormat) -> bool {
    let codec = format.codec.as_deref().or(format.container.as_deref());
    let codec = codec.unwrap_or_default().to_lowercase();
    // ALAC usually arrives as "m4a"; a bit depth is only reported for lossless sources.
    let alac = codec == "m4a" && format.bit_depth.is_some_and(|b| b > 0);
    LOSSLESS.contains(&codec.as_str()) || alac
}

/// Short quality badge: "FLAC 24/96", "MP3 320", "AAC 256". `None` if the format is unknown.
pub fn quality_label(format: &AudioFormat) -> Option<String> {
    let container = format.codec.as_deref().or(format.container.as_deref())?;
    if container.is_empty() {
        return None;
    }
    let container = container.to_uppercase();
    if is_lossless(format) {
        let name = if container == "M4A" {
            "ALAC"
        } else {
            &container
        };
        let bits = format.bit_depth.filter(|&b| b > 0);
        let rate = format.sample_rate.filter(|&r| r > 0);
        return Some(match (bits, rate) {
            (Some(bits), Some(rate)) => {
                let khz = f64::from(rate) / 1000.0;
                if rate % 1000 == 0 {
                    format!("{name} {bits}/{khz}")
                } else {
                    format!("{name} {bits}/{khz:.1}")
                }
            }
            _ => name.to_owned(),
        });
    }
    let name = match container.as_str() {
        "M4A" => "AAC",
        "OGG" => "Vorbis",
        other => other,
    };
    Some(match format.bit_rate.filter(|&r| r > 0.0) {
        Some(bit_rate) => format!("{name} {bit_rate}"),
        None => name.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(container: &str) -> AudioFormat {
        AudioFormat {
            container: Some(container.to_owned()),
            ..AudioFormat::default()
        }
    }

    fn label(format: AudioFormat) -> Option<String> {
        quality_label(&format)
    }

    #[test]
    fn formats_hi_res_lossless() {
        let hi_res = AudioFormat {
            bit_depth: Some(24),
            sample_rate: Some(96_000),
            ..format("flac")
        };
        assert_eq!(label(hi_res).as_deref(), Some("FLAC 24/96"));
        let cd = AudioFormat {
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            ..format("flac")
        };
        assert_eq!(label(cd).as_deref(), Some("FLAC 16/44.1"));
    }

    #[test]
    fn detects_alac_in_m4a_by_its_bit_depth() {
        let alac = AudioFormat {
            bit_depth: Some(16),
            ..format("m4a")
        };
        assert!(is_lossless(&alac));
        assert_eq!(label(alac).as_deref(), Some("ALAC"));
        let aac = AudioFormat {
            bit_rate: Some(256.0),
            ..format("m4a")
        };
        assert_eq!(label(aac).as_deref(), Some("AAC 256"));
    }

    #[test]
    fn formats_lossy_bit_rates() {
        let mp3 = AudioFormat {
            bit_rate: Some(320.0),
            ..format("mp3")
        };
        assert_eq!(label(mp3).as_deref(), Some("MP3 320"));
        assert_eq!(label(format("ogg")).as_deref(), Some("Vorbis"));
        assert_eq!(label(AudioFormat::default()), None);
    }
}
