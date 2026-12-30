//! Dialogs in the middle of the window.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Context, FocusHandle, MouseButton, Role, SharedString, Window, div,
    px,
};
use gpui_component::FocusTrapElement as _;

use crate::button::{Button, ButtonVariant};
use crate::motion::pop_in;
use crate::overlay::{Overlays, overlays, restore_focus};
use crate::scroll::{Scroll, scroll_area};
use crate::text::TypeExt as _;
use crate::theme::{self, shadow, u, upx};

type Body = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// What a dialog shows. Open it with [`open_dialog`].
pub struct Dialog {
    title: SharedString,
    description: Option<SharedString>,
    width: f32,
    body: Body,
    dismissable: bool,
    on_close: Option<OnClose>,
}

impl Dialog {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            width: 480.,
            body: Rc::new(|_, _| div().into_any_element()),
            dismissable: true,
            on_close: None,
        }
    }
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }
    /// 640 instead of 480 pixels.
    pub fn wide(mut self) -> Self {
        self.width = 640.;
        self
    }
    /// The content below title and description, as a view with its own state.
    pub fn view(self, view: impl Into<AnyView>) -> Self {
        let view = view.into();
        self.body(move |_, _| view.clone().into_any_element())
    }
    pub fn body(mut self, body: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.body = Rc::new(body);
        self
    }
    /// A click beside it does not close it; Escape does.
    pub fn alert(mut self) -> Self {
        self.dismissable = false;
        self
    }
    /// Runs however the dialog closes.
    pub fn on_close(mut self, on: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(on));
        self
    }
}

pub(crate) struct OpenDialog {
    id: usize,
    dialog: Dialog,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    scroll: Scroll,
}

/// Shows a dialog above everything else. Its first control gets the focus (in questions that is
/// "Cancel"); focus a field of your own afterwards if it should have it instead.
pub fn open_dialog(dialog: Dialog, window: &mut Window, cx: &mut App) {
    crate::menu::close_menu(window, cx);
    let previous = window.focused(cx);
    let focus = cx.focus_handle();
    let own = focus.clone();
    overlays(cx).update(cx, |overlays, cx| {
        overlays.next_id += 1;
        overlays.dialogs.push(OpenDialog {
            id: overlays.next_id,
            dialog,
            focus,
            previous,
            scroll: Scroll::new(),
        });
        cx.notify();
    });
    own.focus(window, cx);
    // Its controls exist once it has been drawn.
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            if own.is_focused(window) {
                window.focus_next(cx);
                if !own.contains_focused(window, cx) {
                    own.focus(window, cx);
                }
            }
        });
    });
}

/// Closes the topmost dialog.
pub fn close_dialog(window: &mut Window, cx: &mut App) {
    let closed = overlays(cx).update(cx, |overlays, cx| {
        cx.notify();
        overlays.dialogs.pop()
    });
    if let Some(closed) = closed {
        restore_focus(closed.previous, &closed.focus, window, cx);
        if let Some(on_close) = closed.dialog.on_close {
            on_close(window, cx);
        }
    }
}

/// Asks before something is done.
pub struct Confirm {
    pub title: SharedString,
    pub text: SharedString,
    pub cancel: SharedString,
    pub confirm: SharedString,
    pub danger: bool,
}

/// Shows the question; `on_confirm` runs after the dialog has closed.
pub fn confirm(
    question: Confirm,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let on_confirm = Rc::new(on_confirm);
    let (cancel, label) = (question.cancel, question.confirm);
    let variant = if question.danger {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Primary
    };
    let dialog = Dialog::new(question.title)
        .description(question.text)
        .alert()
        .body(move |_, _| {
            let on_confirm = on_confirm.clone();
            div()
                .mt(u(24.))
                .flex()
                .justify_end()
                .gap(u(12.))
                .child(
                    Button::new("confirm-cancel", cancel.clone())
                        .ghost()
                        .on_click(|_, window, cx| close_dialog(window, cx)),
                )
                .child(
                    Button::new("confirm-ok", label.clone())
                        .variant(variant)
                        .on_click(move |_, window, cx| {
                            close_dialog(window, cx);
                            on_confirm(window, cx);
                        }),
                )
                .into_any_element()
        });
    open_dialog(dialog, window, cx);
}

impl OpenDialog {
    pub(crate) fn render(&self, window: &mut Window, cx: &mut Context<Overlays>) -> AnyElement {
        let view = window.viewport_size();
        let width = upx(self.dialog.width, window).min(view.width - upx(32., window));
        let dismissable = self.dialog.dismissable;
        let body = (self.dialog.body)(window, cx);
        let content = div()
            .id(("dialog", self.id))
            .role(Role::Dialog)
            .aria_label(self.dialog.title.clone())
            .track_focus(&self.focus)
            .occlude()
            .w(width)
            .rounded(u(8.))
            .bg(theme::elevated())
            .shadow(vec![shadow(16., 48., 0.5)])
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_key_down(|event, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    window.defer(cx, close_dialog);
                }
            })
            .child(
                scroll_area(("dialog-scroll", self.id), &self.scroll)
                    .fit(view.height * 0.9)
                    .p(u(24.))
                    .child(
                        div()
                            .type_2xl()
                            .bold()
                            .tight()
                            .child(self.dialog.title.clone()),
                    )
                    .children(self.dialog.description.clone().map(|text| {
                        div()
                            .mt(u(8.))
                            .type_sm()
                            .text_color(theme::subdued())
                            .child(text)
                    }))
                    .child(body),
            )
            .focus_trap(("dialog-trap", self.id), &self.focus);
        div()
            .id(("dialog-layer", self.id))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .center()
            .min_w(px(0.))
            .bg(theme::black(0.6))
            .when(dismissable, |this| {
                this.on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.defer(cx, close_dialog);
                })
            })
            .child(pop_in(("dialog-in", self.id), div().child(content)))
            .into_any_element()
    }
}
