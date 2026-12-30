//! The sound panel: format of the playing track, quick sound settings, output device and
//! exclusive mode.

use std::sync::OnceLock;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, ElementId, Role, SharedString, Stateful, Toggled, Window, div,
};
use musify_audio::api::{DeviceInfo, NormalizationMode};
use musify_core::equalizer::actions::{BassPatch, apply_preset, set_eq_enabled, update_bass};
use musify_core::equalizer::presets::{BUILT_IN_PRESETS, is_built_in_preset_id};
use musify_core::i18n::format::format_decimal;
use musify_core::i18n::{t, t_with};
use musify_core::player::Player;
use musify_core::quality::{is_lossless, quality_label};
use musify_core::signal_path::{exclusive_summary, format_output_format, format_sample_rate};
use musify_ui::*;

use super::network::network_devices;
use super::panel_header;
use crate::media::Act;
use crate::state::actions::change_equalizer;
use crate::state::{self, AppState as _, Route, data};

pub struct AudioPanel {
    scroll: Scroll,
}

impl AudioPanel {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        // Devices are plugged in and out while the panel is closed.
        cx.invalidate("devices");
        Self {
            scroll: Scroll::new(),
        }
    }
}

impl Render for AudioPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = data::output_devices(cx);
        let loading = query.loading;
        let devices: &[DeviceInfo] = query.data.as_deref().map_or(&[], Vec::as_slice);

        let output = cx.settings().output.clone();
        let networked = cx.settings().network_speakers;
        let on_speaker = cx.player().speakers().active.is_some();
        let selected = selected_device(devices, output.device_id.as_deref());
        let missing = is_missing(devices, output.device_id.as_deref());
        let unsupported = selected.is_some_and(|device| !device.supports_exclusive);

        let turn = if loading { spin(window, cx) } else { 0. };
        let refresh = IconButton::new("audio-refresh", Icon::RefreshCw, t("output.refresh"))
            .content(move |scale| icon(Icon::RefreshCw).size(16.).turn(turn).scale(scale))
            .disabled(loading)
            .on_click(move |_, _, cx| {
                cx.invalidate("devices");
                if networked {
                    cx.services().network.scan();
                }
            });

        let decimal = decimal_separator();
        let default_name = devices
            .iter()
            .find(|device| device.is_default)
            .map(|device| SharedString::from(device.name.clone()));
        let system = DeviceRow::new(
            "device-default",
            Icon::Speaker,
            t("devices.systemDefault"),
            !on_speaker && output.device_id.is_none(),
            |_, cx| choose(None, cx),
        )
        .detail(default_name);
        let rows = devices.iter().enumerate().map(|(i, device)| {
            let id = device.id.clone();
            let chosen = !on_speaker && output.device_id.as_deref() == Some(id.as_str());
            DeviceRow::new(
                ("device", i),
                Icon::Speaker,
                device.name.clone(),
                chosen,
                move |_, cx| choose(Some(id.clone()), cx),
            )
            .detail(Some(device_detail(device, decimal).into()))
            .default_badge(device.is_default)
        });
        let hint = |text: String| div().px(u(8.)).pt(u(8.)).font_px(13.).child(text);

        let list_name = t(if networked {
            "output.network.thisComputer"
        } else {
            "output.devices"
        });
        let devices_section = div()
            .child(div().px(u(8.)).pb(u(4.)).bold().child(t("output.devices")))
            .when(networked, |this| {
                this.child(
                    div()
                        .px(u(8.))
                        .pb(u(4.))
                        .type_sm()
                        .bold()
                        .text_color(theme::subdued())
                        .child(t("output.network.thisComputer")),
                )
            })
            .child(
                div()
                    .id("audio-devices")
                    .role(Role::RadioGroup)
                    .aria_label(list_name)
                    .flex()
                    .flex_col()
                    .child(system)
                    .children(rows),
            )
            .when(missing, |this| {
                this.child(hint(t("output.deviceMissing")).text_color(theme::warning()))
            })
            .when(devices.is_empty() && !loading, |this| {
                this.child(hint(t("output.noDevices")).text_color(theme::subdued()))
            });

        let status = audio_status(cx);
        let sound = quick_sound(window, cx);
        let speakers = networked.then(|| network_devices(window, cx));
        let exclusive = exclusive_card(output.exclusive, unsupported);

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(panel_header(
                t("output.panelTitle"),
                Some(refresh.into_any_element()),
            ))
            .child(
                div().flex_1().min_h_0().child(
                    scroll_area("audio", &self.scroll)
                        .flex()
                        .flex_col()
                        .gap(u(16.))
                        .px(u(16.))
                        .pb(u(16.))
                        .children(status)
                        .when(on_speaker, |this| {
                            this.child(
                                div()
                                    .px(u(8.))
                                    .font_px(13.)
                                    .text_color(theme::subdued())
                                    .child(t("output.network.soundHint")),
                            )
                        })
                        .child(sound)
                        .child(devices_section)
                        .children(speakers)
                        .child(exclusive),
                ),
            )
    }
}

