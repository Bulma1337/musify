//! The section "Appearance": accent color, zoom, online lyrics and language.

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, ElementId, Role, SharedString, Window, div};
use musify_core::i18n::{self, LANGUAGES, t};
use musify_core::layout::ZOOM_LEVELS;
use musify_core::settings::accents::{ACCENT_PRESETS, AccentPreset, accent_preset};
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::AppState as _;

/// Diameter of a color swatch.
const SWATCH: f32 = 32.;

/// A circle of this diameter around the middle of a swatch.
fn circle(diameter: f32) -> Div {
    let offset = (SWATCH - diameter) / 2.;
    div()
        .absolute()
        .top(u(offset))
        .left(u(offset))
        .size(u(diameter))
        .rounded_full()
}

fn swatch(
    preset: &'static AccentPreset,
    selected: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let name = t(&format!("settings.display.accents.{}", preset.id));
    let id = ElementId::from(SharedString::from(format!("accent-{}", preset.id)));
    let state = Interaction::new(id.clone(), window, cx);
    let scale = state.scale(1.1, 0.95);
    let diameter = SWATCH * scale;
    let fill = circle(diameter).bg(Accent::preset(preset.id).fill());
    state
        .track(div().id(id))
        .role(Role::RadioButton)
        .aria_label(SharedString::from(name.clone()))
        .relative()
        .flex_none()
        .size(u(SWATCH))
        .rounded_full()
        .cursor_pointer()
        .tip(name)
        .map(|this| {
            if selected {
                // A white ring with a gap of the surface color.
                let check = icon(Icon::Check)
                    .size(16.)
                    .stroke(3.)
                    .color(theme::hex(preset.on_accent))
                    .scale(scale);
                this.child(circle(diameter + 8. * scale).bg(theme::text()))
                    .child(circle(diameter + 4. * scale).bg(theme::surface()))
                    .child(fill.flex().center().child(check))
            } else {
                let ring = circle(diameter + 2.)
                    .border_1()
                    .border_color(theme::white(0.15));
                this.child(ring).child(fill)
            }
        })
        .children(state.ring(SWATCH / 2., cx))
        .on_click(move |_, _, cx| {
            cx.update_settings(|s| s.accent = preset.id.to_owned());
        })
        .into_any_element()
}

/// The swatches of the gradients or of the solid colors, under their heading.
fn swatches(gradients: bool, title: &str, chosen: &str, window: &mut Window, cx: &mut App) -> Div {
    let id = if gradients {
        "accent-gradients"
    } else {
        "accent-solids"
    };
    let title = SharedString::from(t(title));
    let buttons: Vec<AnyElement> = ACCENT_PRESETS
        .iter()
        .filter(|preset| preset.stops.is_some() == gradients)
        .map(|preset| swatch(preset, preset.id == chosen, window, cx))
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(u(8.))
        .child(
            div()
                .type_xs()
                .bold()
                .text_color(theme::subdued())
                .child(title.clone()),
        )
        .child(
            div()
                .id(id)
                .role(Role::RadioGroup)
                .aria_label(title)
                .flex()
                .flex_wrap()
                .gap(u(10.))
                .children(buttons),
        )
}

/// The zoom level that is in effect; 100 % for one that is not offered.
fn zoom_level(zoom: f64) -> f64 {
    ZOOM_LEVELS
        .into_iter()
        .find(|level| (level - zoom).abs() < 0.001)
        .unwrap_or(1.)
}

fn zoom_choice(cx: &App) -> Segmented<f64> {
    let choices = ZOOM_LEVELS
        .iter()
        .map(|&level| Choice::new(level, format!("{} %", (level * 100.).round())))
        .collect();
    Segmented::new(
        "zoom",
        t("settings.display.zoom"),
        zoom_level(cx.layout().zoom),
        choices,
    )
    .on_change(|&level, _, cx| cx.update_layout(|layout| layout.set_zoom(level)))
}

fn language_choice() -> impl IntoElement {
    let current = i18n::language();
    let name = LANGUAGES
        .iter()
        .find(|(code, _)| *code == current)
        .map_or(current, |&(_, name)| name);
    select(
        "language",
        t("settings.display.language"),
        name,
        move |cx| {
            Menu::new().items(LANGUAGES.iter().map(|&(code, name)| {
                MenuItem::new(name)
                    .checked(code == current, cx)
                    .on_select(move |_, cx| cx.set_language(Some(code)))
            }))
        },
    )
    .w_full()
    .max_w(u(320.))
}

pub(super) fn section(window: &mut Window, cx: &mut App) -> SettingsSection {
    let chosen = accent_preset(&cx.settings().accent).id;
    let gradients = swatches(true, "settings.display.accentGradients", chosen, window, cx);
    let solids = swatches(false, "settings.display.accentSolids", chosen, window, cx);
    let accents = div()
        .flex()
        .flex_col()
        .gap(u(16.))
        .child(gradients)
        .child(solids);
    let lyrics = Switch::new(
        "online-lyrics",
        t("settings.display.onlineLyrics"),
        cx.settings().online_lyrics,
    )
    .on_change(|on, _, cx| cx.update_settings(|s| s.online_lyrics = on));

    SettingsSection::new(t("settings.display.title"))
        .description(t("settings.display.description"))
        .row(
            SettingRow::new(t("settings.display.accent"), accents)
                .stacked()
                .description(t("settings.display.accentHint")),
        )
        .row(
            SettingRow::new(t("settings.display.zoom"), zoom_choice(cx))
                .stacked()
                .description(t("settings.display.zoomHint")),
        )
        .row(
            SettingRow::new(t("settings.display.onlineLyrics"), lyrics)
                .description(t("settings.display.onlineLyricsHint")),
        )
        .row(SettingRow::new(t("settings.display.language"), language_choice()).stacked())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_zoom_counts_as_normal() {
        assert_eq!(zoom_level(1.2000001), 1.2);
        assert_eq!(zoom_level(0.95), 1.);
    }
}
