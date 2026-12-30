//! Everything the equalizer page does to the settings. The engine follows the settings, so nothing
//! here talks to it: after an action the caller saves and sends `settings.dsp` to the engine.

use std::time::{SystemTime, UNIX_EPOCH};

use musify_audio::api::{
    BassEnhancerConfig, DspConfig, EqConfig, EqMode, FilterKind, GraphicBands, ParametricFilter,
};
use musify_audio::dsp::AutoEqError;

use super::presets::{BuiltInPreset, built_in_preset_dsp, get_built_in_preset};
use super::presets_io::{PresetParseError, SharedPreset, parse_presets};
use super::{
    MAX_PARAMETRIC_FILTERS, PREAMP_RANGE_DB, SLIDER_RANGE_DB, fit_parametric_to_graphic,
    resample_graphic_gains, round1,
};
use crate::player_shuffle::Random;
use crate::settings::{EqPreset, PresetDsp, Settings};

/// The three tabs of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqModeChoice {
    Ten,
    ThirtyOne,
    Parametric,
}

impl EqModeChoice {
    pub const ALL: [Self; 3] = [Self::Ten, Self::ThirtyOne, Self::Parametric];

    pub fn of(mode: &EqMode) -> Self {
        match mode {
            EqMode::Graphic {
                bands: GraphicBands::Ten,
                ..
            } => Self::Ten,
            EqMode::Graphic { .. } => Self::ThirtyOne,
            EqMode::Parametric { .. } => Self::Parametric,
        }
    }

    /// The graphic layout of the tab; `None` for the parametric one.
    pub fn bands(self) -> Option<GraphicBands> {
        match self {
            Self::Ten => Some(GraphicBands::Ten),
            Self::ThirtyOne => Some(GraphicBands::ThirtyOne),
            Self::Parametric => None,
        }
    }
}

/// The parametric filter list and the last graphic curve survive switching tabs. They only live for
/// the session, so whoever runs the page owns one of these and never saves it.
#[derive(Clone, Debug, Default)]
pub struct EqMemory {
    parametric: Option<Vec<ParametricFilter>>,
    graphic: Option<(GraphicBands, Vec<f64>)>,
}

impl EqMemory {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn remember_filters(&mut self, mode: &EqMode) {
        if let EqMode::Parametric { filters } = mode {
            self.parametric = Some(filters.clone());
        }
    }
}

/// Changes to one parametric filter; `None` keeps the value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FilterPatch {
    pub enabled: Option<bool>,
    pub kind: Option<FilterKind>,
    pub freq_hz: Option<f64>,
    pub gain_db: Option<f64>,
    pub q: Option<f64>,
}

impl FilterPatch {
    fn apply(self, filter: &mut ParametricFilter) {
        filter.enabled = self.enabled.unwrap_or(filter.enabled);
        filter.kind = self.kind.unwrap_or(filter.kind);
        filter.freq_hz = self.freq_hz.unwrap_or(filter.freq_hz);
        filter.gain_db = self.gain_db.unwrap_or(filter.gain_db);
        filter.q = self.q.unwrap_or(filter.q);
    }
}

/// Changes to the bass enhancer; `None` keeps the value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BassPatch {
    pub enabled: Option<bool>,
    pub boost_db: Option<f64>,
    pub frequency_hz: Option<f64>,
    pub harmonics: Option<f64>,
}

