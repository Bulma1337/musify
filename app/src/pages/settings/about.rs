//! Version, updates and the project page.

use gpui::prelude::*;
use gpui::{AnyElement, Context, Window, div};
use musify_core::i18n::{Arg, t, t_with};
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::updates::{self, Status};
use crate::state::{self, AppState as _};

const REPO_URL: &str = "https://github.com/Bulma1337/musify";

pub struct AboutSettings;

impl AboutSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

/// What the line below the version says.
fn status_text(status: &Status) -> Option<String> {
    let version = |version: &str| ("version", Arg::from(version));
    Some(match status {
        Status::Idle => return None,
        Status::Checking => t("updates.checking"),
        Status::UpToDate => t("updates.upToDate"),
        Status::Downloading {
            version: new,
            progress,
            ..
        } => {
            let percent = progress.map_or_else(
                || "…".to_owned(),
                |progress| format!("{} %", updates::percent(progress)),
            );
            t_with(
                "updates.downloading",
                &[version(new), ("percent", percent.into())],
            )
        }
        Status::Ready { version: new, .. } => t_with("updates.ready", &[version(new)]),
        Status::Installing { .. } => t("updates.installing"),
        Status::Error(message) => t_with("updates.failed", &[("message", message.clone().into())]),
    })
}

/// Version and release notes, while there are some to read.
fn release_notes(status: &Status) -> Option<(&str, &str)> {
    match status {
        Status::Downloading { version, notes, .. } | Status::Ready { version, notes } => notes
            .as_deref()
            .filter(|notes| !notes.is_empty())
            .map(|notes| (version.as_str(), notes)),
        _ => None,
    }
}

fn notes_block(version: &str, notes: &str) -> AnyElement {
    let title = t_with("updates.notes", &[("version", version.to_owned().into())]);
    div()
        .py(u(16.))
        .child(div().bold().child(title))
        .child(
            div()
                .mt(u(4.))
                .font_px(13.)
                .text_color(theme::subdued())
                .child(notes.to_owned()),
        )
        .into_any_element()
}

impl Render for AboutSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = updates::status(cx).clone();
        let button = if matches!(status, Status::Ready { .. }) {
            Button::new("update-restart", t("updates.restart"))
                .on_click(|_, _, cx| updates::install(cx))
        } else {
            let busy = matches!(
                status,
                Status::Checking | Status::Downloading { .. } | Status::Installing { .. }
            );
            Button::new("update-check", t("updates.check"))
                .secondary()
                .disabled(busy)
                .on_click(|_, _, cx| updates::check(true, cx))
        };
        let version = env!("CARGO_PKG_VERSION");
        let mut row = SettingRow::new(
            t_with("updates.version", &[("version", version.into())]),
            button,
        );
        if let Some(text) = status_text(&status) {
            row = row.description(text);
        }
        let notes = release_notes(&status).map(|(version, notes)| notes_block(version, notes));

        let auto = Switch::new("update-auto", t("updates.auto"), cx.settings().auto_update)
            .on_change(|on, _, cx| cx.update_settings(|settings| settings.auto_update = on));
        let project = Button::new("project-page", "GitHub")
            .ghost()
            .on_click(|_, _, cx| cx.open_url(REPO_URL));

        SettingsSection::new(t("updates.title"))
            .row(row)
            .rows(notes)
            .row(SettingRow::new(t("updates.auto"), auto).description(t("updates.autoHint")))
            .row(
                SettingRow::new(t("updates.project"), project)
                    .description(t("updates.projectHint")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_show_while_downloading_and_when_ready() {
        let ready = |notes: Option<&str>| Status::Ready {
            version: "9".into(),
            notes: notes.map(str::to_owned),
        };
        assert_eq!(release_notes(&ready(Some("Fixes"))), Some(("9", "Fixes")));
        assert_eq!(release_notes(&ready(Some(""))), None);
        assert_eq!(release_notes(&ready(None)), None);
        assert_eq!(
            release_notes(&Status::Installing {
                version: "9".into()
            }),
            None
        );
    }
}
