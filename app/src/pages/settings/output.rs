//! The section "Output": the device, exclusive mode and speakers on the network.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use gpui::prelude::*;
use gpui::{App, Window, div};
use musify_audio::api::DeviceInfo;
use musify_core::i18n::t;
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::{AppState as _, data};

/// Width of the device box: at least `min-w-48`.
const MIN_SELECT: f32 = 192.;

/// The device that plays: the saved one, or the system's default.
fn selected<'a>(devices: &'a [DeviceInfo], saved: Option<&str>) -> Option<&'a DeviceInfo> {
    devices.iter().find(|device| match saved {
        Some(id) => device.id == id,
        None => device.is_default,
    })
}

/// The turn of the refresh arrow while the devices are being listed.
fn spin(loading: bool, window: &mut Window, cx: &App) -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    if !loading || cx.reduce_motion() {
        return 0.;
    }
    window.request_animation_frame();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_secs_f32()
        .fract()
}

fn device_item(id: Option<String>, name: String, saved: Option<&str>, cx: &App) -> MenuItem {
    MenuItem::new(name)
        .checked(id.as_deref() == saved, cx)
        .on_select(move |_, cx| {
            let id = id.clone();
            cx.update_settings(|s| s.output.device_id = id);
        })
}

/// The choice of the device with its refresh button. `column` is the width of the section.
fn device_picker(column: f32, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let query = data::output_devices(cx);
    let loading = query.loading;
    let loaded = query.data.is_some();
    let devices: Arc<Vec<DeviceInfo>> = query.data.unwrap_or_default();
    let saved = cx.settings().output.device_id.clone();

    let system = t("devices.systemDefault");
    let unavailable = t("settings.output.unavailable");
    // A saved device that is gone keeps an entry of its own.
    let missing = saved
        .clone()
        .filter(|id| loaded && !devices.iter().any(|device| device.id == *id));
    let chosen = match &saved {
        None => system.clone(),
        Some(id) => match devices.iter().find(|device| device.id == *id) {
            Some(device) => device.name.clone(),
            None if loaded => unavailable.clone(),
            None => "…".to_owned(),
        },
    };

    // As wide as the longest name, like a native choice box, within the row's 60 %.
    let longest = devices
        .iter()
        .map(|device| device.name.as_str())
        .chain([system.as_str()])
        .map(|name| text_px(name, 14., window))
        .fold(0., f32::max);
    let room = ((column - 48.) * 0.6 - 40.).max(120.);
    // Padding, chevron and the space between them.
    let width = (longest + 52.).max(MIN_SELECT).min(room);

    let menu = move |cx: &App| {
        let saved = saved.as_deref();
        let menu = Menu::new()
            .item(device_item(None, system.clone(), saved, cx))
            .items(devices.iter().map(|device| {
                device_item(Some(device.id.clone()), device.name.clone(), saved, cx)
            }));
        match &missing {
            Some(id) => menu.item(device_item(
                Some(id.clone()),
                unavailable.clone(),
                saved,
                cx,
            )),
            None => menu,
        }
    };
    let turn = spin(loading, window, cx);
    let refresh = IconButton::new("refresh-devices", Icon::RefreshCw, t("output.refresh"))
        .icon(move |arrow| arrow.size(16.).turn(turn))
        .disabled(loading)
        .on_click(|_, _, cx| cx.invalidate("devices"));

    div()
        .flex()
        .items_center()
        .gap(u(8.))
        .child(
            select("output-device", t("settings.output.device"), chosen, menu)
                .outlined()
                .w(u(width)),
        )
        .child(refresh)
}

pub(super) fn section(column: f32, window: &mut Window, cx: &mut App) -> SettingsSection {
    let picker = device_picker(column, window, cx);
    let devices = data::output_devices(cx).data.unwrap_or_default();
    let settings = cx.settings();
    let unsupported = selected(&devices, settings.output.device_id.as_deref())
        .is_some_and(|device| !device.supports_exclusive);

    let exclusive = Switch::new(
        "exclusive",
        t("settings.output.exclusive"),
        settings.output.exclusive,
    )
    .disabled(unsupported)
    .on_change(|on, _, cx| cx.update_settings(|s| s.output.exclusive = on));
    let network = Switch::new(
        "network-speakers",
        t("settings.output.networkSpeakers"),
        settings.network_speakers,
    )
    .on_change(|on, _, cx| cx.update_settings(|s| s.network_speakers = on));

    SettingsSection::new(t("settings.output.title"))
        .description(t("settings.output.description"))
        .row(
            SettingRow::new(t("settings.output.device"), picker)
                .description(t("settings.output.deviceHint")),
        )
        .row(
            SettingRow::new(t("settings.output.exclusive"), exclusive).description(t(
                if unsupported {
                    "output.exclusiveUnsupported"
                } else {
                    "settings.output.exclusiveHint"
                },
            )),
        )
        .row(
            SettingRow::new(t("settings.output.networkSpeakers"), network)
                .description(t("settings.output.networkSpeakersHint")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_saved_device_the_default_one_plays() {
        let device = |id: &str, is_default| DeviceInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            is_default,
            default_sample_rate: 48_000,
            max_channels: 2,
            supports_exclusive: true,
            exclusive_caps: None,
        };
        let devices = [device("a", false), device("b", true)];
        assert_eq!(selected(&devices, None).map(|d| d.id.as_str()), Some("b"));
        assert_eq!(
            selected(&devices, Some("a")).map(|d| d.id.as_str()),
            Some("a")
        );
        assert!(selected(&devices, Some("gone")).is_none());
    }
}
