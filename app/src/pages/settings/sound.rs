//! The sections "Audio quality" and "Playback".

use gpui::prelude::*;
use gpui::{App, SharedString, div};
use musify_audio::api::{LoudnessTarget, NormalizationMode};
use musify_core::i18n::{t, t_with};
use musify_core::settings::{QualityPreset, Settings};
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::{AppState as _, Route};

/// Choices for "continue where you left off", in minutes (0 = off).
const RESUME_WINDOWS: [u32; 4] = [0, 5, 10, 30];

const NORMALIZATION_MODES: [NormalizationMode; 4] = [
    NormalizationMode::Off,
    NormalizationMode::Track,
    NormalizationMode::Album,
    NormalizationMode::Auto,
];

const TARGETS: [LoudnessTarget; 3] = [
    LoudnessTarget::Loud,
    LoudnessTarget::Normal,
    LoudnessTarget::Quiet,
];

fn quality_name(preset: QualityPreset) -> &'static str {
    match preset {
        QualityPreset::Original => "original",
        QualityPreset::High => "high",
        QualityPreset::Normal => "normal",
        QualityPreset::Low => "low",
    }
}

fn mode_name(mode: NormalizationMode) -> &'static str {
    match mode {
        NormalizationMode::Off => "off",
        NormalizationMode::Track => "track",
        NormalizationMode::Album => "album",
        NormalizationMode::Auto => "auto",
    }
}

fn target_name(target: LoudnessTarget) -> &'static str {
    match target {
        LoudnessTarget::Loud => "loud",
        LoudnessTarget::Normal => "normal",
        LoudnessTarget::Quiet => "quiet",
    }
}

/// A switch of the page that changes one setting.
fn switch(
    id: &'static str,
    label: &str,
    on: bool,
    change: impl Fn(&mut Settings, bool) + 'static,
) -> Switch {
    Switch::new(id, t(label), on)
        .on_change(move |on, _, cx| cx.update_settings(|settings| change(settings, on)))
}

/// One of the two quality choices.
fn quality_row(
    id: &'static str,
    title: &str,
    chosen: QualityPreset,
    change: impl Fn(&mut Settings, QualityPreset) + 'static,
) -> SettingRow {
    let choices = QualityPreset::ALL
        .iter()
        .map(|&preset| {
            let key = format!("settings.quality.options.{}", quality_name(preset));
            Choice::new(preset, t(&key))
        })
        .collect();
    let control = Segmented::new(id, t(title), chosen, choices)
        .on_change(move |&preset, _, cx| cx.update_settings(|s| change(s, preset)));
    let hint = format!("settings.quality.hints.{}", quality_name(chosen));
    SettingRow::new(t(title), control)
        .stacked()
        .description(t(&hint))
}

pub(super) fn quality(cx: &App) -> SettingsSection {
    let settings = cx.settings();
    SettingsSection::new(t("settings.quality.title"))
        .description(t("settings.quality.description"))
        .row(quality_row(
            "streaming-quality",
            "settings.quality.streaming",
            settings.streaming_quality,
            |s, preset| s.streaming_quality = preset,
        ))
        .row(quality_row(
            "download-quality",
            "settings.quality.downloads",
            settings.download_quality,
            |s, preset| s.download_quality = preset,
        ))
}

pub(super) fn playback(cx: &App) -> SettingsSection {
    let section = SettingsSection::new(t("settings.playback.title"))
        .description(t("settings.playback.description"));
    let section = transitions(section, cx.settings());
    let section = loudness(section, cx.settings());
    stereo(section, cx.settings())
}

/// Crossfade, resuming, the queue and gapless playback.
fn transitions(section: SettingsSection, settings: &Settings) -> SettingsSection {
    let seconds = (settings.crossfade.duration_ms as f32 / 1000.).round();
    let off = seconds == 0.;
    let crossfade = RangeSlider::new(
        "crossfade",
        t("settings.playback.crossfade"),
        seconds,
        0.0..=12.,
        1.,
        |v| {
            if v == 0. {
                t("settings.off").into()
            } else {
                SharedString::from(format!("{v} s"))
            }
        },
    )
    .default_value(0.)
    .on_change(|v, _, cx| {
        cx.update_settings(|s| s.crossfade.duration_ms = (v * 1000.).round() as u32);
    });
    let skip = switch(
        "skip-same-album",
        "settings.playback.skipSameAlbum",
        settings.crossfade.skip_same_album,
        |s, on| s.crossfade.skip_same_album = on,
    )
    .disabled(off);

    let resume_choices = RESUME_WINDOWS
        .iter()
        .map(|&minutes| {
            let label = if minutes == 0 {
                t("settings.off")
            } else {
                t_with(
                    "settings.playback.resumeMinutes",
                    &[("count", minutes.into())],
                )
            };
            Choice::new(minutes, label)
        })
        .collect();
    let resume = Segmented::new(
        "resume",
        t("settings.playback.resume"),
        settings.resume_window_min,
        resume_choices,
    )
    .on_change(|&minutes, _, cx| cx.update_settings(|s| s.resume_window_min = minutes));
    let sync = switch(
        "sync-queue",
        "settings.playback.syncQueue",
        settings.sync_play_queue,
        |s, on| s.sync_play_queue = on,
    );
    let gapless = div()
        .type_sm()
        .bold()
        .text_color(theme::subdued())
        .child(t("settings.alwaysOn"));

    section
        .row(
            SettingRow::new(t("settings.playback.crossfade"), crossfade)
                .stacked()
                .description(t("settings.playback.crossfadeHint")),
        )
        .row(
            SettingRow::new(t("settings.playback.skipSameAlbum"), skip)
                .description(t("settings.playback.skipSameAlbumHint"))
                .disabled_reason(off.then(|| t("settings.playback.needsCrossfade"))),
        )
        .row(
            SettingRow::new(t("settings.playback.resume"), resume)
                .stacked()
                .description(t("settings.playback.resumeHint")),
        )
        .row(
            SettingRow::new(t("settings.playback.syncQueue"), sync)
                .description(t("settings.playback.syncQueueHint")),
        )
        .row(
            SettingRow::new(t("settings.playback.gapless"), gapless)
                .description(t("settings.playback.gaplessHint")),
        )
}