/// A preset by its id.
#[derive(Clone, Copy, Debug)]
pub enum FoundPreset<'a> {
    BuiltIn(&'static BuiltInPreset),
    Custom(&'a EqPreset),
}

/// The user changed the sound. A built-in preset no longer describes it; a custom one stays
/// selected and shows as changed.
fn mark_edited(settings: &mut Settings) {
    let built_in = settings
        .eq_preset_id
        .as_deref()
        .and_then(get_built_in_preset);
    if built_in.is_some() {
        settings.eq_preset_id = None;
    }
}

pub fn default_parametric_filters() -> Vec<ParametricFilter> {
    [60.0, 250.0, 1000.0, 4000.0, 12_000.0]
        .into_iter()
        .map(|freq_hz| ParametricFilter {
            enabled: true,
            kind: FilterKind::Peaking,
            freq_hz,
            gain_db: 0.0,
            q: 1.0,
        })
        .collect()
}

/// Parametric filters that sound like the given graphic curve (empty curve: neutral starter
/// filters).
pub fn filters_from_graphic(bands: GraphicBands, gains_db: &[f64]) -> Vec<ParametricFilter> {
    let to_filters = |bands: GraphicBands, gains: &[f64]| -> Vec<ParametricFilter> {
        fit_parametric_to_graphic(bands, gains)
            .into_iter()
            .map(|f| ParametricFilter {
                gain_db: round1(f.gain_db),
                ..f
            })
            .filter(|f| f.gain_db.abs() >= 0.1)
            .collect()
    };
    let mut filters = to_filters(bands, gains_db);
    if filters.len() > MAX_PARAMETRIC_FILTERS && bands == GraphicBands::ThirtyOne {
        let octaves = resample_graphic_gains(gains_db, GraphicBands::ThirtyOne, GraphicBands::Ten);
        filters = to_filters(GraphicBands::Ten, &octaves);
    }
    if filters.is_empty() {
        default_parametric_filters()
    } else {
        filters
    }
}

/// Switches the equalizer on or off (also used for the A/B comparison, so it keeps the preset).
pub fn set_eq_enabled(settings: &mut Settings, enabled: bool) {
    settings.dsp.eq.enabled = enabled;
}

pub fn set_eq_mode(settings: &mut Settings, memory: &mut EqMemory, target: EqModeChoice) {
    let next = match (&settings.dsp.eq.mode, target.bands()) {
        (EqMode::Parametric { .. }, None) => None,
        (EqMode::Graphic { bands, gains_db }, None) => {
            memory.graphic = Some((*bands, gains_db.clone()));
            let filters = memory
                .parametric
                .clone()
                .unwrap_or_else(|| filters_from_graphic(*bands, gains_db));
            Some(EqMode::Parametric { filters })
        }
        (EqMode::Parametric { filters }, Some(target)) => {
            memory.parametric = Some(filters.clone());
            let gains_db = match &memory.graphic {
                Some((bands, gains)) => resample_graphic_gains(gains, *bands, target),
                None => vec![0.0; target.center_frequencies().len()],
            };
            Some(EqMode::Graphic {
                bands: target,
                gains_db,
            })
        }
        (EqMode::Graphic { bands, gains_db }, Some(target)) => {
            (*bands != target).then(|| EqMode::Graphic {
                bands: target,
                gains_db: resample_graphic_gains(gains_db, *bands, target),
            })
        }
    };
    if let Some(mode) = next {
        settings.dsp.eq.mode = mode;
    }
    mark_edited(settings);
}

pub fn set_graphic_gain(settings: &mut Settings, index: usize, gain_db: f64) {
    if !gain_db.is_finite() {
        return;
    }
    if let EqMode::Graphic { gains_db, .. } = &mut settings.dsp.eq.mode
        && let Some(gain) = gains_db.get_mut(index)
    {
        *gain = round1(gain_db.clamp(-SLIDER_RANGE_DB, SLIDER_RANGE_DB));
    }
    mark_edited(settings);
}

pub fn set_preamp(settings: &mut Settings, preamp_db: f64) {
    // NaN would be saved as `null` and make the setting unreadable.
    if !preamp_db.is_finite() {
        return;
    }
    settings.dsp.eq.preamp_db = round1(preamp_db.clamp(-PREAMP_RANGE_DB, PREAMP_RANGE_DB));
    mark_edited(settings);
}

pub fn set_auto_headroom(settings: &mut Settings, auto_headroom: bool) {
    settings.dsp.eq.auto_headroom = auto_headroom;
    mark_edited(settings);
}

fn edit_filters<T>(
    settings: &mut Settings,
    change: impl FnOnce(&mut Vec<ParametricFilter>) -> Option<T>,
) -> Option<T> {
    let result = match &mut settings.dsp.eq.mode {
        EqMode::Parametric { filters } => change(filters),
        EqMode::Graphic { .. } => None,
    };
    mark_edited(settings);
    result
}

pub fn update_filter(settings: &mut Settings, index: usize, patch: FilterPatch) {
    edit_filters(settings, |filters| {
        filters.get_mut(index).map(|f| patch.apply(f))
    });
}

/// Appends a filter (a flat one at 1 kHz unless the patch says otherwise) and returns its index.
/// `None` outside the parametric mode or when the list is full.
pub fn add_filter(settings: &mut Settings, patch: FilterPatch) -> Option<usize> {
    edit_filters(settings, |filters| {
        if filters.len() >= MAX_PARAMETRIC_FILTERS {
            return None;
        }
        let mut filter = ParametricFilter {
            enabled: true,
            kind: FilterKind::Peaking,
            freq_hz: 1000.0,
            gain_db: 0.0,
            q: 1.0,
        };
        patch.apply(&mut filter);
        filters.push(filter);
        Some(filters.len() - 1)
    })
}

pub fn remove_filter(settings: &mut Settings, index: usize) {
    edit_filters(settings, |filters| {
        (index < filters.len()).then(|| filters.remove(index))
    });
}

pub fn update_bass(settings: &mut Settings, patch: BassPatch) {
    let bass = settings.dsp.bass;
    settings.dsp.bass = BassEnhancerConfig {
        enabled: patch.enabled.unwrap_or(bass.enabled),
        boost_db: patch.boost_db.unwrap_or(bass.boost_db),
        frequency_hz: patch.frequency_hz.unwrap_or(bass.frequency_hz),
        harmonics: patch.harmonics.unwrap_or(bass.harmonics),
    };
    mark_edited(settings);
}

pub fn set_loudness_compensation(settings: &mut Settings, on: bool) {
    settings.dsp.loudness_compensation = on;
}

pub fn set_limiter(settings: &mut Settings, on: bool) {
    settings.dsp.limiter = on;
}

/// Flat curve in the current layout, preamp 0 dB, automatic headroom on. The bass enhancer stays
/// as it is.
pub fn reset_eq(settings: &mut Settings, memory: &mut EqMemory) {
    memory.clear();
    let eq = &mut settings.dsp.eq;
    eq.preamp_db = 0.0;
    eq.auto_headroom = true;
    let graphic = match &mut eq.mode {
        EqMode::Graphic { gains_db, .. } => {
            gains_db.fill(0.0);
            true
        }
        EqMode::Parametric { filters } => {
            *filters = default_parametric_filters();
            false
        }
    };
    let is_flat = graphic && !settings.dsp.bass.enabled;
    settings.eq_preset_id = is_flat.then(|| "flat".to_owned());
}

/// What a preset stores: the whole EQ setup.
pub fn snapshot_dsp(dsp: &DspConfig) -> PresetDsp {
    PresetDsp {
        eq: EqConfig {
            enabled: true,
            ..dsp.eq.clone()
        },
        bass: dsp.bass,
        loudness_compensation: dsp.loudness_compensation,
    }
}

pub fn find_preset<'a>(settings: &'a Settings, id: &str) -> Option<FoundPreset<'a>> {
    if let Some(built_in) = get_built_in_preset(id) {
        return Some(FoundPreset::BuiltIn(built_in));
    }
    let custom = settings.custom_presets.iter().find(|p| p.id == id);
    custom.map(FoundPreset::Custom)
}

