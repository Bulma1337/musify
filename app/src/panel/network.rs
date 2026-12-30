//! Network speakers in the sound panel: the devices found, and looking for them while it is open.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Role, SharedString, Task, Window, div};
use musify_core::i18n::t;
use musify_core::network::{DeviceKind, Protocol};
use musify_ui::*;

use super::audio::{DeviceRow, spin};
use crate::state::AppState as _;

/// How often the open panel looks for devices again.
const RESCAN: Duration = Duration::from_secs(15);

/// Lives as long as the list is drawn; dropping the task ends the scanning.
struct Rescan {
    _task: Task<()>,
}

/// Looks for devices now and again every few seconds.
fn keep_scanning(window: &mut Window, cx: &mut App) {
    window.use_keyed_state("network-scan", cx, |_, cx| {
        cx.services().network.scan();
        Rescan {
            _task: cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor().timer(RESCAN).await;
                    cx.update(|cx| cx.services().network.scan());
                }
            }),
        }
    });
}

fn kind_key(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Tv => "tv",
        DeviceKind::Group => "group",
        DeviceKind::Speaker => "speaker",
    }
}

/// Neutral protocol names, not translated.
fn protocol_label(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Cast => "Cast",
        Protocol::Upnp => "UPnP/DLNA",
    }
}

/// The list of speakers, with a spinner while looking for more.
pub fn network_devices(window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    keep_scanning(window, cx);

    let speakers = cx.player().speakers();
    let scanning = speakers.scanning;
    let active = speakers.active.as_ref().map(|s| s.device.id.as_str());
    let rows: Vec<DeviceRow> = speakers
        .devices
        .iter()
        .enumerate()
        .map(|(i, device)| {
            let kind = kind_key(device.kind);
            // The model name stays out: it is often a brand name.
            let detail = format!(
                "{} · {}",
                t(&format!("output.network.kinds.{kind}")),
                protocol_label(device.protocol),
            );
            let id = device.id.clone();
            DeviceRow::new(
                ("speaker", i),
                if kind == "tv" {
                    Icon::Tv
                } else {
                    Icon::Speaker
                },
                device.name.clone(),
                active == Some(device.id.as_str()),
                move |_, cx| cx.update_player(|player| player.connect_speaker(&id)),
            )
            .detail(Some(SharedString::from(detail)))
            .busy(speakers.connecting.as_deref() == Some(device.id.as_str()))
        })
        .collect();

    let spinner = scanning.then(|| {
        let turn = spin(window, cx);
        icon(Icon::Loader2).size(14.).turn(turn)
    });
    let empty = rows.is_empty().then(|| {
        div()
            .px(u(8.))
            .pt(u(4.))
            .font_px(13.)
            .text_color(theme::subdued())
            .child(t(if scanning {
                "output.network.searching"
            } else {
                "output.network.none"
            }))
    });

    div()
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .px(u(8.))
                .pb(u(4.))
                .type_sm()
                .bold()
                .text_color(theme::subdued())
                .child(t("output.network.title"))
                .children(spinner),
        )
        .child(
            div()
                .id("network-devices")
                .role(Role::RadioGroup)
                .aria_label(t("output.network.title"))
                .flex()
                .flex_col()
                .children(rows),
        )
        .children(empty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_described_by_kind_and_protocol() {
        assert_eq!(kind_key(DeviceKind::Tv), "tv");
        assert_eq!(kind_key(DeviceKind::Group), "group");
        assert_eq!(kind_key(DeviceKind::Speaker), "speaker");
        assert_eq!(protocol_label(Protocol::Cast), "Cast");
        assert_eq!(protocol_label(Protocol::Upnp), "UPnP/DLNA");
    }
}