/// Picking an output of this computer also ends playing on a speaker.
fn choose(device_id: Option<String>, cx: &mut App) {
    if cx.player().speakers().active.is_some() {
        cx.update_player(Player::disconnect_speaker);
    }
    cx.update_settings(|settings| settings.output.device_id = device_id);
}

/// The saved device, or the system's default without a saved one.
fn selected_device<'a>(devices: &'a [DeviceInfo], saved: Option<&str>) -> Option<&'a DeviceInfo> {
    devices.iter().find(|device| match saved {
        Some(id) => device.id == id,
        None => device.is_default,
    })
}

/// The saved device is not plugged in. Says nothing while no device is known at all.
fn is_missing(devices: &[DeviceInfo], saved: Option<&str>) -> bool {
    saved.is_some() && !devices.is_empty() && selected_device(devices, saved).is_none()
}

fn decimal_separator() -> char {
    format_decimal(1.5, 1, 1)
        .chars()
        .find(|c| !c.is_numeric())
        .unwrap_or('.')
}

/// "48 kHz · 2 ch · Exclusive up to 24 bit / 192 kHz"
fn device_detail(device: &DeviceInfo, decimal: char) -> String {
    let rate = format_sample_rate(device.default_sample_rate, decimal);
    let mut detail = format!("{rate} · {} ch", device.max_channels);
    if let Some(best) = exclusive_summary(device.exclusive_caps.as_ref()) {
        let rate = format_sample_rate(best.max_rate, decimal);
        let text = t_with(
            "output.exclusiveUpTo",
            &[("bits", best.bits.into()), ("rate", rate.into())],
        );
        detail = format!("{detail} · {text}");
    }
    detail
}

/// Turns of a spinning icon, one per second; asks for the next frame.
pub(super) fn spin(window: &mut Window, cx: &App) -> f32 {
    static START: OnceLock<Instant> = OnceLock::new();
    if cx.reduce_motion() {
        return 0.;
    }
    window.request_animation_frame();
    START
        .get_or_init(Instant::now)
        .elapsed()
        .as_secs_f32()
        .fract()
}