/// Applies a built-in or custom preset and turns the EQ on. Built-ins follow the current band
/// layout. `false` if there is no such preset.
pub fn apply_preset(settings: &mut Settings, memory: &mut EqMemory, id: &str) -> bool {
    let dsp = match find_preset(settings, id) {
        Some(FoundPreset::BuiltIn(preset)) => built_in_preset_dsp(preset, &settings.dsp),
        Some(FoundPreset::Custom(preset)) => preset.dsp.clone(),
        None => return false,
    };
    memory.remember_filters(&dsp.eq.mode);
    settings.dsp.eq = EqConfig {
        enabled: true,
        ..dsp.eq
    };
    settings.dsp.bass = dsp.bass;
    settings.dsp.loudness_compensation = dsp.loudness_compensation;
    settings.eq_preset_id = Some(id.to_owned());
    true
}

/// True when the current setup differs from what the selected custom preset stores.
pub fn is_preset_modified(preset: &EqPreset, dsp: &DspConfig) -> bool {
    let current = snapshot_dsp(dsp);
    let mut stored = preset.dsp.clone();
    stored.eq.enabled = true;
    current != stored
}

fn base36(mut value: u64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit((value % 36) as u32, 36).unwrap_or('0'));
        value /= 36;
        if value == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

pub fn new_preset_id() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut random = Random::from_entropy();
    let suffix: String = (0..5)
        .map(|_| char::from_digit((random.next_f64() * 36.0) as u32, 36).unwrap_or('0'))
        .collect();
    format!("custom-{}-{suffix}", base36(now))
}

