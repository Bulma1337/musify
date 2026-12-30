//! Which shelves the home page shows, and in which order; and which automatic playlists appear.

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Pixels, Point, SharedString, Window, div, px};
use musify_core::i18n::{t, t_with};
use musify_core::settings::home::{
    AutoPlaylistPrefs, HOME_SECTION_IDS, HomeSectionPref, move_home_section,
    normalize_home_sections,
};
use musify_ui::*;

use super::{SettingRow, SettingsSection};
use crate::state::{self, AppState as _};

/// One automatic playlist: its key in the texts, and how it is read and written.
struct AutoKind {
    key: &'static str,
    get: fn(&AutoPlaylistPrefs) -> bool,
    set: fn(&mut AutoPlaylistPrefs, bool),
}

const AUTO_KINDS: [AutoKind; 4] = [
    AutoKind {
        key: "heavyRotation",
        get: |prefs| prefs.heavy_rotation,
        set: |prefs, on| prefs.heavy_rotation = on,
    },
    AutoKind {
        key: "rediscovered",
        get: |prefs| prefs.rediscovered,
        set: |prefs, on| prefs.rediscovered = on,
    },
    AutoKind {
        key: "allTime",
        get: |prefs| prefs.all_time,
        set: |prefs, on| prefs.all_time = on,
    },
    AutoKind {
        key: "topYear",
        get: |prefs| prefs.top_year,
        set: |prefs, on| prefs.top_year = on,
    },
];

/// A row that is dragged to another place.
struct Dragged {
    id: String,
    label: SharedString,
}

/// What hangs on the pointer while a row is dragged.
struct DraggedLabel {
    text: SharedString,
    offset: Point<Pixels>,
}

impl Render for DraggedLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .left(self.offset.x - px(12.))
            .top(self.offset.y - px(12.))
            .child(
                div()
                    .px(u(12.))
                    .py(u(6.))
                    .rounded(u(6.))
                    .bg(theme::hex(0x2a_2a_2a))
                    .text_color(theme::white(1.))
                    .font_family(theme::FONT)
                    .type_px(13., 19.5)
                    .semibold()
                    .whitespace_nowrap()
                    .child(self.text.clone()),
            )
    }
}

/// Puts a section where another one is; the ones between move up or down by one.
fn place_section(sections: &mut Vec<HomeSectionPref>, id: &str, at: usize) {
    let Some(from) = sections.iter().position(|section| section.id == id) else {
        return;
    };
    let section = sections.remove(from);
    sections.insert(at.min(sections.len()), section);
}

/// Changes the order or visibility; what is saved is normalized first, as it is shown.
fn change_sections(cx: &mut App, change: impl FnOnce(&mut Vec<HomeSectionPref>)) {
    cx.update_settings(|settings| {
        let mut sections = normalize_home_sections(&settings.home_sections);
        change(&mut sections);
        settings.home_sections = sections;
    });
}

fn section_label(id: &str) -> String {
    if id == "autoPlaylists" {
        t("autoPlaylists.shelfTitle")
    } else {
        t(&format!("home.{id}"))
    }
}

/// An arrow button that moves a row one step.
fn arrow(
    key: &'static str,
    number: usize,
    name: Icon,
    label: String,
    id: &str,
    step: isize,
) -> IconButton {
    let id = id.to_owned();
    IconButton::new((key, number), name, label).on_click(move |_, _, cx| {
        change_sections(cx, |sections| move_home_section(sections, &id, step));
    })
}

