//! The built-in equalizer presets.

use musify_audio::api::{BassEnhancerConfig, DspConfig, EqConfig, EqMode, GraphicBands};

use super::resample_graphic_gains;
use crate::settings::PresetDsp;

/// A preset that ships with the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuiltInPreset {
    /// Stable id; the display name is the text `equalizer.presetNames.<id>`.
    pub id: &'static str,
    /// Octave-band gains in dB for 31.5, 63, 125, 250, 500, 1k, 2k, 4k, 8k, 16k Hz.
    pub gains_db: [f64; 10],
    /// Presets without this turn the bass enhancer off (keeping the user's values).
    pub bass: Option<BassEnhancerConfig>,
}

const fn preset(id: &'static str, gains_db: [f64; 10]) -> BuiltInPreset {
    BuiltInPreset {
        id,
        gains_db,
        bass: None,
    }
}

const fn with_bass(
    preset: BuiltInPreset,
    boost_db: f64,
    frequency_hz: f64,
    harmonics: f64,
) -> BuiltInPreset {
    BuiltInPreset {
        bass: Some(BassEnhancerConfig {
            enabled: true,
            boost_db,
            frequency_hz,
            harmonics,
        }),
        ..preset
    }
}

/// Starting points for listening on typical headphones and speakers, kept within ±8 dB so that
/// auto headroom costs little level. In the order the menu lists them.
#[rustfmt::skip]
pub static BUILT_IN_PRESETS: [BuiltInPreset; 22] = [
    preset("flat", [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    // Gentle low-end lift plus the bass enhancer's harmonics for weight on small drivers.
    with_bass(preset("deepBass", [3.0, 3.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]), 6.0, 80.0, 0.4),
    preset("bassBooster", [6.0, 5.5, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    preset("bassReducer", [-6.0, -5.0, -3.5, -1.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    preset("vShape", [5.0, 4.0, 2.0, -1.0, -3.0, -3.0, -1.0, 2.0, 4.5, 5.0]),
    // Low shelf lift, an open presence region and a little taken off the top: a common
    // "target curve" shape for headphones that measure close to flat.
    preset("headphoneTarget", [5.0, 4.5, 2.0, 0.0, -0.5, 0.0, 1.0, 2.5, -1.0, -2.0]),
    preset("vocal", [-3.0, -2.5, -1.5, 0.0, 1.5, 3.0, 3.5, 2.5, 0.5, 0.0]),
    preset("acoustic", [4.0, 3.5, 2.5, 0.5, 1.0, 1.0, 2.0, 2.5, 3.0, 2.0]),
    preset("classical", [2.0, 1.5, 1.0, 0.5, 0.0, 0.0, 0.0, 1.0, 2.0, 2.5]),
    preset("electronic", [5.0, 4.5, 1.5, 0.0, -2.0, 2.0, 0.5, 1.5, 4.5, 5.0]),
    preset("hipHop", [5.5, 5.0, 2.5, 3.0, -1.0, -1.0, 1.5, -0.5, 2.0, 3.0]),
    preset("rock", [5.0, 4.0, 2.5, 1.0, -1.0, -1.5, 0.5, 2.5, 3.5, 4.0]),
    preset("metal", [4.5, 3.5, 0.0, 1.5, -1.5, -2.5, 0.0, 2.0, 4.0, 4.5]),
    preset("pop", [-1.5, -0.5, 1.5, 3.0, 3.5, 3.0, 1.5, 0.0, -0.5, -1.5]),
    preset("jazz", [2.5, 2.0, 1.0, 2.0, -1.0, -1.0, 0.0, 1.5, 2.5, 3.0]),
    preset("dance", [6.0, 5.0, 3.0, 0.5, 0.0, -1.5, -1.0, 0.0, 3.0, 3.5]),
    // Roughly the inverse of the ear's reduced low/high sensitivity at low listening levels.
    preset("loudness", [6.0, 4.5, 1.5, 0.0, -1.0, -1.0, 0.0, 1.0, 3.5, 5.0]),
    preset("trebleBooster", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 5.5, 6.0]),
    preset("trebleReducer", [0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -2.5, -4.0, -5.5, -6.0]),
    // Quiet listening: less low-end rumble and sibilance, mids stay clear.
    preset("lateNight", [-4.0, -3.0, -1.5, 0.0, 1.0, 1.5, 1.0, -0.5, -2.0, -3.5]),
    // Drivers that cannot reproduce the deep bass: cut it and let harmonics suggest it instead.
    with_bass(preset("smallSpeakers", [-8.0, -6.0, -2.0, 2.5, 2.0, 1.0, 1.5, 2.5, 2.0, 0.5]), 2.0, 120.0, 0.6),
    preset("speech", [-8.0, -6.0, -3.0, -0.5, 1.5, 3.0, 3.5, 2.0, -1.0, -3.0]),
];

pub fn is_built_in_preset_id(id: &str) -> bool {
    get_built_in_preset(id).is_some()
}

pub fn get_built_in_preset(id: &str) -> Option<&'static BuiltInPreset> {
    BUILT_IN_PRESETS.iter().find(|p| p.id == id)
}

/// The configuration a built-in preset produces, adapted to the user's current band layout.
pub fn built_in_preset_dsp(preset: &BuiltInPreset, current: &DspConfig) -> PresetDsp {
    let bands = match &current.eq.mode {
        EqMode::Graphic { bands, .. } => *bands,
        EqMode::Parametric { .. } => GraphicBands::Ten,
    };
    let eq = EqConfig {
        enabled: true,
        preamp_db: 0.0,
        auto_headroom: true,
        mode: EqMode::Graphic {
            bands,
            gains_db: resample_graphic_gains(&preset.gains_db, GraphicBands::Ten, bands),
        },
    };
    let bass = preset.bass.unwrap_or(BassEnhancerConfig {
        enabled: false,
        ..current.bass
    });
    // Loudness compensation depends on the listening level, not on the curve: leave it alone.
    PresetDsp {
        eq,
        bass,
        loudness_compensation: current.loudness_compensation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::default_dsp;
    use std::collections::HashSet;

    #[test]
    fn twenty_two_presets_inside_the_slider_range() {
        let ids: HashSet<&str> = BUILT_IN_PRESETS.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), 22);
        for preset in &BUILT_IN_PRESETS {
            assert!(
                preset.gains_db.iter().all(|g| g.abs() <= 12.0),
                "{}",
                preset.id
            );
        }
        assert_eq!(get_built_in_preset("flat").unwrap().gains_db, [0.0; 10]);
        assert!(!is_built_in_preset_id("custom-1"));
    }

    /// The engine is measured with the gains in this file, so they have to be the real ones.
    #[test]
    fn the_measured_presets_are_the_shipped_ones() {
        let file = include_str!("../../../musify-audio/tests/golden/graphic_eq.json");
        let golden: serde_json::Value = serde_json::from_str(file).unwrap();
        let measured: Vec<(String, Vec<f64>)> = golden["presets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                let gains = serde_json::from_value(p["gainsDb"].clone()).unwrap();
                (p["id"].as_str().unwrap().to_owned(), gains)
            })
            .collect();
        let shipped: Vec<(String, Vec<f64>)> = BUILT_IN_PRESETS
            .iter()
            .map(|p| (p.id.to_owned(), p.gains_db.to_vec()))
            .collect();
        assert_eq!(measured, shipped);
    }

    #[test]
    fn only_two_presets_use_the_bass_enhancer() {
        let with_bass: Vec<&str> = BUILT_IN_PRESETS
            .iter()
            .filter(|p| p.bass.is_some())
            .map(|p| p.id)
            .collect();
        assert_eq!(with_bass, ["deepBass", "smallSpeakers"]);
    }

    #[test]
    fn adapts_to_the_31_band_layout() {
        let preset = get_built_in_preset("vShape").unwrap();
        let mut current = default_dsp();
        current.eq.mode = EqMode::Graphic {
            bands: GraphicBands::ThirtyOne,
            gains_db: vec![0.0; 31],
        };
        let EqMode::Graphic { gains_db, .. } = built_in_preset_dsp(preset, &current).eq.mode else {
            panic!("graphic expected");
        };
        assert_eq!(gains_db.len(), 31);
        // The octave centers keep their exact values.
        let thirty = GraphicBands::ThirtyOne.center_frequencies();
        for (i, f) in GraphicBands::Ten.center_frequencies().iter().enumerate() {
            let at = thirty.iter().position(|t| t == f).unwrap();
            assert_eq!(gains_db[at], preset.gains_db[i]);
        }
    }
}
