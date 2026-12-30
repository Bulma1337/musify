//! The Recap: a year of listening as a story.

mod actions;
mod background;
mod banner;
mod charts;
mod share;
mod slides;
mod timing;

pub use banner::{recap_banner, recap_year_card};

use std::sync::Arc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, KeystrokeEvent, Role, Window, div,
    linear_color_stop, linear_gradient,
};
use musify_core::history::Summary;
use musify_core::history::ranges::StatsRange;
use musify_core::i18n::{t, t_with};
use musify_core::layout::PlayerView;
use musify_core::recap::availability::{RecapPhase, recap_phase};
use musify_core::recap::palette::{RecapPalette, palette_for_year};
use musify_core::recap::{RecapData, SUMMARY_TOP_LIMIT, SlideId, build_recap_data, slide_ids};
use musify_ui::button::scaled_layer;
use musify_ui::*;

use crate::media::*;
use crate::state::data::error_text;
use crate::state::{self, AppState as _, Route, data};
use actions::{Busy, Pill, pill};
use background::pattern_background;
use slides::{Colors, Slide};
use timing::{ANIMATED, SETTLED, SWITCH, frame};

/// Heights of the title bar, the player bar and the offline banner around the page.
const TITLE_BAR: f32 = 64.;
const PLAYER_BAR: f32 = 72.;
const OFFLINE_BANNER: f32 = 56.;
/// The story and the messages are at least this high; smaller windows scroll.
const MIN_STAGE: f32 = 520.;
const MIN_MESSAGE: f32 = 480.;
/// From this width on there is more room at the sides (`@2xl`).
const ROOMY: f32 = 672.;

/// When the shown slide was chosen, and which one it replaced.
#[derive(Clone, Copy)]
struct Shift {
    at: Instant,
    from: Option<SlideId>,
}

pub struct RecapPage {
    year: i32,
    /// The visit this page belongs to: keys only work while it is the one shown.
    entry: u64,
    scroll: Scroll,
    slide_scroll: Scroll,
    index: usize,
    /// `None` until the story is drawn, and again after the page was left.
    shift: Option<Shift>,
    /// The slides of the story as last drawn; empty while there is none.
    ids: Vec<SlideId>,
    busy: Option<Busy>,
    /// The numbers, with what they were made from.
    built: Option<(Arc<Summary>, bool, Arc<RecapData>)>,
}

impl RecapPage {
    pub fn new(year: i32, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        state::on_navigate(cx, |this: &mut Self, cx| {
            // Coming back plays the entrance again.
            if cx.router().entry() != this.entry {
                this.shift = None;
            }
        });
        cx.observe_keystrokes(Self::key).detach();
        Self {
            year,
            entry: cx.router().entry(),
            scroll: Scroll::new(),
            slide_scroll: Scroll::new(),
            index: 0,
            shift: None,
            ids: Vec::new(),
            busy: None,
            built: None,
        }
    }

