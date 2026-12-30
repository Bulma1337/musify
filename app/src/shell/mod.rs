//! The window: title bar, library, page, side panel and player bar, or one of the screens before a
//! server is connected.

mod account;
mod main_view;
mod title_bar;
mod update_button;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Div, Entity, FocusHandle, KeyDownEvent, MouseButton,
    NavigationDirection, StyleRefinement, Window, deferred, div,
};
use musify_core::i18n::{t, t_with};
use musify_core::layout::{LIBRARY_COLLAPSED_WIDTH, Layout, PlayerView};
use musify_core::player::ShuffleMode;
use musify_core::provider::ErrorKind;
use musify_core::session::SessionStatus;
use musify_ui::*;

use crate::library::LibrarySidebar;
use crate::pages::ConnectServer;
use crate::panel::RightPanel;
use crate::player::{FullscreenPlayer, MiniPlayer, PlayerBar};
use crate::state::actions::with_session;
use crate::state::data::error_text;
use crate::state::{self, AppState as _};
use main_view::MainView;
use title_bar::TitleBar;

/// Narrower windows show the library as icons only and no side panel.
const WIDE: f32 = 1024.;
/// Space between the areas; the edge that changes their width lies in it.
const GAP: f32 = 8.;
const VOLUME_STEP: f64 = 0.1;

pub struct Shell {
    focus: FocusHandle,
    title_bar: Entity<TitleBar>,
    library: Entity<LibrarySidebar>,
    main: Entity<MainView>,
    panel: Entity<RightPanel>,
    player_bar: Entity<PlayerBar>,
    /// The sign-in form while it is shown, and whether it can be cancelled.
    connect: Option<(bool, Entity<ConnectServer>)>,
    fullscreen: Option<Entity<FullscreenPlayer>>,
    mini: Option<Entity<MiniPlayer>>,
    /// The Tab key was used last: Space belongs to the control it reached.
    tabbing: bool,
    /// Width of the panel when the dragging of its edge began.
    resizing: f32,
}