/// Adds presets to the custom list and applies the last one, which selects it.
pub fn add_custom_presets(
    settings: &mut Settings,
    memory: &mut EqMemory,
    items: Vec<SharedPreset>,
) {
    let mut last = None;
    for item in items {
        let id = new_preset_id();
        last = Some(id.clone());
        settings.custom_presets.push(EqPreset {
            id,
            name: item.name,
            dsp: item.dsp,
        });
    }
    if let Some(id) = last {
        apply_preset(settings, memory, &id);
    }
}

/// Imports shared preset text and returns how many presets it held. Presets without a name get
/// `fallback_name` (translated by the caller).
pub fn import_presets(
    settings: &mut Settings,
    memory: &mut EqMemory,
    text: &str,
    fallback_name: &str,
) -> Result<usize, PresetParseError> {
    let mut items = parse_presets(text)?;
    for item in &mut items {
        if item.name.is_empty() {
            item.name = fallback_name.to_owned();
        }
    }
    let count = items.len();
    add_custom_presets(settings, memory, items);
    Ok(count)
}

pub fn save_current_as_preset(settings: &mut Settings, memory: &mut EqMemory, name: &str) {
    let item = SharedPreset {
        name: name.to_owned(),
        dsp: snapshot_dsp(&settings.dsp),
    };
    add_custom_presets(settings, memory, vec![item]);
}

pub fn overwrite_preset(settings: &mut Settings, id: &str) {
    let dsp = snapshot_dsp(&settings.dsp);
    if let Some(preset) = settings.custom_presets.iter_mut().find(|p| p.id == id) {
        preset.dsp = dsp;
    }
}

pub fn rename_preset(settings: &mut Settings, id: &str, name: &str) {
    if let Some(preset) = settings.custom_presets.iter_mut().find(|p| p.id == id) {
        preset.name = name.to_owned();
    }
}

/// Removes a custom preset. The sound stays as it is.
pub fn delete_preset(settings: &mut Settings, id: &str) {
    settings.custom_presets.retain(|p| p.id != id);
    if settings.eq_preset_id.as_deref() == Some(id) {
        settings.eq_preset_id = None;
    }
}

/// Uses an imported (AutoEQ) configuration: EQ on, no preset selected.
pub fn apply_imported_eq(settings: &mut Settings, memory: &mut EqMemory, eq: EqConfig) {
    memory.remember_filters(&eq.mode);
    settings.dsp.eq = EqConfig {
        enabled: true,
        ..eq
    };
    settings.eq_preset_id = None;
}

