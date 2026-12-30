//! Text fields. The editing itself (cursor, selection, clipboard, undo, IME) comes from
//! gpui-component; the look is ours.

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, Entity, SharedString, StyleRefinement, Window, div, px};
use gpui_component::input::Input;
pub use gpui_component::input::{InputEvent, InputState};

use crate::focus::{focus_marker, forget_focus};
use crate::icon::icon;
use crate::icon_names::Icon;
use crate::motion::Interaction;
use crate::text::TypeExt as _;
use crate::theme::{self, mix, u};

/// Makes the state of a text field. Subscribe to [`InputEvent`] for changes and Enter.
pub fn text_input(
    value: impl Into<SharedString>,
    placeholder: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let (value, placeholder) = (value.into(), placeholder.into());
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

/// The bare field without a frame: takes size and text style from the element around it.
#[derive(IntoElement)]
pub struct TextInput {
    state: Entity<InputState>,
    disabled: bool,
    hint: Option<SharedString>,
    /// For screen readers; the hint serves as well.
    label: Option<SharedString>,
}

impl TextInput {
    pub fn new(state: &Entity<InputState>) -> Self {
        Self {
            state: state.clone(),
            disabled: false,
            hint: None,
            label: None,
        }
    }

    fn label(mut self, label: SharedString) -> Self {
        self.label = Some(label);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl TextInput {
    /// Shown while nothing is typed, in the color of secondary text (the placeholder given to
    /// [`text_input`] is darker).
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl RenderOnce for TextInput {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let style = window.text_style();
        let empty = self.state.read(cx).value().is_empty();
        let focus = self.state.read(cx).presentation().focus_handle().clone();
        let focused = focus.is_focused(window);
        if !focused {
            forget_focus(&focus);
        }
        let label = self.label.or_else(|| self.hint.clone());
        let input = Input::new(&self.state)
            .when_some(label, |this, label| this.aria_label(label))
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .disabled(self.disabled)
            .p(px(0.))
            .w_full()
            .text_size(style.font_size);
        div()
            .relative()
            .w_full()
            .children(self.hint.filter(|_| empty).map(|hint| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .text_color(theme::subdued())
                    .child(div().min_w_0().truncate().child(hint))
            }))
            .child(input)
            .when(focused, |this| this.child(focus_marker(&focus)))
    }
}

/// Field with a label above and a hint or error below.
#[derive(IntoElement)]
pub struct TextField {
    label: SharedString,
    state: Entity<InputState>,
    hint: Option<AnyElement>,
    error: Option<SharedString>,
    /// Texts of the button that shows and hides a password.
    reveal: Option<[SharedString; 2]>,
    disabled: bool,
    style: StyleRefinement,
}

impl TextField {
    pub fn new(label: impl Into<SharedString>, state: &Entity<InputState>) -> Self {
        Self {
            label: label.into(),
            state: state.clone(),
            hint: None,
            error: None,
            reveal: None,
            disabled: false,
            style: StyleRefinement::default(),
        }
    }
    pub fn hint(mut self, hint: impl IntoElement) -> Self {
        self.hint = Some(hint.into_any_element());
        self
    }
    /// Shown instead of the hint, with a red frame.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }
    /// Adds the button that shows and hides a masked text; the texts are its names.
    pub fn revealable(
        mut self,
        show: impl Into<SharedString>,
        hide: impl Into<SharedString>,
    ) -> Self {
        self.reveal = Some([show.into(), hide.into()]);
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for TextField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The frame of a field: 44 pixels high, lighter on hover, white while it has the focus.
pub fn field_frame(
    id: impl Into<ElementId>,
    focused: bool,
    error: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Stateful<gpui::Div> {
    let id: ElementId = id.into();
    let state = Interaction::new(id.clone(), window, cx);
    let rest = if error {
        theme::danger()
    } else {
        mix(theme::muted(), theme::subdued(), state.hover)
    };
    let color = if focused { theme::text() } else { rest };
    state
        .track_pointer(div().id(id))
        .relative()
        .flex()
        .items_center()
        .h(u(44.))
        .w_full()
        .rounded(u(6.))
        .border_1()
        .border_color(color)
        .bg(theme::surface())
        .px(u(14.))
        .font_px(15.)
        .when(focused, |this| {
            // The ring of one more pixel around the border.
            this.child(
                div()
                    .absolute()
                    .top(px(-2.))
                    .bottom(px(-2.))
                    .left(px(-2.))
                    .right(px(-2.))
                    .rounded(u(7.))
                    .border_1()
                    .border_color(theme::text()),
            )
        })
}

impl RenderOnce for TextField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.state.entity_id();
        let (focused, masked) = {
            let state = self.state.read(cx);
            let look = state.presentation();
            (look.focus_handle().is_focused(window), look.is_masked())
        };
        let frame = field_frame(("field", id), focused, self.error.is_some(), window, cx);
        let toggle = self.reveal.map(|[show, hide]| {
            let state = self.state.clone();
            let eye = Interaction::new(("reveal", id), window, cx);
            eye.track_pointer(div().id(("reveal", id)))
                .aria_label(if masked { show } else { hide })
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(u(48.))
                .center()
                .cursor_pointer()
                .text_color(mix(theme::subdued(), theme::text(), eye.hover))
                .child(icon(if masked { Icon::Eye } else { Icon::EyeOff }).size(20.))
                .on_click(move |_, window, cx| {
                    state.update(cx, |state, cx| state.set_masked(!masked, window, cx));
                })
        });
        let mut field = div().flex().flex_col().gap(u(6.));
        field.style().refine(&self.style);
        field
            .child(div().type_sm().bold().child(self.label.clone()))
            .child(
                frame
                    .when(toggle.is_some(), |this| this.pr(u(48.)))
                    .child(
                        TextInput::new(&self.state)
                            .label(self.label)
                            .disabled(self.disabled),
                    )
                    .children(toggle),
            )
            .children(match (self.error, self.hint) {
                (Some(error), _) => Some(
                    div()
                        .font_px(13.)
                        .text_color(theme::danger())
                        .child(error)
                        .into_any_element(),
                ),
                (None, Some(hint)) => Some(
                    div()
                        .font_px(13.)
                        .text_color(theme::subdued())
                        .child(hint)
                        .into_any_element(),
                ),
                _ => None,
            })
    }
}