    /// Arrows change the slide and Escape goes back, wherever the focus is.
    fn key(&mut self, event: &KeystrokeEvent, _: &mut Window, cx: &mut Context<Self>) {
        let shown = cx.router().entry() == self.entry && cx.player_view() == PlayerView::Shell;
        if !shown || self.ids.is_empty() || overlay::is_open(cx) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let typing = event.context_stack.iter().any(|c| c.contains("Input"));
        if typing || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match event.keystroke.key.as_str() {
            "right" => self.go_to(self.index.saturating_add(1), cx),
            "left" => self.go_to(self.index.saturating_sub(1), cx),
            "escape" => cx.go_back(),
            _ => {}
        }
    }

    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        let index = index.min(self.ids.len().saturating_sub(1));
        if index == self.index {
            return;
        }
        // While a slide is still leaving, that one is what is on the screen.
        let from = match self.shift {
            Some(Shift {
                at,
                from: Some(old),
            }) if at.elapsed().as_secs_f32() < SWITCH => Some(old),
            _ => self.ids.get(self.index).copied(),
        };
        self.index = index;
        // A new slide starts at its top.
        self.slide_scroll.set_top(0.);
        self.shift = Some(Shift {
            at: Instant::now(),
            from,
        });
        cx.notify();
    }

    fn data(&mut self, summary: Arc<Summary>, earlier: bool) -> Arc<RecapData> {
        if let Some((from, had, data)) = &self.built
            && Arc::ptr_eq(from, &summary)
            && *had == earlier
        {
            return data.clone();
        }
        let data = Arc::new(build_recap_data((*summary).clone(), self.year, earlier));
        self.built = Some((summary, earlier, data.clone()));
        data
    }

    /// The story, or why there is none.
    fn content(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let year = self.year;
        let now = chrono::Local::now().timestamp_millis();
        let phase = recap_phase(year, now);
        let palette = palette_for_year(year);
        let c = Colors::of(&palette);
        let height = available_height(window, cx);
        let message = height.max(MIN_MESSAGE);
        let year_arg = |key: &str| t_with(key, &[("year", year.to_string().into())]);

        if phase == RecapPhase::Locked {
            let children = explanation(year_arg("recap.title"), year_arg("recap.locked"), c)
                .child(home_button(c, window, cx));
            return centered(year, &palette, width, message, children, window, cx);
        }
        let summary = data::stats(StatsRange::Year(year), SUMMARY_TOP_LIMIT, cx);
        let years = data::history_years(cx);
        if summary.is_pending() || years.is_pending() {
            let spinner = div().text_color(c.soft).child(Spinner::new(32.));
            let children = column().child(spinner);
            return centered(year, &palette, width, message, children, window, cx);
        }
        if let Some(error) = summary.failed() {
            let children = column().child(div().text_color(c.ink).child(error_text(error)));
            return centered(year, &palette, width, message, children, window, cx);
        }
        let Some(summary) = summary.data.filter(|summary| summary.plays > 0) else {
            let children = explanation(year_arg("recap.title"), year_arg("recap.empty"), c)
                .child(home_button(c, window, cx));
            return centered(year, &palette, width, message, children, window, cx);
        };
        let earlier = years.data.is_some_and(|all| all.iter().any(|&y| y < year));
        let data = self.data(summary, earlier);
        self.ids = slide_ids(&data);
        self.stage(
            &data,
            &palette,
            phase == RecapPhase::Preview,
            width,
            height.max(MIN_STAGE),
            window,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn stage(
        &mut self,
        data: &Arc<RecapData>,
        palette: &RecapPalette,
        preview: bool,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colors::of(palette);
        let last = self.ids.len().saturating_sub(1);
        self.index = self.index.min(last);
        let Some(&current) = self.ids.get(self.index) else {
            return div().into_any_element();
        };
        let shift = *self.shift.get_or_insert_with(|| Shift {
            at: Instant::now(),
            from: None,
        });
        let reduced = cx.reduce_motion();
        let elapsed = if reduced {
            SETTLED
        } else {
            shift.at.elapsed().as_secs_f32()
        };
        let drawn = frame(elapsed, shift.from.is_some() && !reduced);
        let id = match shift.from {
            Some(old) if drawn.leaving => old,
            _ => current,
        };
        if elapsed < SWITCH + ANIMATED {
            window.request_animation_frame();
        }

        let roomy = width >= ROOMY;
        let pad = if roomy { 64. } else { 40. };
        let gutter = if self.slide_scroll.overflows() {
            scroll::SCROLLBAR
        } else {
            0.
        };
        let buttons = (id == SlideId::Summary).then(|| self.buttons(data, palette, window, cx));
        let slide = slides::slide(
            id,
            &Slide {
                data,
                colors: c,
                preview,
                width: (width - gutter - 2. * pad).clamp(0., ROOMY),
                stage: width,
                t: drawn.t,
            },
            buttons,
        );

        let area = scroll_area("recap-slide", &self.slide_scroll)
            .flex()
            .items_center()
            .justify_center()
            .min_h(u(height))
            .px(u(pad))
            .py(u(96.))
            .child(
                div()
                    .relative()
                    .left(u(drawn.x))
                    .opacity(drawn.opacity)
                    .child(slide),
            );
        let previous = (self.index > 0).then(|| {
            let index = self.index - 1;
            chevron("recap-previous", false, index, roomy, c, window, cx)
        });
        let next = (self.index < last).then(|| {
            let index = self.index + 1;
            chevron("recap-next", true, index, roomy, c, window, cx)
        });
        let header = self.header(c, window, cx);

        div()
            .relative()
            .w_full()
            .h(u(height))
            .overflow_hidden()
            .text_color(c.ink)
            .bg(gradient(palette))
            .child(pattern_background(
                self.year, width, height, false, window, cx,
            ))
            .child(div().absolute().top_0().left_0().size_full().child(area))
            .child(header)
            .children(previous)
            .children(next)
            .into_any_element()
    }

    /// The progress segments, the name of the story and the close button.
    fn header(&self, c: Colors, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let total = self.ids.len();
        let mut bar = div().flex().gap(u(6.));
        for i in 0..total {
            let state = Interaction::new(("recap-segment", i), window, cx);
            let line = div().w_full().h(u(4.)).rounded_full();
            let line = if i <= self.index {
                line.bg(c.accent)
            } else {
                line.bg(c.soft).opacity(0.4 + 0.3 * state.hover)
            };
            let label = t_with(
                "recap.slideOf",
                &[("current", (i + 1).into()), ("total", total.into())],
            );
            bar = bar.child(
                state
                    .track(div().id(("recap-segment", i)))
                    .role(Role::Button)
                    .aria_label(label)
                    .relative()
                    .flex_1()
                    .h(u(16.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(line)
                    .children(state.ring(4., cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(i, cx))),
            );
        }

        let title = t_with("recap.title", &[("year", self.year.to_string().into())]);
        let name = format!("{} · {title}", t("recap.share.footer"));
        let state = Interaction::new("recap-close", window, cx);
        let close = state
            .track(div().id("recap-close"))
            .role(Role::Button)
            .aria_label(t("recap.close"))
            .tip(t("recap.close"))
            .relative()
            .flex_none()
            .center()
            .size(u(36.))
            .rounded_full()
            .cursor_pointer()
            .text_color(c.ink)
            .child(
                scaled_layer(state.scale(1.05, 1.05))
                    .rounded_full()
                    .bg(c.panel),
            )
            .child(div().relative().child(icon(Icon::X).size(18.)))
            .children(state.ring(999., cx))
            .on_click(|_, _, cx| cx.go_back());

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .flex()
            .flex_col()
            .gap(u(12.))
            .px(u(24.))
            .pt(u(16.))
            .child(bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().type_sm().bold().wide().text_color(c.soft).child(name))
                    .child(close),
            )
    }
}

/// The arrow at a side of the stage, which leads to the slide `target`.
fn chevron(
    id: &'static str,
    forward: bool,
    target: usize,
    roomy: bool,
    c: Colors,
    window: &mut Window,
    cx: &mut Context<RecapPage>,
) -> AnyElement {
    let state = Interaction::new(id, window, cx);
    let (sign, label) = match forward {
        true => (Icon::ChevronRight, "recap.next"),
        false => (Icon::ChevronLeft, "recap.previous"),
    };
    let side = if roomy { 8. } else { 2. };
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(t(label))
        .absolute()
        .top(u(96.))
        .bottom(u(96.))
        .map(|this| match forward {
            true => this.right(u(side)),
            false => this.left(u(side)),
        })
        .w(u(if roomy { 48. } else { 36. }))
        .center()
        .rounded_full()
        .cursor_pointer()
        .text_color(mix(c.soft, c.ink, state.hover))
        .child(icon(sign).size(32.))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(target, cx)))
        .into_any_element()
}

