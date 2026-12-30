//! How settings are laid out: sections with a row for each setting.

use gpui::prelude::*;
use gpui::{AnyElement, Div, SharedString, div, relative};
use musify_ui::*;

/// Lines of explanation are at most this long (`max-w-prose`).
const PROSE: f32 = 520.;

/// One setting: title and explanation on the left, the control on the right, or below when
/// `stacked`.
#[derive(IntoElement)]
pub struct SettingRow {
    title: SharedString,
    description: Option<AnyElement>,
    reason: Option<SharedString>,
    stacked: bool,
    control: AnyElement,
}

impl SettingRow {
    pub fn new(title: impl Into<SharedString>, control: impl IntoElement) -> Self {
        Self {
            title: title.into(),
            description: None,
            reason: None,
            stacked: false,
            control: control.into_any_element(),
        }
    }

    /// A text, or an element with links in it.
    pub fn description(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }

    pub fn stacked(mut self) -> Self {
        self.stacked = true;
        self
    }

    /// Why the control can't be used at the moment.
    pub fn disabled_reason(mut self, reason: Option<String>) -> Self {
        self.reason = reason.map(Into::into);
        self
    }
}

impl RenderOnce for SettingRow {
    fn render(self, _: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let small = || div().type_px(13., 19.5).text_color(theme::subdued());
        let texts = div()
            .flex_1()
            .min_w_0()
            .child(div().type_px(14., 21.).bold().child(self.title))
            .children(
                self.description
                    .map(|text| small().mt(u(2.)).max_w(u(PROSE)).child(text)),
            )
            .children(self.reason.map(|reason| {
                small()
                    .mt(u(4.))
                    .max_w(u(PROSE))
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .child(icon(Icon::Info).size(14.))
                    .child(div().flex_1().min_w_0().child(reason))
            }));
        let row = div().flex().gap_x(u(24.)).gap_y(u(12.)).py(u(16.));
        if self.stacked {
            row.flex_col()
                .child(texts.flex_none())
                .child(div().w_full().child(self.control))
        } else {
            row.items_center()
                .justify_between()
                .child(texts)
                .child(div().flex_none().max_w(relative(0.6)).child(self.control))
        }
    }
}

/// A box with a heading and its settings, separated by lines.
#[derive(IntoElement)]
pub struct SettingsSection {
    title: SharedString,
    description: Option<SharedString>,
    rows: Vec<AnyElement>,
}

impl SettingsSection {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            rows: Vec::new(),
        }
    }

    pub fn description(mut self, description: impl Into<SharedString>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Adds a [`SettingRow`] or anything else that stands on its own.
    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = AnyElement>) -> Self {
        self.rows.extend(rows);
        self
    }
}

impl RenderOnce for SettingsSection {
    fn render(self, _: &mut gpui::Window, _: &mut gpui::App) -> impl IntoElement {
        let line = |i: usize, row: AnyElement| -> Div {
            div()
                .when(i > 0, |this| {
                    this.border_t_1().border_color(theme::divider())
                })
                .child(row)
        };
        div()
            .rounded(u(8.))
            .bg(theme::elevated())
            .px(u(24.))
            .pt(u(20.))
            .pb(u(8.))
            .child(div().type_px(24., 32.).bold().tight().child(self.title))
            .children(self.description.map(|text| {
                div()
                    .mt(u(4.))
                    .max_w(u(PROSE))
                    .type_sm()
                    .text_color(theme::subdued())
                    .child(text)
            }))
            .child(
                div().mt(u(8.)).flex().flex_col().children(
                    self.rows
                        .into_iter()
                        .enumerate()
                        .map(|(i, row)| line(i, row)),
                ),
            )
    }
}