/// Reads an AutoEQ / Equalizer APO profile and applies it. Nothing changes on an error.
pub fn import_auto_eq(
    settings: &mut Settings,
    memory: &mut EqMemory,
    text: &str,
) -> Result<(), AutoEqError> {
    let eq = musify_audio::dsp::parse_autoeq(text)?;
    apply_imported_eq(settings, memory, eq);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use musify_audio::dsp::biquad::Coeffs;

    fn fresh() -> (Settings, EqMemory) {
        (Settings::default(), EqMemory::default())
    }

    fn gains(settings: &Settings) -> Vec<f64> {
        match &settings.dsp.eq.mode {
            EqMode::Graphic { gains_db, .. } => gains_db.clone(),
            EqMode::Parametric { .. } => panic!("graphic expected"),
        }
    }

    fn filters(settings: &Settings) -> Vec<ParametricFilter> {
        match &settings.dsp.eq.mode {
            EqMode::Parametric { filters } => filters.clone(),
            EqMode::Graphic { .. } => panic!("parametric expected"),
        }
    }

    #[test]
    fn applying_a_preset_sets_the_curve_and_turns_the_eq_on() {
        let (mut settings, mut memory) = fresh();
        assert!(apply_preset(&mut settings, &mut memory, "bassBooster"));
        assert_eq!(settings.eq_preset_id.as_deref(), Some("bassBooster"));
        assert_eq!(
            settings.dsp.eq,
            EqConfig {
                enabled: true,
                preamp_db: 0.0,
                auto_headroom: true,
                mode: EqMode::Graphic {
                    bands: GraphicBands::Ten,
                    gains_db: vec![6.0, 5.5, 4.0, 2.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0],
                },
            }
        );
        assert!(!settings.dsp.bass.enabled);
        assert!(!apply_preset(&mut settings, &mut memory, "nothing"));
    }

    #[test]
    fn presets_without_bass_switch_the_enhancer_off_but_keep_its_values() {
        let (mut settings, mut memory) = fresh();
        let mine = BassEnhancerConfig {
            enabled: true,
            boost_db: 9.0,
            frequency_hz: 100.0,
            harmonics: 0.7,
        };
        settings.dsp.bass = mine;
        apply_preset(&mut settings, &mut memory, "rock");
        assert_eq!(
            settings.dsp.bass,
            BassEnhancerConfig {
                enabled: false,
                ..mine
            }
        );
        apply_preset(&mut settings, &mut memory, "deepBass");
        assert_eq!(
            settings.dsp.bass,
            BassEnhancerConfig {
                enabled: true,
                boost_db: 6.0,
                frequency_hz: 80.0,
                harmonics: 0.4,
            }
        );
    }

    #[test]
    fn presets_leave_loudness_compensation_and_the_limiter_alone() {
        let (mut settings, mut memory) = fresh();
        set_loudness_compensation(&mut settings, true);
        set_limiter(&mut settings, true);
        apply_preset(&mut settings, &mut memory, "pop");
        assert!(settings.dsp.loudness_compensation);
        assert!(settings.dsp.limiter);
    }

    #[test]
    fn built_in_presets_use_octave_bands_in_parametric_mode() {
        let (mut settings, mut memory) = fresh();
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        apply_preset(&mut settings, &mut memory, "jazz");
        assert_eq!(EqModeChoice::of(&settings.dsp.eq.mode), EqModeChoice::Ten);
    }

    #[test]
    fn a_custom_preset_stores_the_whole_setup_and_notices_changes() {
        let (mut settings, mut memory) = fresh();
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        update_bass(
            &mut settings,
            BassPatch {
                enabled: Some(true),
                ..BassPatch::default()
            },
        );
        set_loudness_compensation(&mut settings, true);
        save_current_as_preset(&mut settings, &mut memory, "Mine");
        let preset = settings.custom_presets[0].clone();
        assert_eq!(preset.name, "Mine");
        assert_eq!(settings.eq_preset_id.as_deref(), Some(preset.id.as_str()));
        assert_eq!(preset.dsp, snapshot_dsp(&settings.dsp));
        assert!(!is_preset_modified(&preset, &settings.dsp));
        // The A/B comparison only switches the EQ off: that is not a change.
        set_eq_enabled(&mut settings, false);
        assert!(!is_preset_modified(&preset, &settings.dsp));

        apply_preset(&mut settings, &mut memory, "flat");
        assert_eq!(EqModeChoice::of(&settings.dsp.eq.mode), EqModeChoice::Ten);
        apply_preset(&mut settings, &mut memory, &preset.id);
        assert!(settings.dsp.eq.enabled);
        assert_eq!(settings.dsp.eq.mode, preset.dsp.eq.mode);
        assert!(settings.dsp.bass.enabled);
        assert!(settings.dsp.loudness_compensation);

        update_bass(
            &mut settings,
            BassPatch {
                boost_db: Some(1.0),
                ..BassPatch::default()
            },
        );
        assert!(is_preset_modified(&preset, &settings.dsp));
        assert_eq!(settings.eq_preset_id.as_deref(), Some(preset.id.as_str()));
    }

    #[test]
    fn custom_presets_are_updated_renamed_and_deleted() {
        let (mut settings, mut memory) = fresh();
        save_current_as_preset(&mut settings, &mut memory, "Warm");
        let id = settings.custom_presets[0].id.clone();
        set_graphic_gain(&mut settings, 3, 2.5);
        overwrite_preset(&mut settings, &id);
        let preset = settings.custom_presets[0].clone();
        assert!(!is_preset_modified(&preset, &settings.dsp));
        rename_preset(&mut settings, &id, "Cozy");
        assert_eq!(settings.custom_presets[0].name, "Cozy");
        delete_preset(&mut settings, &id);
        assert!(settings.custom_presets.is_empty());
        assert_eq!(settings.eq_preset_id, None);
        assert_eq!(gains(&settings)[3], 2.5, "the sound stays");
    }

    #[test]
    fn preset_ids_are_unique() {
        let id = new_preset_id();
        assert!(id.starts_with("custom-"));
        assert_ne!(id, new_preset_id());
        assert_eq!(base36(0), "0");
        assert_eq!(base36(37), "11");
    }

    #[test]
    fn editing_a_band_leaves_a_built_in_preset() {
        let (mut settings, mut memory) = fresh();
        apply_preset(&mut settings, &mut memory, "flat");
        set_loudness_compensation(&mut settings, true);
        assert_eq!(settings.eq_preset_id.as_deref(), Some("flat"));
        set_graphic_gain(&mut settings, 5, 0.5);
        assert_eq!(gains(&settings)[5], 0.5);
        assert_eq!(settings.eq_preset_id, None);
    }

    #[test]
    fn values_are_clamped_and_rounded() {
        let (mut settings, _) = fresh();
        set_graphic_gain(&mut settings, 0, -30.0);
        set_graphic_gain(&mut settings, 1, 1.26);
        set_graphic_gain(&mut settings, 99, 3.0);
        assert_eq!(gains(&settings)[..2], [-12.0, 1.3]);
        assert_eq!(gains(&settings).len(), 10);
        set_preamp(&mut settings, 25.0);
        assert_eq!(settings.dsp.eq.preamp_db, 20.0);
        set_preamp(&mut settings, f64::NAN);
        assert_eq!(settings.dsp.eq.preamp_db, 20.0);
    }

    #[test]
    fn flat_curves_give_neutral_starter_filters() {
        let filters = filters_from_graphic(GraphicBands::Ten, &[0.0; 10]);
        assert_eq!(filters, default_parametric_filters());
        assert_eq!(filters.len(), 5);
    }

    #[test]
    fn large_31_band_curves_fall_back_to_octave_filters() {
        let gains: Vec<f64> = (0..31)
            .map(|i| if i % 2 == 1 { 3.0 } else { -3.0 })
            .collect();
        let filters = filters_from_graphic(GraphicBands::ThirtyOne, &gains);
        assert!(filters.len() <= MAX_PARAMETRIC_FILTERS);
    }

    #[test]
    fn filters_from_a_graphic_curve_sound_like_it() {
        let (mut settings, mut memory) = fresh();
        set_graphic_gain(&mut settings, 5, 6.0);
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        let filters = filters(&settings);
        assert!(filters.len() <= 10);
        assert!(filters.iter().any(|f| f.freq_hz == 1000.0 && f.enabled));
        let at = |freq: f64| {
            filters
                .iter()
                .map(|f| {
                    Coeffs::design(f.kind, f.freq_hz, f.gain_db, f.q, 48_000.0)
                        .magnitude_db(freq, 48_000.0)
                })
                .sum::<f64>()
        };
        assert!((at(1000.0) - 6.0).abs() < 0.5);
        assert!(at(125.0).abs() < 0.5);
        assert!(at(8000.0).abs() < 0.5);
    }

    #[test]
    fn each_mode_keeps_its_own_values_across_tabs() {
        let (mut settings, mut memory) = fresh();
        let curve = [4.0, 3.0, 2.0, 1.0, 0.0, -1.0, -2.0, -3.0, -4.0, -5.0];
        for (i, &g) in curve.iter().enumerate() {
            set_graphic_gain(&mut settings, i, g);
        }
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::ThirtyOne);
        assert_eq!(gains(&settings).len(), 31);
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Ten);
        assert_eq!(gains(&settings), curve);

        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        update_filter(
            &mut settings,
            2,
            FilterPatch {
                gain_db: Some(4.5),
                ..FilterPatch::default()
            },
        );
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Ten);
        assert_eq!(gains(&settings), curve);
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        assert_eq!(filters(&settings)[2].gain_db, 4.5);
    }

    #[test]
    fn adds_and_removes_up_to_sixteen_filters() {
        let (mut settings, mut memory) = fresh();
        assert_eq!(add_filter(&mut settings, FilterPatch::default()), None);
        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        assert_eq!(add_filter(&mut settings, FilterPatch::default()), Some(5));
        while add_filter(&mut settings, FilterPatch::default()).is_some() {}
        assert_eq!(filters(&settings).len(), MAX_PARAMETRIC_FILTERS);
        remove_filter(&mut settings, 15);
        remove_filter(&mut settings, 99);
        assert_eq!(filters(&settings).len(), 15);
    }

    #[test]
    fn reset_flattens_the_curve_and_names_it_flat() {
        let (mut settings, mut memory) = fresh();
        set_graphic_gain(&mut settings, 6, 12.0);
        set_preamp(&mut settings, -0.5);
        set_auto_headroom(&mut settings, false);
        reset_eq(&mut settings, &mut memory);
        assert_eq!(gains(&settings), [0.0; 10]);
        assert_eq!(settings.dsp.eq.preamp_db, 0.0);
        assert!(settings.dsp.eq.auto_headroom);
        assert!(!settings.dsp.eq.enabled, "reset keeps the power switch");
        assert_eq!(settings.eq_preset_id.as_deref(), Some("flat"));

        set_eq_mode(&mut settings, &mut memory, EqModeChoice::Parametric);
        reset_eq(&mut settings, &mut memory);
        assert_eq!(filters(&settings), default_parametric_filters());
        assert_eq!(settings.eq_preset_id, None);
    }

    #[test]
    fn imports_presets_and_selects_the_last_one() {
        let (mut settings, mut memory) = fresh();
        let text = super::super::presets_io::serialize_preset("", &snapshot_dsp(&settings.dsp));
        assert_eq!(
            import_presets(&mut settings, &mut memory, &text, "Imported"),
            Ok(1)
        );
        assert_eq!(settings.custom_presets[0].name, "Imported");
        assert_eq!(
            settings.eq_preset_id.as_ref(),
            Some(&settings.custom_presets[0].id)
        );
        assert!(import_presets(&mut settings, &mut memory, "hello", "Imported").is_err());
        assert_eq!(settings.custom_presets.len(), 1);
    }

    #[test]
    fn imports_an_auto_eq_profile() {
        let (mut settings, mut memory) = fresh();
        apply_preset(&mut settings, &mut memory, "rock");
        let text = "Preamp: -6.2 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70";
        import_auto_eq(&mut settings, &mut memory, text).unwrap();
        assert!(settings.dsp.eq.enabled);
        assert_eq!(settings.dsp.eq.preamp_db, -6.2);
        assert_eq!(settings.eq_preset_id, None);
        assert_eq!(filters(&settings)[0].kind, FilterKind::LowShelf);
    }
}
