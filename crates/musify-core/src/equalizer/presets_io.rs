//! Presets as JSON text, for sharing them through the clipboard.
//!
//! The text is the one Musify 1.x wrote and read. Everything in it comes from the user, so values are
//! validated and clamped, and unknown fields are dropped.

use musify_audio::api::{
    BassEnhancerConfig, EqConfig, EqMode, FilterKind, GraphicBands, ParametricFilter,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{MAX_PARAMETRIC_FILTERS, PREAMP_RANGE_DB, round1};
use crate::settings::PresetDsp;

const FORMAT_TAG: &str = "eq-preset";
const FORMAT_VERSION: u32 = 1;
/// Longest preset name, in characters.
pub const MAX_PRESET_NAME: usize = 60;
/// Gains of imported filters and sliders (wider than the sliders of the page).
const MAX_GAIN_DB: f64 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub struct SharedPreset {
    /// Empty if the text had none; the UI then picks a translated name.
    pub name: String,
    pub dsp: PresetDsp,
}

/// Why a text is not a usable preset. The details are for logs; the UI shows a general message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PresetParseError {
    #[error("not valid JSON")]
    InvalidJson,
    #[error("empty list")]
    EmptyList,
    #[error("not a Musify preset")]
    NotAPreset,
    #[error("dsp is incomplete")]
    Incomplete,
    #[error("{0} is not a number")]
    NotANumber(&'static str),
    #[error("{0} is not a boolean")]
    NotABool(&'static str),
    #[error("{0} is not an object")]
    NotAnObject(&'static str),
    #[error("{0} is not a list")]
    NotAList(&'static str),
    #[error("unknown band layout")]
    UnknownBandLayout,
    #[error("unknown filter type")]
    UnknownFilterType,
    #[error("unknown EQ mode")]
    UnknownMode,
}

type Result<T> = std::result::Result<T, PresetParseError>;

/// JSON text of a preset for copying to the clipboard.
pub fn serialize_preset(name: &str, dsp: &PresetDsp) -> String {
    #[derive(Serialize)]
    struct Export<'a> {
        musify: &'a str,
        version: u32,
        name: &'a str,
        dsp: &'a PresetDsp,
    }
    let export = Export {
        musify: FORMAT_TAG,
        version: FORMAT_VERSION,
        name,
        dsp,
    };
    // Plain data with string keys: serializing it cannot fail.
    serde_json::to_string_pretty(&export).unwrap_or_default()
}

/// Parses pasted preset JSON (one preset or a list). One bad entry fails the whole text.
pub fn parse_presets(text: &str) -> Result<Vec<SharedPreset>> {
    let data: Value = serde_json::from_str(text).map_err(|_| PresetParseError::InvalidJson)?;
    let list = match data {
        Value::Array(list) => list,
        entry => vec![entry],
    };
    if list.is_empty() {
        return Err(PresetParseError::EmptyList);
    }
    list.iter().map(parse_entry).collect()
}

fn parse_entry(entry: &Value) -> Result<SharedPreset> {
    if entry.get("musify").and_then(Value::as_str) != Some(FORMAT_TAG) {
        return Err(PresetParseError::NotAPreset);
    }
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(SharedPreset {
        name: name.trim().chars().take(MAX_PRESET_NAME).collect(),
        dsp: parse_dsp(entry.get("dsp"))?,
    })
}

fn parse_dsp(raw: Option<&Value>) -> Result<PresetDsp> {
    let object = |key: &str| raw.and_then(|r| r.get(key)).and_then(Value::as_object);
    let (Some(eq), Some(bass)) = (object("eq"), object("bass")) else {
        return Err(PresetParseError::Incomplete);
    };
    let bass = BassEnhancerConfig {
        enabled: boolean(bass.get("enabled"), "bass.enabled")?,
        boost_db: number(bass.get("boostDb"), 0.0, 12.0, "bass.boostDb")?,
        frequency_hz: number(bass.get("frequencyHz"), 40.0, 150.0, "bass.frequencyHz")?,
        harmonics: number(bass.get("harmonics"), 0.0, 1.0, "bass.harmonics")?,
    };
    let preamp_db = match present(eq, "preampDb") {
        None => 0.0,
        value => number(value, -PREAMP_RANGE_DB, PREAMP_RANGE_DB, "eq.preampDb")?,
    };
    let auto_headroom = match present(eq, "autoHeadroom") {
        None => true,
        value => boolean(value, "eq.autoHeadroom")?,
    };
    let loudness = raw.and_then(|r| r.get("loudnessCompensation"));
    Ok(PresetDsp {
        eq: EqConfig {
            enabled: true,
            preamp_db,
            auto_headroom,
            mode: parse_mode(eq.get("mode"))?,
        },
        bass,
        loudness_compensation: loudness == Some(&Value::Bool(true)),
    })
}

fn parse_mode(raw: Option<&Value>) -> Result<EqMode> {
    let mode = raw
        .and_then(Value::as_object)
        .ok_or(PresetParseError::NotAnObject("eq.mode"))?;
    match mode.get("type").and_then(Value::as_str) {
        Some("graphic") => {
            let bands = mode
                .get("bands")
                .filter(|b| b.is_string())
                .and_then(|b| GraphicBands::deserialize(b).ok())
                .ok_or(PresetParseError::UnknownBandLayout)?;
            let raw_gains = mode
                .get("gainsDb")
                .and_then(Value::as_array)
                .ok_or(PresetParseError::NotAList("gainsDb"))?;
            // As many values as the layout has bands: missing ones are flat, extra ones dropped.
            let gains_db = (0..bands.center_frequencies().len())
                .map(|i| match raw_gains.get(i) {
                    None => Ok(0.0),
                    value => number(value, -MAX_GAIN_DB, MAX_GAIN_DB, "gain").map(round1),
                })
                .collect::<Result<Vec<f64>>>()?;
            Ok(EqMode::Graphic { bands, gains_db })
        }
        Some("parametric") => {
            let filters = mode
                .get("filters")
                .and_then(Value::as_array)
                .ok_or(PresetParseError::NotAList("filters"))?
                .iter()
                .take(MAX_PARAMETRIC_FILTERS)
                .map(parse_filter)
                .collect::<Result<Vec<_>>>()?;
            Ok(EqMode::Parametric { filters })
        }
        _ => Err(PresetParseError::UnknownMode),
    }
}

fn parse_filter(raw: &Value) -> Result<ParametricFilter> {
    let filter = raw
        .as_object()
        .ok_or(PresetParseError::NotAnObject("filter"))?;
    let kind = filter
        .get("kind")
        .filter(|k| k.is_string())
        .and_then(|k| FilterKind::deserialize(k).ok())
        .ok_or(PresetParseError::UnknownFilterType)?;
    let gain_db = match present(filter, "gainDb") {
        None => 0.0,
        value => number(value, -MAX_GAIN_DB, MAX_GAIN_DB, "filter.gainDb")?,
    };
    Ok(ParametricFilter {
        enabled: boolean(filter.get("enabled"), "filter.enabled")?,
        kind,
        freq_hz: number(filter.get("freqHz"), 20.0, 20_000.0, "filter.freqHz")?,
        gain_db,
        q: number(filter.get("q"), 0.1, 100.0, "filter.q")?,
    })
}

/// A field that may be left out: `null` counts as left out.
fn present<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    object.get(key).filter(|v| !v.is_null())
}

fn number(value: Option<&Value>, min: f64, max: f64, what: &'static str) -> Result<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(min, max))
        .ok_or(PresetParseError::NotANumber(what))
}

fn boolean(value: Option<&Value>, what: &'static str) -> Result<bool> {
    value
        .and_then(Value::as_bool)
        .ok_or(PresetParseError::NotABool(what))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equalizer::actions::{
        EqMemory, EqModeChoice, apply_preset, set_eq_mode, snapshot_dsp,
    };
    use crate::settings::Settings;
    use serde_json::json;

    #[test]
    fn round_trips_through_serialize_and_parse() {
        let mut settings = Settings::default();
        apply_preset(&mut settings, &mut EqMemory::default(), "rock");
        let original = snapshot_dsp(&settings.dsp);
        let parsed = parse_presets(&serialize_preset("Rock!", &original)).unwrap();
        assert_eq!(parsed[0].name, "Rock!");
        assert_eq!(parsed[0].dsp, original);
    }

    #[test]
    fn round_trips_a_parametric_setup() {
        let mut settings = Settings::default();
        let mut memory = EqMemory::default();
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        let original = snapshot_dsp(&settings.dsp);
        let parsed = parse_presets(&serialize_preset("P", &original)).unwrap();
        assert_eq!(parsed[0].dsp, original);
    }

    #[test]
    fn writes_the_format_of_musify_1() {
        let text = serialize_preset("", &snapshot_dsp(&Settings::default().dsp));
        assert!(text.contains("\"name\": \"\""));
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["musify"], "eq-preset");
        assert_eq!(value["version"], 1);
        assert_eq!(value["dsp"]["eq"]["mode"]["type"], "graphic");
        assert_eq!(value["dsp"]["eq"]["mode"]["bands"], "ten");
        assert_eq!(value["dsp"]["loudnessCompensation"], false);
    }

    #[test]
    fn accepts_a_list_and_clamps_wild_values() {
        let text = serialize_preset("A", &snapshot_dsp(&Settings::default().dsp));
        let mut base: Value = serde_json::from_str(&text).unwrap();
        base["dsp"]["eq"]["preampDb"] = json!(99);
        base["dsp"]["bass"]["boostDb"] = json!(-5);
        base["dsp"]["eq"]["mode"]["gainsDb"] = json!([100]);
        let mut second = base.clone();
        second["name"] = json!("B");
        let parsed = parse_presets(&json!([base, second]).to_string()).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(
            (parsed[0].name.as_str(), parsed[1].name.as_str()),
            ("A", "B")
        );
        assert_eq!(parsed[0].dsp.eq.preamp_db, 20.0);
        assert_eq!(parsed[0].dsp.bass.boost_db, 0.0);
        let EqMode::Graphic { gains_db, .. } = &parsed[0].dsp.eq.mode else {
            panic!("graphic expected");
        };
        assert_eq!(gains_db.len(), 10);
        assert_eq!(gains_db[0], 24.0);
    }

    #[test]
    fn trims_and_shortens_names() {
        let mut value: Value = serde_json::from_str(&serialize_preset(
            "x",
            &snapshot_dsp(&Settings::default().dsp),
        ))
        .unwrap();
        value["name"] = json!(format!("  {}  ", "ä".repeat(70)));
        let parsed = parse_presets(&value.to_string()).unwrap();
        assert_eq!(parsed[0].name, "ä".repeat(MAX_PRESET_NAME));
    }

    #[test]
    fn rejects_other_texts() {
        let wobble = json!({
            "musify": "eq-preset",
            "name": "x",
            "dsp": {
                "eq": { "mode": { "type": "parametric", "filters": [
                    { "enabled": true, "kind": "wobble", "freqHz": 1, "q": 1 }
                ] } },
                "bass": { "enabled": false, "boostDb": 0, "frequencyHz": 80, "harmonics": 0 },
            },
        });
        for (text, error) in [
            ("{".to_owned(), PresetParseError::InvalidJson),
            (
                json!({ "hello": "world" }).to_string(),
                PresetParseError::NotAPreset,
            ),
            ("[]".to_owned(), PresetParseError::EmptyList),
            (
                json!({ "musify": "eq-preset", "name": "x" }).to_string(),
                PresetParseError::Incomplete,
            ),
            (wobble.to_string(), PresetParseError::UnknownFilterType),
        ] {
            assert_eq!(parse_presets(&text), Err(error), "{text}");
        }
    }
}
