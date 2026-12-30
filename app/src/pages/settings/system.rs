//! Start with Windows, tray, notifications and Discord.

use gpui::prelude::*;
use gpui::{Context, Window};
use musify_core::i18n::t;
use musify_core::settings::Settings;
use musify_platform::autostart;
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::{self, AppState as _, Route, background};

pub struct SystemSettings {
    /// What Windows says (not a setting of ours); `None` until it has been read.
    autostart: Option<bool>,
}

impl SystemSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        // The page is kept for the way back, and the entry may have been changed meanwhile.
        state::on_navigate(cx, |this: &mut Self, cx| {
            if *cx.route() == Route::Settings {
                this.change_autostart(None, cx);
            }
        });
        let mut this = Self { autostart: None };
        this.change_autostart(None, cx);
        this
    }

    /// Writes the entry if asked to, and reads what is there then; both away from the UI thread.
    fn change_autostart(&mut self, on: Option<bool>, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        background(
            cx,
            move || {
                let error = on.and_then(|on| autostart::set_enabled(on).err());
                (autostart::is_enabled(), error)
            },
            move |(enabled, error), cx| {
                if let Some(error) = error {
                    toast_error(error, cx);
                }
                let _ = this.update(cx, |this, cx| {
                    this.autostart = Some(enabled);
                    cx.notify();
                });
            },
        );
    }
}

/// A switch that changes one setting.
fn setting(id: &'static str, label: &str, on: bool, change: fn(&mut Settings, bool)) -> Switch {
    Switch::new(id, t(label), on)
        .on_change(move |on, _, cx| cx.update_settings(|settings| change(settings, on)))
}

impl Render for SystemSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let start = Switch::new(
            "system-autostart",
            t("settings.system.autostart"),
            self.autostart.unwrap_or(false),
        )
        .disabled(self.autostart.is_none())
        .on_change(move |on, _, cx| {
            let _ = this.update(cx, |this, cx| this.change_autostart(Some(on), cx));
        });
        let settings = cx.settings();
        let discord = settings.discord_presence;
        let tray = setting(
            "system-tray",
            "settings.system.closeToTray",
            settings.close_to_tray,
            |settings, on| settings.close_to_tray = on,
        );
        let notify = setting(
            "system-notify",
            "settings.system.notify",
            settings.notify_track_change,
            |settings, on| settings.notify_track_change = on,
        );
        let presence = setting(
            "system-discord",
            "settings.system.discord",
            discord,
            |settings, on| settings.discord_presence = on,
        );
        let covers = setting(
            "system-covers",
            "settings.system.discordCovers",
            discord && settings.discord_covers,
            |settings, on| settings.discord_covers = on,
        )
        .disabled(!discord);

        let row = |title: &str, hint: &str, control: Switch| {
            SettingRow::new(t(title), control).description(t(hint))
        };
        SettingsSection::new(t("settings.system.title"))
            .description(t("settings.system.description"))
            .row(row(
                "settings.system.autostart",
                "settings.system.autostartHint",
                start,
            ))
            .row(row(
                "settings.system.closeToTray",
                "settings.system.closeToTrayHint",
                tray,
            ))
            .row(row(
                "settings.system.notify",
                "settings.system.notifyHint",
                notify,
            ))
            .row(row(
                "settings.system.discord",
                "settings.system.discordHint",
                presence,
            ))
            .row(
                row(
                    "settings.system.discordCovers",
                    "settings.system.discordCoversHint",
                    covers,
                )
                .disabled_reason((!discord).then(|| t("settings.system.needsDiscord"))),
            )
    }
}
