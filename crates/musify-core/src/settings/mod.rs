//! App settings: what is saved, the defaults and the migrations of older files.

pub mod accents;
pub mod home;

use musify_audio::api::{
    BassEnhancerConfig, CrossfadeConfig, DspConfig, EqConfig, NormalizationConfig, OutputConfig,
    StereoConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::StreamQuality;
use crate::persist::Persist;
use accents::DEFAULT_ACCENT;
use home::{AutoPlaylistPrefs, HomeSectionPref, default_home_sections, normalize_home_sections};

const FILE: &str = "settings.json";
const KEY: &str = "musify.settings";
const LANGUAGE_KEY: &str = "musify.language";
/// See `migrate`.
const VERSION: u32 = 4;

/// Choices for the streaming cache size (Settings → Storage).
pub const CACHE_LIMITS_GB: [u32; 4] = [1, 2, 5, 10];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShuffleAlgorithm {
    /// Fewer artist repeats.
    #[default]
    Balanced,
    /// Plain shuffle.
    Random,
}

/// Quality presets shown in Settings → Audio quality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityPreset {
    #[default]
    Original,
    High,
    Normal,
    Low,
}

impl QualityPreset {
    pub const ALL: [Self; 4] = [Self::Original, Self::High, Self::Normal, Self::Low];

    pub fn quality(self) -> StreamQuality {
        let opus = |kbps| StreamQuality {
            max_bit_rate_kbps: Some(kbps),
            format: Some("opus"),
        };
        match self {
            Self::Original => StreamQuality::default(),
            Self::High => opus(320),
            Self::Normal => opus(192),
            Self::Low => opus(96),
        }
    }
}

/// What an equalizer preset sets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PresetDsp {
    pub eq: EqConfig,
    pub bass: BassEnhancerConfig,
    pub loudness_compensation: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqPreset {
    pub id: String,
    pub name: String,
    pub dsp: PresetDsp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub shuffle_algorithm: ShuffleAlgorithm,
    /// Continue with similar tracks when the queue ends.
    pub autoplay: bool,
    /// Continue exactly where playback stopped (after closing the app or on another device) if that
    /// was at most this many minutes ago; 0 = never resume playing by itself.
    pub resume_window_min: u32,
    /// Save the play queue on the server so other devices (and this one) can continue it.
    pub sync_play_queue: bool,
    /// Look for new versions and download them in the background.
    pub auto_update: bool,
    /// Look up missing lyrics on LRCLIB (sends title, artist and album there).
    pub online_lyrics: bool,
    /// Closing the window hides it to the tray; playback continues.
    pub close_to_tray: bool,
    /// Desktop notification when a new track starts while the app is in the background.
    pub notify_track_change: bool,
    /// Show the playing track in Discord.
    pub discord_presence: bool,
    /// Look up a public album cover for Discord (sends artist and album to Deezer's and Apple's search).
    pub discord_covers: bool,
    /// Look for speakers and TVs on the local network and play on them. Off: no discovery packets are
    /// sent and no network port is opened.
    pub network_speakers: bool,
    pub streaming_quality: QualityPreset,
    pub download_quality: QualityPreset,
    /// Size limit of the audio streaming cache in GB: one of `CACHE_LIMITS_GB`.
    pub cache_limit_gb: u32,
    pub normalization: NormalizationConfig,
    pub crossfade: CrossfadeConfig,
    pub dsp: DspConfig,
    pub output: OutputConfig,
    /// Selected EQ preset (built-in or custom id), `None` = custom curve.
    pub eq_preset_id: Option<String>,
    pub custom_presets: Vec<EqPreset>,
    /// An id from `accents::ACCENT_PRESETS`.
    pub accent: String,
    /// Home page rows below the quick-access grid: order and visibility.
    pub home_sections: Vec<HomeSectionPref>,
    pub auto_playlists: AutoPlaylistPrefs,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shuffle_algorithm: ShuffleAlgorithm::Balanced,
            autoplay: true,
            resume_window_min: 10,
            sync_play_queue: true,
            auto_update: true,
            online_lyrics: true,
            close_to_tray: false,
            notify_track_change: false,
            discord_presence: true,
            discord_covers: true,
            network_speakers: true,
            streaming_quality: QualityPreset::Original,
            download_quality: QualityPreset::Original,
            cache_limit_gb: 2,
            normalization: NormalizationConfig::default(),
            crossfade: CrossfadeConfig {
                duration_ms: 0,
                skip_same_album: false,
            },
            dsp: default_dsp(),
            output: OutputConfig::default(),
            eq_preset_id: None,
            custom_presets: Vec::new(),
            accent: DEFAULT_ACCENT.to_owned(),
            home_sections: default_home_sections(),
            auto_playlists: AutoPlaylistPrefs::default(),
        }
    }
}