fn section_row(section: &HomeSectionPref, index: usize, count: usize) -> AnyElement {
    // Ids follow the section, not the position, so the keyboard focus moves along with it.
    let number = HOME_SECTION_IDS
        .iter()
        .position(|id| *id == section.id)
        .unwrap_or(index);
    let label = section_label(&section.id);
    let named = |key: &str| t_with(key, &[("name", label.clone().into())]);

    let up = arrow(
        "home-up",
        number,
        Icon::ChevronUp,
        named("settings.home.moveUp"),
        &section.id,
        -1,
    )
    .disabled(index == 0);
    let down = arrow(
        "home-down",
        number,
        Icon::ChevronDown,
        named("settings.home.moveDown"),
        &section.id,
        1,
    )
    .disabled(index + 1 >= count);
    let id = section.id.clone();
    let shown = Switch::new(
        ("home-show", number),
        named("settings.home.show"),
        section.visible,
    )
    .on_change(move |visible, _, cx| {
        change_sections(cx, |sections| {
            if let Some(section) = sections.iter_mut().find(|section| section.id == id) {
                section.visible = visible;
            }
        });
    });
    let dragged = Dragged {
        id: section.id.clone(),
        label: label.clone().into(),
    };

    div()
        .id(("home-row", number))
        .flex()
        .items_center()
        .gap(u(8.))
        .rounded(u(6.))
        .bg(theme::highlight().opacity(0.6))
        .py(u(6.))
        .pr(u(8.))
        .pl(u(12.))
        .cursor_grab()
        .on_drag(dragged, |dragged, offset, _, cx| {
            let text = dragged.label.clone();
            cx.new(|_| DraggedLabel { text, offset })
        })
        .drag_over::<Dragged>(|style, _, _, _| style.bg(theme::press()))
        .on_drop(move |dragged: &Dragged, _, cx| {
            change_sections(cx, |sections| place_section(sections, &dragged.id, index));
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_sm()
                .when(!section.visible, |this| {
                    this.text_color(theme::subdued()).line_through()
                })
                .child(label),
        )
        .child(up)
        .child(down)
        .child(shown)
        .into_any_element()
}

pub struct HomeSettings;

impl HomeSettings {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self
    }
}

impl Render for HomeSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = cx.settings();
        let sections = normalize_home_sections(&settings.home_sections);
        let auto = settings.auto_playlists;

        let list = div().flex().flex_col().gap(u(4.)).children(
            sections
                .iter()
                .enumerate()
                .map(|(index, section)| section_row(section, index, sections.len())),
        );
        let master = Switch::new("home-auto", t("settings.home.autoPlaylists"), auto.enabled)
            .on_change(|on, _, cx| {
                cx.update_settings(|settings| settings.auto_playlists.enabled = on);
            });
        let kinds = AUTO_KINDS.iter().map(|kind| {
            let title = t(&format!("settings.home.auto.{}", kind.key));
            let set = kind.set;
            let switch = Switch::new(kind.key, title.clone(), auto.enabled && (kind.get)(&auto))
                .disabled(!auto.enabled)
                .on_change(move |on, _, cx| {
                    cx.update_settings(|settings| set(&mut settings.auto_playlists, on));
                });
            SettingRow::new(title, switch)
                .description(t(&format!("settings.home.autoHints.{}", kind.key)))
                .disabled_reason((!auto.enabled).then(|| t("settings.home.needsAutoPlaylists")))
                .into_any_element()
        });

        SettingsSection::new(t("settings.home.title"))
            .description(t("settings.home.description"))
            .row(
                SettingRow::new(t("settings.home.rows"), list)
                    .description(t("settings.home.rowsHint"))
                    .stacked(),
            )
            .row(
                SettingRow::new(t("settings.home.autoPlaylists"), master)
                    .description(t("settings.home.autoPlaylistsHint")),
            )
            .rows(kinds)
    }
}

#[cfg(test)]
mod tests {
    use musify_core::settings::home::default_home_sections;

    use super::*;

    #[test]
    fn a_dragged_row_takes_the_place_it_is_dropped_on() {
        let order = |sections: &[HomeSectionPref]| {
            let ids = sections.iter().take(3).map(|section| section.id.clone());
            ids.collect::<Vec<_>>()
        };
        let mut sections = default_home_sections();
        place_section(&mut sections, "autoPlaylists", 2);
        assert_eq!(
            order(&sections),
            ["recentlyPlayed", "recentlyAdded", "autoPlaylists"]
        );
        place_section(&mut sections, "autoPlaylists", 0);
        assert_eq!(
            order(&sections),
            ["autoPlaylists", "recentlyPlayed", "recentlyAdded"]
        );
        place_section(&mut sections, "playlists", 99);
        assert_eq!(sections[6].id, "playlists");
        place_section(&mut sections, "unknown", 0);
        assert_eq!(sections.len(), 7);
    }
}