/// The playing track's format, large, and where it goes.
fn audio_status(cx: &App) -> Option<Div> {
    let player = cx.player();
    let format = &player.track()?.format;
    let label = quality_label(format)?;
    let lossless = is_lossless(format);
    let mut details = t(if lossless {
        "output.lossless"
    } else {
        "output.lossy"
    });
    if let Some(rate) = format.bit_rate.filter(|rate| *rate > 0.) {
        details = format!("{details} · {rate} kbit/s");
    }
    let output = player.output_format();
    let speaker = player
        .speakers()
        .active
        .as_ref()
        .map(|session| session.device.name.clone());
    let accent = cx.accent();

    let badge = output.filter(|output| output.exclusive).map(|output| {
        let pill = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(u(6.))
            .px(u(10.))
            .py(u(2.))
            .rounded_full()
            .type_xs();
        if output.bit_perfect {
            pill.child(accent.layer(1., 999.))
                .text_color(accent.on)
                .bold()
                .child(icon(Icon::AudioWaveform).size(12.))
                .child(t("output.bitPerfect"))
        } else {
            pill.bg(theme::highlight())
                .text_color(theme::subdued())
                .child(t("output.notBitPerfect"))
        }
    });
    let line = || div().mt(u(4.)).type_xs();
    let target = match speaker {
        Some(name) => Some(
            line()
                .bold()
                .text_color(accent.base)
                .child(t_with("output.network.playingOn", &[("name", name.into())])),
        ),
        None => output.map(|output| {
            let text = format_output_format(
                output,
                &t("output.exclusive"),
                &t("output.shared"),
                decimal_separator(),
            );
            line()
                .text_color(theme::subdued())
                .child(t_with("output.playsOn", &[("output", text.into())]))
        }),
    };
    let fallback = output
        .and_then(|output| output.exclusive_fallback.as_ref())
        .map(|reason| {
            line().text_color(theme::warning()).child(t_with(
                "output.exclusiveFailed",
                &[("reason", reason.into())],
            ))
        });

    Some(
        div()
            .flex()
            .flex_col()
            .gap(u(4.))
            .p(u(16.))
            .rounded(u(8.))
            .bg(theme::elevated())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(u(8.))
                    .child(
                        div()
                            .type_xs()
                            .bold()
                            .text_color(theme::subdued())
                            .child(t("output.format")),
                    )
                    .children(badge),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .type_2xl()
                    .extrabold()
                    .tight()
                    .when(lossless, |this| {
                        this.child(
                            div()
                                .flex_none()
                                .size(u(10.))
                                .rounded_full()
                                .bg(accent.fill()),
                        )
                    })
                    .child(label),
            )
            .child(div().type_sm().text_color(theme::subdued()).child(details))
            .children(target)
            .children(fallback),
    )
}

/// A title with its switch.
fn toggle_row(
    id: &'static str,
    title: String,
    on: bool,
    change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(12.))
        .child(div().min_w_0().type_sm().bold().child(title.clone()))
        .child(Switch::new(id, title, on).on_change(change))
}

fn heading(text: String) -> Div {
    div().type_sm().bold().child(text)
}

/// The preset the box shows as chosen; `None` for an own curve.
fn chosen_preset(cx: &App) -> Option<(String, String)> {
    let settings = cx.settings();
    let id = settings.eq_preset_id.as_deref()?;
    let name = if is_built_in_preset_id(id) {
        t(&format!("equalizer.presetNames.{id}"))
    } else {
        let custom = settings.custom_presets.iter().find(|p| p.id == id)?;
        custom.name.clone()
    };
    Some((id.to_owned(), name))
}

fn preset_item(id: String, name: String, checked: bool, cx: &App) -> MenuItem {
    MenuItem::new(name)
        .checked(checked, cx)
        .on_select(move |_, cx| {
            change_equalizer(cx, |settings, memory| {
                apply_preset(settings, memory, &id);
            });
        })
}

fn preset_menu(cx: &App) -> Menu {
    let chosen = chosen_preset(cx).map(|(id, _)| id);
    let is_chosen = |id: &str| chosen.as_deref() == Some(id);
    let mut menu = Menu::new();
    if chosen.is_none() {
        menu = menu.item(MenuItem::new(t("output.ownSetting")).checked(true, cx));
    }
    menu = menu.label(t("output.builtInPresets"));
    for preset in &BUILT_IN_PRESETS {
        let name = t(&format!("equalizer.presetNames.{}", preset.id));
        menu = menu.item(preset_item(
            preset.id.to_owned(),
            name,
            is_chosen(preset.id),
            cx,
        ));
    }
    let custom = &cx.settings().custom_presets;
    if !custom.is_empty() {
        menu = menu.label(t("output.myPresets"));
        for preset in custom {
            menu = menu.item(preset_item(
                preset.id.clone(),
                preset.name.clone(),
                is_chosen(&preset.id),
                cx,
            ));
        }
    }
    menu
}

fn page_button(
    id: &'static str,
    label: String,
    route: Route,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let state = Interaction::new(id, window, cx);
    state
        .track(div().id(id))
        .role(Role::Link)
        .relative()
        .type_sm()
        .bold()
        .text_color(theme::subdued())
        .cursor_pointer()
        .hover(|style| style.text_color(theme::text()).underline())
        .children(state.ring(4., cx))
        .child(label)
        .on_click(move |_, _, cx| cx.navigate(route.clone()))
}