/// Volume leveling.
fn loudness(section: SettingsSection, settings: &Settings) -> SettingsSection {
    let normalization = settings.normalization;
    let off = normalization.mode == NormalizationMode::Off;
    let reason = || off.then(|| t("settings.playback.needsNormalization"));

    let modes = NORMALIZATION_MODES
        .iter()
        .map(|&mode| {
            let key = format!("settings.playback.normalizationModes.{}", mode_name(mode));
            Choice::new(mode, t(&key))
        })
        .collect();
    let mode = Segmented::new(
        "normalization",
        t("settings.playback.normalization"),
        normalization.mode,
        modes,
    )
    .on_change(|&mode, _, cx| cx.update_settings(|s| s.normalization.mode = mode));
    let targets = TARGETS
        .iter()
        .map(|&target| {
            let key = format!("settings.playback.targets.{}", target_name(target));
            Choice::new(target, t(&key))
        })
        .collect();
    let target = Segmented::new(
        "target",
        t("settings.playback.target"),
        normalization.target,
        targets,
    )
    .disabled(off)
    .on_change(|&target, _, cx| cx.update_settings(|s| s.normalization.target = target));
    let clipping = switch(
        "prevent-clipping",
        "settings.playback.preventClipping",
        normalization.prevent_clipping,
        |s, on| s.normalization.prevent_clipping = on,
    )
    .disabled(off);
    let analyze = switch(
        "analyze-untagged",
        "settings.playback.analyzeUntagged",
        normalization.analyze_untagged,
        |s, on| s.normalization.analyze_untagged = on,
    )
    .disabled(off);
    let hint = format!(
        "settings.playback.normalizationHints.{}",
        mode_name(normalization.mode)
    );

    section
        .row(
            SettingRow::new(t("settings.playback.normalization"), mode)
                .stacked()
                .description(t(&hint)),
        )
        .row(
            SettingRow::new(t("settings.playback.target"), target)
                .stacked()
                .description(t("settings.playback.targetHint"))
                .disabled_reason(reason()),
        )
        .row(
            SettingRow::new(t("settings.playback.preventClipping"), clipping)
                .description(t("settings.playback.preventClippingHint"))
                .disabled_reason(reason()),
        )
        .row(
            SettingRow::new(t("settings.playback.analyzeUntagged"), analyze)
                .description(t("settings.playback.analyzeUntaggedHint"))
                .disabled_reason(reason()),
        )
}

/// The key of the balance readout and the percentage in it (`value` is -100…100).
fn balance_parts(value: f32) -> (&'static str, u32) {
    let percent = value.abs().round() as u32;
    let key = if percent == 0 {
        "settings.playback.center"
    } else if value < 0. {
        "settings.playback.left"
    } else {
        "settings.playback.right"
    };
    (key, percent)
}

/// Mono, balance, width and the way to the equalizer.
fn stereo(section: SettingsSection, settings: &Settings) -> SettingsSection {
    let stereo = settings.dsp.stereo;
    let mono = switch("mono", "settings.playback.mono", stereo.mono, |s, on| {
        s.dsp.stereo.mono = on;
    });
    let balance = RangeSlider::new(
        "balance",
        t("settings.playback.balance"),
        (stereo.balance * 100.).round() as f32,
        -100.0..=100.,
        1.,
        |v| {
            let (key, percent) = balance_parts(v);
            t_with(key, &[("percent", percent.into())]).into()
        },
    )
    .default_value(0.)
    .on_change(|v, _, cx| {
        cx.update_settings(|s| s.dsp.stereo.balance = f64::from(v) / 100.);
    });
    let width = RangeSlider::new(
        "width",
        t("settings.playback.width"),
        (stereo.width * 100.).round() as f32,
        0.0..=200.,
        5.,
        |v| SharedString::from(format!("{v} %")),
    )
    .default_value(100.)
    .disabled(stereo.mono)
    .on_change(|v, _, cx| {
        cx.update_settings(|s| s.dsp.stereo.width = f64::from(v) / 100.);
    });
    let equalizer = Button::new("open-equalizer", t("settings.playback.openEqualizer"))
        .secondary()
        .size(ButtonSize::Sm)
        .icon(icon(Icon::SlidersHorizontal).size(16.))
        .on_click(|_, _, cx| cx.navigate(Route::Equalizer));

    section
        .row(
            SettingRow::new(t("settings.playback.mono"), mono)
                .description(t("settings.playback.monoHint")),
        )
        .row(
            SettingRow::new(t("settings.playback.balance"), balance)
                .stacked()
                .description(t("settings.playback.balanceHint")),
        )
        .row(
            SettingRow::new(t("settings.playback.width"), width)
                .stacked()
                .description(t("settings.playback.widthHint"))
                .disabled_reason(stereo.mono.then(|| t("settings.playback.needsStereo"))),
        )
        .row(
            SettingRow::new(t("settings.playback.equalizer"), equalizer)
                .description(t("settings.playback.equalizerHint")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_balance_names_its_side() {
        assert_eq!(balance_parts(0.), ("settings.playback.center", 0));
        assert_eq!(balance_parts(-30.), ("settings.playback.left", 30));
        assert_eq!(balance_parts(100.), ("settings.playback.right", 100));
    }
}
