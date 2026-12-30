//! The settings: sections in one column, or two on wide windows.

mod about;
mod controls;
mod display;
mod home;
mod output;
mod sound;
mod storage;
mod system;

pub use controls::{SettingRow, SettingsSection};
pub use storage::StorageSettings;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Div, Entity, Global, Window, div, px};
use musify_core::i18n::t;
use musify_ui::*;

use crate::media::*;

use crate::state::{self, AppState as _, Route};

/// Number of sections of the page.
const SECTIONS: usize = 8;
/// Position of the home page's section among them.
const HOME: usize = 4;
/// Space between sections and between the two columns.
const GAP: f32 = 20.;
/// From this content width on there are two columns (`@5xl`).
const TWO_COLUMNS: f32 = 1024.;
/// Widest content in one column (`max-w-3xl`) and in two (`88rem`).
const NARROW: f32 = 768.;
const WIDE: f32 = 1408.;

/// The settings page shall scroll to the section about the home page. Counts the drawings until
/// then: the sections have their places only after they were measured and balanced.
struct JumpToHome(u32);

impl Global for JumpToHome {}

/// Opens the settings where the home page is set up.
pub fn open_home_section(cx: &mut App) {
    cx.set_global(JumpToHome(2));
    cx.navigate(Route::Settings);
}

pub struct SettingsPage {
    scroll: Scroll,
    storage: Entity<storage::StorageSettings>,
    home: Entity<home::HomeSettings>,
    system: Entity<system::SystemSettings>,
    about: Entity<about::AboutSettings>,
    /// Where each section was drawn: the two columns are balanced by their heights.
    probes: [Probe; SECTIONS],
}

impl SettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        Self {
            scroll: Scroll::new(),
            storage: cx.new(|cx| storage::StorageSettings::new(window, cx)),
            home: cx.new(|cx| home::HomeSettings::new(window, cx)),
            system: cx.new(|cx| system::SystemSettings::new(window, cx)),
            about: cx.new(|cx| about::AboutSettings::new(window, cx)),
            probes: Default::default(),
        }
    }
}

impl SettingsPage {
    fn jump(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(JumpToHome(wait)) = cx.try_global::<JumpToHome>() else {
            return;
        };
        if let Some(wait) = wait.checked_sub(1) {
            cx.set_global(JumpToHome(wait));
            window.request_animation_frame();
            return;
        }
        cx.remove_global::<JumpToHome>();
        let top = self.probes[HOME].bounds().top() - self.scroll.viewport().top();
        self.scroll
            .set_top(self.scroll.top() + top / px(1.) - upx(GAP, window) / px(1.));
    }
}

impl Render for SettingsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.jump(window, cx);
        let content = (page_width(&self.scroll, window, cx) - 48.).max(0.);
        let two = content >= TWO_COLUMNS;
        let width = content.min(if two { WIDE } else { NARROW });
        let column = if two { (width - GAP) / 2. } else { width };

        // The card of the storage view is the page's, as its rows stand on their own.
        let storage = div()
            .rounded(u(8.))
            .bg(theme::elevated())
            .px(u(24.))
            .child(self.storage.clone());
        let sections: [AnyElement; SECTIONS] = [
            sound::quality(cx).into_any_element(),
            sound::playback(cx).into_any_element(),
            output::section(column, window, cx).into_any_element(),
            storage.into_any_element(),
            self.home.clone().into_any_element(),
            display::section(window, cx).into_any_element(),
            self.system.clone().into_any_element(),
            self.about.clone().into_any_element(),
        ];
        let mut sections: Vec<Div> = sections
            .into_iter()
            .zip(&self.probes)
            .map(|(section, probe)| div().relative().child(probe.watch()).child(section))
            .collect();

        let stack = || div().flex().flex_col().gap(u(GAP));
        let body = if two {
            let heights = self
                .probes
                .each_ref()
                .map(|probe| probe.bounds().size.height / px(1.));
            let split = split_point(&heights, upx(GAP, window) / px(1.));
            let right = sections.split_off(split.min(sections.len()));
            let half = |part: Vec<Div>| stack().w(u(column)).flex_none().children(part);
            div()
                .flex()
                .items_start()
                .gap(u(GAP))
                .child(half(sections))
                .child(half(right))
        } else {
            stack().children(sections)
        };

        let title = div()
            .pt(u(24.))
            .pb(u(16.))
            .type_3xl()
            .bold()
            .tight()
            .child(t("settings.title"));
        scroll_area("settings", &self.scroll).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .px(u(24.))
                // The page's padding and the margin below the last section.
                .pb(u(40. + GAP))
                .child(div().w(u(width)).child(title).child(body)),
        )
    }
}

/// How many sections go into the left column, so that the higher column is as low as possible (what
/// CSS columns do without breaking a section).
fn split_point(heights: &[f32], gap: f32) -> usize {
    // Nothing is measured before the first frame.
    if heights.iter().all(|height| *height <= 0.) {
        return heights.len().div_ceil(2);
    }
    let column =
        |part: &[f32]| part.iter().sum::<f32>() + gap * part.len().saturating_sub(1) as f32;
    let higher = |split: usize| column(&heights[..split]).max(column(&heights[split..]));
    (1..heights.len())
        .min_by(|&a, &b| higher(a).total_cmp(&higher(b)))
        .unwrap_or(heights.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_columns_are_balanced_in_order() {
        assert_eq!(split_point(&[100., 100., 100., 100.], 20.), 2);
        assert_eq!(split_point(&[400., 100., 100., 100.], 20.), 1);
        assert_eq!(split_point(&[100., 100., 100., 400.], 20.), 3);
        assert_eq!(split_point(&[0., 0., 0., 0., 0.], 20.), 3);
        assert_eq!(split_point(&[50.], 20.), 1);
    }
}