impl Shell {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        state::follow(cx);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // The shortcuts need something in the window to have the focus.
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx))
            .detach();
        cx.observe_window_bounds(window, |_, window, cx| {
            state::window::moved(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |_, window, cx| {
            if window.is_window_active() {
                state::look_for_remote_queue(cx);
            }
        })
        .detach();
        Self {
            focus,
            title_bar: cx.new(|cx| TitleBar::new(window, cx)),
            library: cx.new(|cx| LibrarySidebar::new(window, cx)),
            main: cx.new(MainView::new),
            panel: cx.new(|cx| RightPanel::new(window, cx)),
            player_bar: cx.new(|cx| PlayerBar::new(window, cx)),
            connect: None,
            fullscreen: None,
            mini: None,
            tabbing: false,
            resizing: 0.,
        }
    }

    fn shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if key == "tab" {
            self.tabbing = true;
        }
        if overlay::is_open(cx) || cx.session().status != SessionStatus::Ready {
            return;
        }
        let contexts = window.context_stack();
        let typing = contexts.iter().any(|context| context.contains("Input"));
        let ctrl = modifiers.control && !modifiers.alt;
        match key {
            "k" | "l" if ctrl && !modifiers.shift => {
                self.title_bar
                    .update(cx, |title_bar, cx| title_bar.focus_search(window, cx));
            }
            "=" | "+" if ctrl => cx.update_layout(Layout::zoom_in),
            "-" if ctrl => cx.update_layout(Layout::zoom_out),
            "0" if ctrl => cx.update_layout(|layout| layout.set_zoom(1.)),
            "left" if modifiers.alt && !modifiers.control => cx.go_back(),
            "right" if modifiers.alt && !modifiers.control => cx.go_forward(),
            _ if typing => return,
            "space" if !modifiers.modified() && !self.tabbing => {
                if !event.is_held {
                    cx.update_player(|player| player.toggle_play());
                }
            }
            "right" if ctrl => cx.update_player(|player| player.next()),
            "left" if ctrl => cx.update_player(|player| player.previous()),
            "up" | "down" if ctrl => {
                let step = if key == "up" {
                    VOLUME_STEP
                } else {
                    -VOLUME_STEP
                };
                cx.update_player(|player| player.set_volume(player.volume().level + step));
            }
            "s" if ctrl => cx.update_player(|player| {
                let off = player.queue().shuffle() == ShuffleMode::Off;
                player.set_shuffle(if off {
                    ShuffleMode::Shuffle
                } else {
                    ShuffleMode::Off
                });
            }),
            "r" if ctrl => cx.update_player(|player| player.cycle_repeat()),
            _ => return,
        }
        // Not a click on the button that was used last.
        window.prevent_default();
        cx.stop_propagation();
    }

    /// The edge between two panels. `set` gets the new width while it is dragged.
    fn resize_handle(
        &self,
        id: &'static str,
        width: f32,
        direction: f32,
        set: fn(&mut Layout, f64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let state = Interaction::new(id, window, cx);
        let drag = DragArea::new(id, window, cx);
        let lit = if drag.dragging { 1. } else { state.hover };
        let on_drag = cx.listener(move |this, event: &DragEvent, window, cx| {
            if event.phase == DragPhase::Start {
                this.resizing = width;
            }
            let moved = (event.position.x - event.origin.x) / upx(1., window);
            if event.phase == DragPhase::Move {
                cx.update_layout(|layout| {
                    set(layout, f64::from(this.resizing + moved * direction))
                });
            }
        });
        state
            .track_pointer(div().id(id))
            .relative()
            .flex_none()
            .w(u(8.))
            .h_full()
            .cursor_col_resize()
            .child(
                div()
                    .absolute()
                    .top(u(8.))
                    .bottom(u(8.))
                    .left(u(3.5))
                    .w(u(1.))
                    .bg(theme::subdued().opacity(0.6 * lit)),
            )
            .child(drag.element(move |event, window, cx| on_drag(event, window, cx)))
    }

    /// Title bar, panels and player bar.
    fn app(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let layout = cx.layout().clone();
        let Widths {
            library: library_width,
            right: right_width,
            ..
        } = widths(window, cx);
        let library_edge = self.resize_handle(
            "library-edge",
            library_width,
            1.,
            Layout::set_library_width,
            window,
            cx,
        );
        let right_edge = layout.right_panel.is_some().then(|| {
            self.resize_handle(
                "panel-edge",
                layout.right_width as f32,
                -1.,
                Layout::set_right_width,
                window,
                cx,
            )
        });
        let row = div()
            .flex()
            .flex_1()
            .min_h_0()
            .px(u(8.))
            .child(
                div()
                    .flex_none()
                    .w(u(library_width))
                    .h_full()
                    .child(region(&self.library, window)),
            )
            .child(library_edge)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(region(&self.main, window)),
            )
            .children(right_edge)
            .when(right_width > 0., |row| {
                row.child(
                    div()
                        .flex_none()
                        .w(u(right_width))
                        .h_full()
                        .child(region(&self.panel, window)),
                )
            });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .h(u(64.))
                    .child(region(&self.title_bar, window)),
            )
            .children(cx.session().offline.then(|| offline_banner(cx)))
            .child(row)
            .child(self.player_bar.clone())
    }

    /// The sign-in form; `cancel`: it was opened from the running app.
    fn connect(&mut self, cancel: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let form = match &self.connect {
            Some((shown, form)) if *shown == cancel => form.clone(),
            _ => {
                let form = cx.new(|cx| ConnectServer::new(cancel, window, cx));
                self.connect = Some((cancel, form.clone()));
                form
            }
        };
        standalone(window, cx).child(div().flex_1().min_h_0().child(form))
    }

    fn status_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let session = cx.session();
        let server = session.active_server().cloned();
        let centered = div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(u(16.))
            .text_color(theme::subdued());
        let content = if session.status == SessionStatus::Error {
            let text = session.error.as_ref().map(error_text).unwrap_or_default();
            let buttons = div()
                .flex()
                .gap(u(12.))
                .child(
                    Button::new("retry", t("app.retry"))
                        .on_click(|_, _, cx| with_session(cx, |session| session.reconnect())),
                )
                .children(server.map(|server| {
                    Button::new("other-server", t("app.signOut"))
                        .secondary()
                        .on_click(move |_, _, cx| {
                            let id = server.id.clone();
                            with_session(cx, move |session| session.remove_server(&id));
                        })
                }));
            centered
                .child(
                    div()
                        .max_w(u(448.))
                        .text_center()
                        .text_color(theme::text())
                        .child(text),
                )
                .child(buttons)
        } else {
            let connecting = session.status == SessionStatus::Connecting;
            centered.child(Spinner::new(32.)).children(
                server
                    .filter(|_| connecting)
                    .map(|server| t_with("app.connecting", &[("server", server.name.into())])),
            )
        };
        standalone(window, cx).child(content)
    }

    fn screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let session = cx.session();
        let wrong_login = session
            .error
            .as_ref()
            .is_some_and(|error| error.kind == ErrorKind::Auth);
        let status = session.status;
        let connect = match status {
            _ if session.adding => Some(true),
            SessionStatus::SignedOut => Some(false),
            SessionStatus::Error if wrong_login => Some(false),
            _ => None,
        };
        if let Some(cancel) = connect {
            return self.connect(cancel, window, cx);
        }
        self.connect = None;
        if status != SessionStatus::Ready {
            return self.status_screen(window, cx);
        }
        let view = cx.player_view();
        if view != PlayerView::Mini {
            self.mini = None;
        }
        if view != PlayerView::Fullscreen {
            self.fullscreen = None;
        }
        match view {
            PlayerView::Shell => self.app(window, cx),
            PlayerView::Fullscreen => {
                let player = self
                    .fullscreen
                    .get_or_insert_with(|| cx.new(|cx| FullscreenPlayer::new(window, cx)))
                    .clone();
                div().size_full().child(player)
            }
            PlayerView::Mini => {
                let player = self
                    .mini
                    .get_or_insert_with(|| cx.new(|cx| MiniPlayer::new(window, cx)))
                    .clone();
                div().size_full().child(player)
            }
        }
    }
}

