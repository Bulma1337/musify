//! The settings: saved and put into effect as they change.

use std::sync::OnceLock;

use gpui::App;
use musify_audio::api::EngineCommand;
use musify_core::player::Player;
use musify_core::settings::{Settings, save_language};
use musify_core::{i18n, io};
use musify_ui::theme;

use super::{AppState as _, Models, player};

const GIGABYTE: u64 = 1 << 30;

pub struct SettingsModel {
    settings: Settings,
    language: Option<String>,
}

impl SettingsModel {
    pub(super) fn new(settings: Settings, language: Option<String>) -> Self {
        Self { settings, language }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn language(&self) -> Option<&str> {
        self.language.as_deref()
    }
}

pub(super) fn cache_bytes(settings: &Settings) -> u64 {
    u64::from(settings.cache_limit_gb) * GIGABYTE
}

pub(super) fn update<R>(cx: &mut App, change: impl FnOnce(&mut Settings) -> R) -> R {
    let models = cx.global::<Models>().clone();
    let (result, old) = models.settings.update(cx, |model, cx| {
        let old = model.settings.clone();
        let result = change(&mut model.settings);
        if model.settings == old {
            return (result, None);
        }
        model.settings.save(&models.services.persist);
        cx.notify();
        (result, Some(old))
    });
    if let Some(old) = old {
        apply(Some(&old), cx);
    }
    result
}

/// Puts all settings into effect, at the start.
pub(super) fn apply_all(cx: &mut App) {
    apply(None, cx);
}

/// Puts what is different from `old` into effect.
fn apply(old: Option<&Settings>, cx: &mut App) {
    let new = cx.settings().clone();
    let services = cx.services().clone();
    let engine = &services.engine;
    macro_rules! changed {
        ($field:ident) => {
            old.is_none_or(|old| old.$field != new.$field)
        };
    }
    player::apply_settings(&new);
    if changed!(normalization) {
        let config = new.normalization;
        engine.send(EngineCommand::SetNormalization { config });
    }
    if changed!(crossfade) {
        let config = new.crossfade;
        engine.send(EngineCommand::SetCrossfade { config });
    }
    if changed!(dsp) {
        let config = new.dsp.clone();
        engine.send(EngineCommand::SetDsp { config });
    }
    if changed!(output) {
        let config = new.output.clone();
        engine.send(EngineCommand::SetOutput { config });
    }
    if changed!(cache_limit_gb) {
        let (engine, bytes) = (engine.clone(), cache_bytes(&new));
        // Deletes files.
        io::run(move || engine.set_cache_limit(bytes));
    }
    if changed!(download_quality) {
        services
            .downloads
            .set_download_quality(new.download_quality);
    }
    if changed!(online_lyrics) && old.is_some() {
        update_lyrics_source(cx);
    }
    if changed!(accent) && old.is_some() {
        theme::set_accent(&new.accent, cx);
    }
    if changed!(network_speakers) {
        let enabled = new.network_speakers;
        if !enabled {
            // Playback comes back to this computer before the network is cut.
            cx.update_player(Player::disconnect_speaker);
        }
        let network = services.network.clone();
        // One after the other: "off" waits for the speaker to stop.
        static SWITCH: OnceLock<io::Ordered> = OnceLock::new();
        SWITCH
            .get_or_init(|| io::Ordered::new("speakers"))
            .run(move || network.set_enabled(enabled));
    }
}

/// Which server finished downloads get their lyrics from.
pub(super) fn update_lyrics_source(cx: &mut App) {
    let online = cx.settings().online_lyrics;
    let source = cx.provider().filter(|p| !p.is_offline());
    let downloads = cx.services().downloads.clone();
    downloads.set_lyrics_source(source.map(|provider| (provider, online)));
}

pub(super) fn set_language(cx: &mut App, language: Option<&str>) {
    let models = cx.global::<Models>().clone();
    models.settings.update(cx, |model, cx| {
        model.language = language.map(str::to_owned);
        cx.notify();
    });
    save_language(&models.services.persist, language);
    i18n::set_language(language.unwrap_or_else(|| i18n::detect()));
    cx.refresh_windows();
}
