//! The bar at the top: logo, back and forward, home, search, downloads, settings, account and the
//! window buttons.

use std::sync::{Arc, OnceLock};

use gpui::prelude::*;
use gpui::{
    App, ClickEvent, Context, Div, ElementId, Entity, Focusable as _, Hsla, Image, ImageFormat,
    Role, SharedString, Stateful, Window, WindowControlArea, div, img, rgb,
};
use musify_core::i18n::{language, t};
use musify_ui::*;

use crate::state::{self, AppState as _, Route};

use super::account::account_button;

pub struct TitleBar {
    search: Entity<InputState>,
    /// The search text of the page as of the last frame.
    shown: String,
    language: &'static str,
}

impl TitleBar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let search = text_input("", t("nav.searchPlaceholder"), window, cx);
        cx.subscribe_in(&search, window, |this, search, event, _, cx| {
            let on_search_page = matches!(cx.route(), Route::Search(_));
            let text = search.read(cx).value().to_string();
            match event {
                InputEvent::Change => {
                    this.shown.clone_from(&text);
                    open_search(text, cx);
                }
                InputEvent::Focus if !on_search_page => open_search(text, cx),
                _ => {}
            }
            cx.notify();
        })
        .detach();
        Self {
            search,
            shown: String::new(),
            language: language(),
        }
    }

    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.focus(window, cx));
    }

    /// Going back and forward changes the text too.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = match cx.route() {
            Route::Search(text) => text.clone(),
            _ => String::new(),
        };
        if text != self.shown {
            self.shown.clone_from(&text);
            if self.search.read(cx).value().as_ref() != text {
                self.search
                    .update(cx, |search, cx| search.set_value(text, window, cx));
            }
        }
        if self.language != language() {
            self.language = language();
            self.search.update(cx, |search, cx| {
                search.set_placeholder(t("nav.searchPlaceholder"), window, cx);
            });
        }
    }

    fn search_field(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let hovered = Interaction::new("search-field", window, cx);
        let empty = self.search.read(cx).value().is_empty();
        let search = self.search.clone();
        let clear = self.search.clone();
        hovered
            .track_pointer(div().id("search"))
            .occlude()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h(u(48.))
            .items_center()
            .gap(u(12.))
            .rounded_full()
            .bg(if hovered.hovered {
                theme::highlight()
            } else {
                theme::elevated()
            })
            .px(u(16.))
            .cursor_text()
            .on_click(move |_, window, cx| {
                search.update(cx, |search, cx| search.focus(window, cx));
            })
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    window.blur(cx);
                }
            })
            .when(focused, |this| {
                this.child(
                    div()
                        .absolute()
                        .top(u(-2.))
                        .bottom(u(-2.))
                        .left(u(-2.))
                        .right(u(-2.))
                        .rounded_full()
                        .border(u(2.))
                        .border_color(theme::white(0.2)),
                )
            })
            .child(icon(Icon::Search).size(22.).color(if focused {
                theme::text()
            } else {
                theme::subdued()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_px(15.)
                    .child(TextInput::new(&self.search)),
            )
            .when(!empty, |this| {
                this.child(
                    quiet(
                        "clear-search",
                        Icon::X,
                        20.,
                        t("nav.clearSearch"),
                        window,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        clear.update(cx, |search, cx| {
                            search.set_value("", window, cx);
                            search.focus(window, cx);
                        });
                        open_search(String::new(), cx);
                    }),
                )
            })
    }
}

/// Typing changes the search page that is open; otherwise it opens one.
fn open_search(text: String, cx: &mut App) {
    if matches!(cx.route(), Route::Search(_)) {
        cx.replace_route(Route::Search(text));
    } else {
        cx.navigate(Route::Search(text));
    }
}

impl Render for TitleBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync(window, cx);
        let left = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(u(8.))
            .child(logo().mr(u(8.)))
            .child(
                step("back", Icon::ChevronLeft, t("nav.back"), window, cx)
                    .on_click(|_, _, cx| cx.go_back()),
            )
            .child(
                step("forward", Icon::ChevronRight, t("nav.forward"), window, cx)
                    .on_click(|_, _, cx| cx.go_forward()),
            );
        let home = disc(
            "home",
            t("nav.home"),
            // On the home page: the outline icon in the accent color (never a filled white house).
            (*cx.route() == Route::Home).then(|| cx.accent().base),
            |color| icon(Icon::House).size(22.).color(color).into_any_element(),
            |_, _, cx| cx.navigate(Route::Home),
            window,
            cx,
        );
        let summary = cx.services().downloads.summary(cx.server_id());
        let downloads = disc(
            "downloads",
            t("downloads.title"),
            (*cx.route() == Route::Downloads).then(theme::text),
            move |color| {
                if summary.active > 0 {
                    ProgressRing::new("downloads-ring", summary.progress as f32, 26.)
                        .into_any_element()
                } else {
                    icon(Icon::CircleArrowDown)
                        .size(22.)
                        .color(color)
                        .into_any_element()
                }
            },
            |_, _, cx| cx.navigate(Route::Downloads),
            window,
            cx,
        )
        .tip(t("downloads.title"));
        let middle = div()
            .flex()
            .w_full()
            .max_w(u(480.))
            .items_center()
            .gap(u(8.))
            .child(home)
            .child(self.search_field(window, cx))
            .child(downloads);
        let on_settings = *cx.route() == Route::Settings;
        let settings = {
            let state = Interaction::new("settings", window, cx);
            let rest = if on_settings {
                theme::text()
            } else {
                theme::subdued()
            };
            state
                .track(div().id("settings"))
                .role(Role::Button)
                .aria_label(t("settings.title"))
                .tip(t("settings.title"))
                .occlude()
                .relative()
                .mx(u(4.))
                .flex_none()
                .size(u(32.))
                .self_center()
                .center()
                .rounded_full()
                .cursor_pointer()
                .text_color(mix(rest, theme::text(), state.hover))
                .children(state.ring(999., cx))
                .child(icon(Icon::Settings).size(19.))
                .on_click(|_, _, cx| cx.navigate(Route::Settings))
        };
        bar().child(left).child(middle).child(
            div()
                .flex()
                .h_full()
                .flex_1()
                .items_start()
                .justify_end()
                .child(settings)
                .children(account_button(window, cx))
                .child(window_controls(window, cx)),
        )
    }
}