/// A part of the window that is drawn anew only when something it shows has changed. The toolkit
/// leaves such kept parts out of what screen readers get, so nothing is kept while one listens.
fn region<V: Render>(view: &Entity<V>, window: &Window) -> AnyElement {
    if window.is_a11y_active() {
        return div().size_full().child(view.clone()).into_any_element();
    }
    let full = StyleRefinement::default().size_full();
    view.clone().cached(full).into_any_element()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let screen = self.screen(window, cx);
        div()
            .id("shell")
            .track_focus(&self.focus)
            .size_full()
            .bg(theme::backdrop())
            .text_color(theme::text())
            .font_family(theme::FONT)
            .type_px(14., 21.)
            .capture_key_down(cx.listener(Self::shortcut))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.tabbing = false;
                tooltip::pressed(cx);
            }))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                |_, _, cx| cx.go_back(),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                |_, _, cx| cx.go_forward(),
            )
            .child(screen)
            .child(overlay::layer(cx))
    }
}

/// Widths of the three areas in design pixels; `right` is 0 without a side panel.
struct Widths {
    library: f32,
    main: f32,
    right: f32,
}

fn widths(window: &Window, cx: &App) -> Widths {
    let layout = cx.layout();
    let all = window.viewport_size().width / upx(1., window);
    let narrow = all < WIDE;
    let library = if layout.library_collapsed || narrow {
        LIBRARY_COLLAPSED_WIDTH
    } else {
        layout.library_width
    } as f32;
    let open = layout.right_panel.is_some();
    let right = if open && !narrow {
        layout.right_width as f32
    } else {
        0.
    };
    let gaps = if open { 4. * GAP } else { 3. * GAP };
    Widths {
        library,
        main: (all - gaps - library - right).max(0.),
        right,
    }
}

/// Width of the main view in design pixels. Known before anything is laid out, so pages can choose
/// their columns and sizes by it.
pub fn main_width(window: &Window, cx: &App) -> f32 {
    widths(window, cx).main
}

/// A screen of its own, with nothing but the logo and the window buttons in the title bar.
fn standalone(window: &mut Window, cx: &mut App) -> Div {
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(title_bar::minimal(window, cx))
}

/// While the server can't be reached; reconnecting happens by itself.
fn offline_banner(cx: &App) -> impl IntoElement + use<> {
    let reconnecting = cx.session().reconnecting;
    let label = if reconnecting {
        "downloads.offline.reconnecting"
    } else {
        "downloads.offline.reconnect"
    };
    div()
        .mx(u(8.))
        .mb(u(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(u(12.))
        .rounded(u(8.))
        .bg(theme::warning().opacity(0.15))
        .px(u(16.))
        .py(u(8.))
        .type_sm()
        .child(icon(Icon::WifiOff).size(18.).color(theme::warning()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(t("downloads.offline.banner")),
        )
        .child(
            Button::new("reconnect", t(label))
                .secondary()
                .size(ButtonSize::Sm)
                .loading(reconnecting)
                .on_click(|_, _, cx| with_session(cx, |session| session.retry_now())),
        )
}

/// Covers the corners of an area with the color around it: GPUI clips to rectangles only. The last
/// child of a `relative` parent; drawn above sticky headers.
pub fn rounded_corners(radius: f32) -> impl IntoElement {
    // The inner edge of a border is rounded by the radius minus its width.
    let width = radius / 2.;
    deferred(
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top(u(-width))
                    .bottom(u(-width))
                    .left(u(-width))
                    .right(u(-width))
                    .rounded(u(radius + width))
                    .border(u(width))
                    .border_color(theme::backdrop()),
            ),
    )
    .with_priority(50)
}
