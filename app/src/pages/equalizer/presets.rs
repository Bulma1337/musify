//! Choosing, saving, importing and exporting presets.

use gpui::prelude::*;
use gpui::{App, Window, div};
use musify_core::equalizer::actions::{apply_preset, is_preset_modified, overwrite_preset};
use musify_core::equalizer::presets::{BUILT_IN_PRESETS, get_built_in_preset};
use musify_core::i18n::{t, t_with};
use musify_core::settings::Settings;
use musify_ui::*;

use super::dialogs;
use crate::state::AppState as _;
use crate::state::actions::change_equalizer;

/// The selected preset as the row shows it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Chosen {
    /// Id and name of the selected custom preset.
    custom: Option<(String, String)>,
    /// Id of the selected built-in preset.
    built_in: Option<&'static str>,
    /// The custom preset differs from what is heard.
    modified: bool,
}

impl Chosen {
    fn of(settings: &Settings) -> Self {
        let Some(id) = settings.eq_preset_id.as_deref() else {
            return Self::default();
        };
        if let Some(preset) = settings.custom_presets.iter().find(|p| p.id == id) {
            return Self {
                custom: Some((preset.id.clone(), preset.name.clone())),
                built_in: None,
                modified: is_preset_modified(preset, &settings.dsp),
            };
        }
        Self {
            built_in: get_built_in_preset(id).map(|preset| preset.id),
            ..Self::default()
        }
    }

    fn id(&self) -> Option<&str> {
        self.custom
            .as_ref()
            .map(|(id, _)| id.as_str())
            .or(self.built_in)
    }

    /// The name for exports and "save as"; empty for an own curve.
    fn name(&self) -> String {
        match (&self.custom, self.built_in) {
            (Some((_, name)), _) => name.clone(),
            (None, Some(id)) => built_in_name(id),
            (None, None) => String::new(),
        }
    }
}

fn built_in_name(id: &str) -> String {
    t(&format!("equalizer.presetNames.{id}"))
}

/// "Name (changed)"
fn shown_name(name: &str, modified: bool) -> String {
    if modified {
        format!("{name} ({})", t("equalizer.presets.modified"))
    } else {
        name.to_owned()
    }
}

/// The name "save as" proposes.
fn proposed_name(chosen: &Chosen) -> String {
    match &chosen.custom {
        Some((_, name)) => format!("{name} 2"),
        None => chosen.name(),
    }
}

fn entry(id: String, name: String, checked: bool, cx: &App) -> MenuItem {
    MenuItem::new(name)
        .checked(checked, cx)
        .on_select(move |_, cx| {
            change_equalizer(cx, |settings, memory| {
                apply_preset(settings, memory, &id);
            });
        })
}

fn preset_menu(cx: &App) -> Menu {
    let settings = cx.settings();
    let chosen = Chosen::of(settings);
    let selected = chosen.id();
    let mut menu = Menu::new();
    if selected.is_none() {
        menu = menu.item(
            MenuItem::new(t("equalizer.presets.customCurve"))
                .checked(true, cx)
                .disabled(true),
        );
    }
    if !settings.custom_presets.is_empty() {
        menu = menu.label(t("equalizer.presets.mine"));
        for preset in &settings.custom_presets {
            let on = selected == Some(preset.id.as_str());
            let name = shown_name(&preset.name, on && chosen.modified);
            menu = menu.item(entry(preset.id.clone(), name, on, cx));
        }
        menu = menu.separator();
    }
    menu = menu.label(t("equalizer.presets.builtIn"));
    for preset in &BUILT_IN_PRESETS {
        let on = selected == Some(preset.id);
        menu = menu.item(entry(
            preset.id.to_owned(),
            built_in_name(preset.id),
            on,
            cx,
        ));
    }
    menu
}

/// The row with the preset menu and its buttons.
pub fn preset_bar(_window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let chosen = Chosen::of(cx.settings());
    let label = match chosen.id() {
        Some(_) => shown_name(&chosen.name(), chosen.modified),
        None => t("equalizer.presets.customCurve"),
    };
    let choice = select(
        "eq-preset",
        t("equalizer.presets.label"),
        label,
        preset_menu,
    )
    .outlined()
    .soft_arrow()
    .flex_grow(1.)
    .flex_basis(u(176.))
    .max_w(u(256.))
    .min_w_0();

    let update = chosen
        .custom
        .clone()
        .filter(|_| chosen.modified)
        .map(|(id, name)| {
            IconButton::new(
                "eq-preset-update",
                Icon::Save,
                t("equalizer.presets.update"),
            )
            .on_click(move |_, _, cx| {
                change_equalizer(cx, |settings, _| overwrite_preset(settings, &id));
                let args = [("name", name.clone().into())];
                toast(t_with("equalizer.presets.updated", &args), cx);
            })
        });
    let proposed = proposed_name(&chosen);
    let save_as = IconButton::new(
        "eq-preset-save-as",
        Icon::SaveAll,
        t("equalizer.presets.saveAs"),
    )
    .on_click(move |_, window, cx| dialogs::open_save_as(proposed.clone(), window, cx));
    let own = chosen.custom.clone().map(|(id, name)| {
        let (renamed, current) = (id.clone(), name.clone());
        [
            IconButton::new(
                "eq-preset-rename",
                Icon::Pencil,
                t("equalizer.presets.rename"),
            )
            .on_click(move |_, window, cx| {
                dialogs::open_rename(renamed.clone(), current.clone(), window, cx);
            }),
            IconButton::new(
                "eq-preset-delete",
                Icon::Trash2,
                t("equalizer.presets.delete"),
            )
            .on_click(move |_, window, cx| dialogs::open_delete(id.clone(), &name, window, cx)),
        ]
    });
    let shared = chosen.name();
    let share = IconButton::new("eq-preset-share", Icon::Share2, t("equalizer.share.title"))
        .on_click(move |_, window, cx| dialogs::open_share(&shared, window, cx));
    let auto_eq = IconButton::new("eq-auto-eq", Icon::FileUp, t("equalizer.autoEq.title"))
        .on_click(|_, window, cx| dialogs::open_auto_eq(window, cx));

    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(u(8.))
        .child(choice)
        .child(
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .children(update)
                .child(save_as)
                .children(own.into_iter().flatten())
                .child(share)
                .child(auto_eq),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use musify_core::equalizer::actions::{EqMemory, save_current_as_preset, set_preamp};

    #[test]
    fn the_row_knows_what_is_selected() {
        let mut settings = Settings::default();
        assert_eq!(Chosen::of(&settings), Chosen::default());
        assert_eq!(proposed_name(&Chosen::default()), "");

        settings.eq_preset_id = Some("rock".to_owned());
        let rock = Chosen::of(&settings);
        assert_eq!((rock.id(), rock.custom.as_ref()), (Some("rock"), None));

        save_current_as_preset(&mut settings, &mut EqMemory::default(), "Mine");
        let mine = Chosen::of(&settings);
        assert!(!mine.modified);
        assert_eq!(proposed_name(&mine), "Mine 2");
        set_preamp(&mut settings, -3.);
        assert!(Chosen::of(&settings).modified);
    }
}