/// The sound settings people change most, right next to the format.
fn quick_sound(window: &mut Window, cx: &mut App) -> Div {
    let settings = cx.settings();
    let eq_on = settings.dsp.eq.enabled;
    let bass_on = settings.dsp.bass.enabled;
    let mode = settings.normalization.mode;
    let seconds = (f64::from(settings.crossfade.duration_ms) / 1000.).round() as f32;
    let preset = chosen_preset(cx).map_or_else(|| t("output.ownSetting"), |(_, name)| name);

    let equalizer = div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(toggle_row(
            "audio-eq",
            t("output.stages.equalizer"),
            eq_on,
            |on, _, cx| change_equalizer(cx, |settings, _| set_eq_enabled(settings, on)),
        ))
        .child(select("audio-preset", t("output.eqPreset"), preset, preset_menu).h(u(36.)));

    let bass = toggle_row(
        "audio-bass",
        t("output.stages.bass"),
        bass_on,
        |on, _, cx| {
            let patch = BassPatch {
                enabled: Some(on),
                boost_db: None,
                frequency_hz: None,
                harmonics: None,
            };
            change_equalizer(cx, |settings, _| update_bass(settings, patch));
        },
    );

    let modes = [
        (NormalizationMode::Off, "off"),
        (NormalizationMode::Track, "track"),
        (NormalizationMode::Album, "album"),
        (NormalizationMode::Auto, "auto"),
    ];
    let choices = modes
        .into_iter()
        .map(|(value, key)| {
            let label = t(&format!("settings.playback.normalizationModes.{key}"));
            Choice::new(value, label)
        })
        .collect();
    let normalization = div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(heading(t("settings.playback.normalization")))
        .child(
            Segmented::new(
                "audio-normalization",
                t("settings.playback.normalization"),
                mode,
                choices,
            )
            .on_change(|mode, _, cx| {
                let mode = *mode;
                cx.update_settings(|settings| settings.normalization.mode = mode);
            }),
        );

    let off = SharedString::from(t("output.off"));
    let crossfade = div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(heading(t("settings.playback.crossfade")))
        .child(
            RangeSlider::new(
                "audio-crossfade",
                t("settings.playback.crossfade"),
                seconds,
                0.0..=12.0,
                1.,
                move |value| {
                    if value == 0. {
                        off.clone()
                    } else {
                        format!("{value} s").into()
                    }
                },
            )
            .default_value(0.)
            .on_change(|value, _, cx| {
                let ms = (value * 1000.).round() as u32;
                cx.update_settings(|settings| settings.crossfade.duration_ms = ms);
            }),
        );

    let links = div()
        .flex()
        .flex_wrap()
        .gap_x(u(16.))
        .gap_y(u(4.))
        .child(page_button(
            "audio-open-eq",
            t("output.openEqualizer"),
            Route::Equalizer,
            window,
            cx,
        ))
        .child(page_button(
            "audio-open-settings",
            t("output.allSettings"),
            Route::Settings,
            window,
            cx,
        ));

    div()
        .flex()
        .flex_col()
        .gap(u(16.))
        .p(u(16.))
        .rounded(u(8.))
        .bg(theme::elevated())
        .child(div().bold().child(t("output.sound")))
        .child(equalizer)
        .child(bass)
        .child(normalization)
        .child(crossfade)
        .child(links)
}