/// Height of the main view in design pixels.
fn available_height(window: &Window, cx: &App) -> f32 {
    let all = window.viewport_size().height / upx(1., window);
    let banner = if cx.session().offline {
        OFFLINE_BANNER
    } else {
        0.
    };
    (all - TITLE_BAR - PLAYER_BAR - banner).max(0.)
}

fn gradient(palette: &RecapPalette) -> gpui::Background {
    linear_gradient(
        160.,
        linear_color_stop(theme::hex(palette.bg_from), 0.),
        linear_color_stop(theme::hex(palette.bg_to), 1.),
    )
}

fn column() -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(u(16.))
        .px(u(32.))
        .size_full()
        .text_center()
}

/// The year's name over a sentence.
fn explanation(title: String, text: String, c: Colors) -> Div {
    column()
        .child(
            div()
                .type_4xl()
                .extrabold()
                .tight()
                .text_color(c.ink)
                .child(title),
        )
        .child(
            div()
                .w_full()
                .max_w(u(448.))
                .type_lg()
                .text_color(c.soft)
                .child(text),
        )
}

fn home_button(c: Colors, window: &mut Window, cx: &mut App) -> AnyElement {
    let button = Pill {
        id: "recap-home",
        label: t("recap.backHome"),
        icon: None,
        primary: true,
        busy: false,
        disabled: false,
    };
    pill(button, c, |_, _, cx| cx.navigate(Route::Home), window, cx)
}

/// A message on the year's colors.
fn centered(
    year: i32,
    palette: &RecapPalette,
    width: f32,
    height: f32,
    children: Div,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    div()
        .relative()
        .w_full()
        .h(u(height))
        .overflow_hidden()
        .bg(gradient(palette))
        .child(pattern_background(year, width, height, false, window, cx))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .child(children),
        )
        .into_any_element()
}

impl Render for RecapPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keys do nothing unless a story is drawn.
        self.ids.clear();
        let content = if (1970..=9999).contains(&self.year) {
            let width = page_width(&self.scroll, window, cx);
            self.content(width, window, cx)
        } else {
            div()
                .p(u(24.))
                .text_color(theme::subdued())
                .child(t("recap.notFound"))
                .into_any_element()
        };
        scroll_area("recap-page", &self.scroll).child(content)
    }
}
