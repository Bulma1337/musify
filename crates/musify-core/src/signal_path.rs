//! Short descriptions of what goes into the engine and what reaches the device.
//!
//! Units are the same in every language. The words "exclusive" and "shared" are not, so the caller
//! passes them in.

use musify_audio::api::{DeviceSampleFormat, ExclusiveCaps, OutputFormat, SourceFormat};

use crate::equalizer::geometry::format_number;

/// "44.1 kHz", "96 kHz"
pub fn format_sample_rate(hz: u32, decimal: char) -> String {
    let khz = format_number(f64::from(hz) / 1000.0, 0, 1, decimal);
    format!("{khz} kHz")
}

/// "FLAC · 24 Bit · 96 kHz" for lossless, "MP3 · 320 kbit/s · 44.1 kHz" for lossy sources.
pub fn format_source_format(format: &SourceFormat, decimal: char) -> String {
    let mut parts = vec![format.codec.to_uppercase()];
    if let Some(bits) = format.bits_per_sample.filter(|&b| b > 0) {
        parts.push(format!("{bits} Bit"));
    } else if let Some(kbps) = format.bitrate_kbps.filter(|&b| b > 0) {
        parts.push(format!("{kbps} kbit/s"));
    }
    if format.sample_rate > 0 {
        parts.push(format_sample_rate(format.sample_rate, decimal));
    }
    parts.join(" · ")
}

/// "Sound Blaster X5 · 192 kHz · 32 Bit · exclusive"
pub fn format_output_format(
    format: &OutputFormat,
    exclusive: &str,
    shared: &str,
    decimal: char,
) -> String {
    let parts = [
        format.device_name.clone(),
        format_sample_rate(format.sample_rate, decimal),
        format
            .sample_format
            .map(format_device_format)
            .unwrap_or_default(),
        if format.exclusive { exclusive } else { shared }.to_owned(),
    ];
    let present: Vec<String> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    present.join(" · ")
}

/// Bits of a device format as shown to the user; floats count their container.
pub fn device_format_bits(format: DeviceSampleFormat) -> u32 {
    match format {
        DeviceSampleFormat::Int16 => 16,
        DeviceSampleFormat::Int24 | DeviceSampleFormat::Int24In32 => 24,
        DeviceSampleFormat::Int32 | DeviceSampleFormat::Float32 => 32,
        DeviceSampleFormat::Float64 => 64,
        DeviceSampleFormat::Other => 8,
    }
}

/// "24 Bit", "32 Bit", "32 Bit Float".
pub fn format_device_format(format: DeviceSampleFormat) -> String {
    let bits = device_format_bits(format);
    if format.is_float() {
        format!("{bits} Bit Float")
    } else {
        format!("{bits} Bit")
    }
}

/// The best a device does in exclusive mode, for "Exclusive up to 32 bit / 384 kHz".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExclusiveSummary {
    pub bits: u32,
    /// Hz; write it with [`format_sample_rate`].
    pub max_rate: u32,
}

/// `None` if the capabilities are unknown.
pub fn exclusive_summary(caps: Option<&ExclusiveCaps>) -> Option<ExclusiveSummary> {
    let caps = caps?;
    Some(ExclusiveSummary {
        // A device that only takes floats counts as 32 bit.
        bits: caps.max_int_bits().unwrap_or(32),
        max_rate: caps.max_rate()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use musify_audio::api::ExclusiveMode;

    fn output() -> OutputFormat {
        OutputFormat {
            device_name: "DAC".to_owned(),
            sample_rate: 192_000,
            channels: 2,
            exclusive: true,
            bit_perfect: true,
            sample_format: Some(DeviceSampleFormat::Int32),
            source_rate: Some(192_000),
            resampled: false,
            exclusive_fallback: None,
        }
    }

    #[test]
    fn names_device_formats_by_their_bits() {
        assert_eq!(
            format_device_format(DeviceSampleFormat::Int24In32),
            "24 Bit"
        );
        assert_eq!(format_device_format(DeviceSampleFormat::Int32), "32 Bit");
        assert_eq!(
            format_device_format(DeviceSampleFormat::Float32),
            "32 Bit Float"
        );
    }

    #[test]
    fn describes_the_output() {
        let line = |format: &OutputFormat| format_output_format(format, "exclusive", "shared", '.');
        assert_eq!(line(&output()), "DAC · 192 kHz · 32 Bit · exclusive");
        let shared = OutputFormat {
            sample_rate: 48_000,
            exclusive: false,
            sample_format: None,
            ..output()
        };
        assert_eq!(line(&shared), "DAC · 48 kHz · shared");
    }

    #[test]
    fn describes_the_source() {
        assert_eq!(format_sample_rate(44_100, '.'), "44.1 kHz");
        assert_eq!(format_sample_rate(44_100, ','), "44,1 kHz");
        assert_eq!(format_sample_rate(96_000, '.'), "96 kHz");
        let flac = SourceFormat {
            codec: "flac".to_owned(),
            sample_rate: 96_000,
            bits_per_sample: Some(24),
            channels: 2,
            bitrate_kbps: Some(2800),
            lossless: true,
            float: false,
        };
        assert_eq!(format_source_format(&flac, '.'), "FLAC · 24 Bit · 96 kHz");
        let mp3 = SourceFormat {
            codec: "mp3".to_owned(),
            sample_rate: 44_100,
            bits_per_sample: None,
            bitrate_kbps: Some(320),
            lossless: false,
            ..flac
        };
        assert_eq!(
            format_source_format(&mp3, '.'),
            "MP3 · 320 kbit/s · 44.1 kHz"
        );
    }

    #[test]
    fn summarizes_the_best_exclusive_mode() {
        let caps = ExclusiveCaps {
            modes: vec![
                ExclusiveMode {
                    sample_rate: 44_100,
                    formats: vec![DeviceSampleFormat::Int32, DeviceSampleFormat::Float32],
                },
                ExclusiveMode {
                    sample_rate: 384_000,
                    formats: vec![DeviceSampleFormat::Int24In32],
                },
            ],
        };
        assert_eq!(
            exclusive_summary(Some(&caps)),
            Some(ExclusiveSummary {
                bits: 32,
                max_rate: 384_000
            })
        );
        assert_eq!(exclusive_summary(None), None);
        assert_eq!(exclusive_summary(Some(&ExclusiveCaps::default())), None);
    }
}