fn exclusive_card(on: bool, unsupported: bool) -> Div {
    let hint = t(if unsupported {
        "output.exclusiveUnsupported"
    } else {
        "output.exclusiveHint"
    });
    div()
        .flex()
        .items_start()
        .gap(u(12.))
        .p(u(16.))
        .rounded(u(8.))
        .bg(theme::elevated())
        .child(
            Switch::new("audio-exclusive", t("output.exclusiveMode"), on)
                .disabled(unsupported)
                .on_change(|on, _, cx| {
                    cx.update_settings(|settings| settings.output.exclusive = on);
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(heading(t("output.exclusiveMode")))
                .child(div().font_px(13.).text_color(theme::subdued()).child(hint)),
        )
}

/// One choosable output: a sound device here or a speaker on the network.
#[derive(IntoElement)]
pub(super) struct DeviceRow {
    id: ElementId,
    icon: Icon,
    name: SharedString,
    detail: Option<SharedString>,
    selected: bool,
    default_badge: bool,
    busy: bool,
    on_select: Act,
}

impl DeviceRow {
    pub(super) fn new(
        id: impl Into<ElementId>,
        icon: Icon,
        name: impl Into<SharedString>,
        selected: bool,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            name: name.into(),
            detail: None,
            selected,
            default_badge: false,
            busy: false,
            on_select: std::rc::Rc::new(on_select),
        }
    }

    pub(super) fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    pub(super) fn default_badge(mut self, shown: bool) -> Self {
        self.default_badge = shown;
        self
    }

    /// Connecting: a spinner instead of the check.
    pub(super) fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }
}

impl RenderOnce for DeviceRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let turn = if self.busy { spin(window, cx) } else { 0. };
        let accent = cx.accent();
        let selected = self.selected;
        let lead = if selected {
            accent.base
        } else {
            theme::subdued()
        };
        let trailing: Option<AnyElement> = if self.busy {
            Some(
                icon(Icon::Loader2)
                    .size(18.)
                    .turn(turn)
                    .color(theme::subdued())
                    .into_any_element(),
            )
        } else {
            selected.then(|| {
                icon(Icon::Check)
                    .size(18.)
                    .color(accent.base)
                    .into_any_element()
            })
        };
        let on_select = self.on_select;

        state
            .track(div().id(self.id))
            .role(Role::RadioButton)
            .aria_label(self.name.clone())
            .aria_toggled(if selected {
                Toggled::True
            } else {
                Toggled::False
            })
            .relative()
            .flex()
            .w_full()
            .items_center()
            .gap(u(12.))
            .p(u(8.))
            .rounded(u(6.))
            .cursor_pointer()
            .when(selected, |this| this.bg(theme::highlight()))
            .hover(|style| style.bg(theme::highlight()))
            .children(state.ring(6., cx))
            .child(icon(self.icon).size(22.).color(lead))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .when(selected, |this| this.bold().text_color(accent.base))
                            .child(self.name),
                    )
                    .children(
                        self.detail.map(|detail| {
                            div().type_sm().text_color(theme::subdued()).child(detail)
                        }),
                    ),
            )
            .when(self.default_badge, |this| {
                this.child(
                    div()
                        .flex_none()
                        .px(u(6.))
                        .py(u(2.))
                        .rounded(u(4.))
                        .bg(theme::surface())
                        .font_px(11.)
                        .text_color(theme::subdued())
                        .child(t("output.default")),
                )
            })
            .children(trailing)
            .on_click(move |_, window, cx| on_select(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, is_default: bool) -> DeviceInfo {
        DeviceInfo {
            id: id.to_owned(),
            name: id.to_uppercase(),
            is_default,
            default_sample_rate: 44_100,
            max_channels: 2,
            supports_exclusive: false,
            exclusive_caps: None,
        }
    }

    #[test]
    fn the_default_is_selected_without_a_saved_device() {
        let devices = [device("a", false), device("b", true)];
        let id = |saved| selected_device(&devices, saved).map(|d| d.id.as_str());
        assert_eq!(id(None), Some("b"));
        assert_eq!(id(Some("a")), Some("a"));
        assert_eq!(id(Some("gone")), None);
    }

    #[test]
    fn a_device_is_missing_only_if_others_are_there() {
        let devices = [device("a", true)];
        assert!(is_missing(&devices, Some("gone")));
        assert!(!is_missing(&devices, Some("a")));
        assert!(!is_missing(&devices, None));
        assert!(!is_missing(&[], Some("gone")));
    }

    #[test]
    fn the_detail_names_rate_and_channels() {
        assert_eq!(device_detail(&device("a", true), '.'), "44.1 kHz · 2 ch");
    }
}