/// Everything off, so playback can stay bit-perfect. That includes the limiter: it changes loud
/// masters, and EQ headroom and normalization's clipping protection already prevent overs.
pub fn default_dsp() -> DspConfig {
    DspConfig {
        eq: EqConfig::default(),
        bass: BassEnhancerConfig::default(),
        stereo: StereoConfig::default(),
        loudness_compensation: false,
        limiter: false,
    }
}

impl Settings {
    pub fn load(persist: &Persist) -> Self {
        let Some((state, version)) = persist.read_state(FILE, KEY) else {
            return Self::default();
        };
        migrate(state, version)
    }

    pub fn save(&self, persist: &Persist) {
        persist.write_state(FILE, KEY, self, VERSION);
    }
}

/// The language the user picked; `None` = follow the system.
pub fn load_language(persist: &Persist) -> Option<String> {
    let (state, _) = persist.read_state(FILE, LANGUAGE_KEY)?;
    state["language"].as_str().map(str::to_owned)
}

pub fn save_language(persist: &Persist, language: Option<&str>) {
    let state = serde_json::json!({ "language": language });
    persist.write_state(FILE, LANGUAGE_KEY, &state, 1);
}

/// Older saved settings.
/// - v2: crossfade applies within albums too. Version 1 kept album tracks gapless by default, so
///   crossfade seemed not to work when listening to an album.
/// - v4: "Glut" (`ember`) is the brand color and default. Accent ids that no longer exist fall back
///   to it.
fn migrate(mut state: Value, version: u32) -> Settings {
    if version < 2 && state["crossfade"].is_object() {
        state["crossfade"]["skipSameAlbum"] = false.into();
    }
    let defaults = serde_json::to_value(Settings::default()).expect("settings are plain data");
    let mut settings: Settings = from_parts(&mut state, &defaults);
    settings.accent = accents::accent_preset(&settings.accent).id.to_owned();
    settings.home_sections = normalize_home_sections(&settings.home_sections);
    settings
}

/// One unreadable value must not reset all settings: it alone falls back to its default.
fn from_parts(state: &mut Value, defaults: &Value) -> Settings {
    if let Ok(settings) = serde_json::from_value(state.clone()) {
        return settings;
    }
    let mut merged = defaults.clone();
    for (key, default) in defaults.as_object().expect("an object") {
        let Some(saved) = state.get_mut(key).map(Value::take) else {
            continue;
        };
        merged[key] = saved;
        if serde_json::from_value::<Settings>(merged.clone()).is_err() {
            log::warn!("unreadable setting {key}, using the default");
            merged[key] = default.clone();
        }
    }
    serde_json::from_value(merged).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_bit_perfect() {
        assert!(Settings::default().dsp.is_bypass());
    }

    #[test]
    fn reads_the_settings_of_musify_1() {
        let settings = migrate(
            json!({
                "accent": "ocean", "volume": 1, "cacheLimitGb": 5, "streamingQuality": "high",
                "crossfade": { "durationMs": 4000, "skipSameAlbum": true },
                "output": { "deviceId": null, "exclusive": true },
                "homeSections": [{ "id": "random", "visible": false }, { "id": "gone", "visible": true }],
            }),
            4,
        );
        assert_eq!(settings.accent, "ocean");
        assert_eq!(settings.cache_limit_gb, 5);
        assert_eq!(
            settings.streaming_quality.quality().max_bit_rate_kbps,
            Some(320)
        );
        assert!(settings.crossfade.skip_same_album);
        assert!(settings.output.exclusive);
        assert_eq!(settings.home_sections.len(), default_home_sections().len());
        assert!(!settings.home_sections[0].visible);
        assert!(settings.autoplay, "missing values keep their default");
    }

    #[test]
    fn old_versions_are_migrated() {
        let settings = migrate(
            json!({ "accent": "purple", "crossfade": { "durationMs": 1000, "skipSameAlbum": true } }),
            1,
        );
        assert!(!settings.crossfade.skip_same_album);
        assert_eq!(settings.accent, DEFAULT_ACCENT);
    }

    #[test]
    fn one_broken_value_keeps_the_others() {
        let settings = migrate(json!({ "cacheLimitGb": "lots", "autoplay": false }), 4);
        assert_eq!(settings.cache_limit_gb, 2);
        assert!(!settings.autoplay);
    }
}