/// For the screens without navigation.
pub fn minimal(window: &mut Window, cx: &mut App) -> Div {
    bar()
        .child(div().flex().flex_1().items_center().child(logo()))
        .child(div().h_full().child(window_controls(window, cx)))
}

/// The empty bar. What lies on it must `occlude` the area behind, which moves the window.
fn bar() -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .w_full()
        .h(u(64.))
        .items_center()
        .gap(u(8.))
        .pl(u(12.))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .window_control_area(WindowControlArea::Drag),
        )
}

fn logo() -> gpui::Img {
    static LOGO: OnceLock<Arc<Image>> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        let bytes = assets::LOGO_SMALL.to_vec();
        Arc::new(Image::from_bytes(ImageFormat::Svg, bytes))
    });
    img(logo.clone()).flex_none().size(u(28.))
}

/// Back and forward: a dark disc.
fn step(
    id: &'static str,
    name: Icon,
    label: String,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let state = Interaction::new(id, window, cx);
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label)
        .occlude()
        .relative()
        .flex_none()
        .size(u(32.))
        .center()
        .rounded_full()
        .bg(theme::black(0.4))
        .cursor_pointer()
        .text_color(mix(theme::subdued(), theme::text(), state.hover))
        .children(state.ring(999., cx))
        .child(icon(name).size(20.))
}

/// A round 48-pixel button that grows a little under the pointer. `lit`: its page is open.
fn disc(
    id: &'static str,
    label: String,
    lit: Option<Hsla>,
    content: impl FnOnce(Hsla) -> gpui::AnyElement,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let state = Interaction::new(id, window, cx);
    let color = lit.unwrap_or_else(|| mix(theme::subdued(), theme::text(), state.hover));
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label)
        .occlude()
        .relative()
        .flex_none()
        .size(u(48.))
        .center()
        .cursor_pointer()
        .children(state.ring(999., cx))
        .child(
            button::scaled_layer(state.scale(1.05, 0.95))
                .rounded_full()
                .bg(theme::elevated()),
        )
        .child(div().relative().child(content(color)))
        .on_click(on_click)
}

/// An icon that only changes its color.
fn quiet(
    id: impl Into<ElementId>,
    name: Icon,
    size: f32,
    label: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let state = Interaction::new(id.clone(), window, cx);
    state
        .track(div().id(id))
        .role(Role::Button)
        .aria_label(label.into())
        .relative()
        .flex_none()
        .cursor_pointer()
        .children(state.ring(6., cx))
        .child(icon(name).size(size).color(if state.hovered {
            theme::text()
        } else {
            theme::subdued()
        }))
}

/// Minimize, maximize and close. Windows handles the clicks itself, and offers its layouts when the
/// pointer rests on the middle one.
fn window_controls(window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let maximized = window.is_maximized();
    let (middle, middle_label) = if maximized {
        (Icon::Copy, "window.restore")
    } else {
        (Icon::Square, "window.maximize")
    };
    let buttons = [
        (WindowControlArea::Min, Icon::Minus, 16., "window.minimize"),
        (WindowControlArea::Max, middle, 13., middle_label),
        (WindowControlArea::Close, Icon::X, 17., "window.close"),
    ]
    .map(|(area, name, size, label)| {
        let close = area == WindowControlArea::Close;
        let state = Interaction::new(label, window, cx);
        let (back, front) = if close {
            (rgb(0xe81123).into(), gpui::white())
        } else {
            (theme::white(0.1), theme::text())
        };
        state
            .track_pointer(div().id(label))
            .role(Role::Button)
            .aria_label(t(label))
            .occlude()
            .window_control_area(area)
            .h_full()
            .w(u(48.))
            .center()
            .bg(back.opacity(state.hover))
            .text_color(mix(theme::subdued(), front, state.hover))
            .child(icon(name).size(size).stroke(1.5))
    });
    div().flex().flex_none().h_full().children(buttons)
}
