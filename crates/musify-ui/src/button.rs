//! Text buttons and round icon buttons.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Role, SharedString, Stateful, StyleRefinement,
    Window, div, relative,
};

use crate::controls::Spinner;
use crate::icon::{IconElement, icon};
use crate::icon_names::Icon;
use crate::motion::Interaction;
use crate::text::TypeExt as _;
use crate::theme::{self, ThemeExt as _, brighten, mix, u};
use crate::tooltip::TooltipExt as _;

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Ghost,
    Danger,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonSize {
    Sm,
    #[default]
    Md,
    Lg,
}

/// A layer behind the content that grows with `scale` without moving anything: GPUI cannot scale
/// elements. The parent must be `relative`.
pub fn scaled_layer(scale: f32) -> Div {
    let inset = relative(-(scale - 1.) / 2.);
    div()
        .absolute()
        .top(inset)
        .bottom(inset)
        .left(inset)
        .right(inset)
}

/// Pill-shaped button.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    variant: ButtonVariant,
    size: ButtonSize,
    icon: Option<IconElement>,
    loading: bool,
    disabled: bool,
    style: StyleRefinement,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            variant: ButtonVariant::Primary,
            size: ButtonSize::Md,
            icon: None,
            loading: false,
            disabled: false,
            style: StyleRefinement::default(),
            on_click: None,
        }
    }
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
    pub fn secondary(self) -> Self {
        self.variant(ButtonVariant::Secondary)
    }
    pub fn ghost(self) -> Self {
        self.variant(ButtonVariant::Ghost)
    }
    pub fn danger(self) -> Self {
        self.variant(ButtonVariant::Danger)
    }
    pub fn size(mut self, size: ButtonSize) -> Self {
        self.size = size;
        self
    }
    pub fn icon(mut self, icon: IconElement) -> Self {
        self.icon = Some(icon);
        self
    }
    /// Shows a spinner instead of the icon and disables the button.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let off = self.disabled || self.loading;
        let state = Interaction::new(self.id.clone(), window, cx);
        let accent = cx.accent();
        let bright = 1. + 0.1 * state.hover;
        let (layer, color) = match self.variant {
            ButtonVariant::Primary => (
                scaled_layer(state.scale(1.03, 0.97)).bg(accent.fill_bright(3., 1., bright)),
                accent.on,
            ),
            ButtonVariant::Secondary => (
                scaled_layer(state.scale(1.03, 0.97))
                    .border_1()
                    .border_color(mix(theme::muted(), theme::text(), state.hover)),
                theme::text(),
            ),
            ButtonVariant::Ghost => (
                scaled_layer(1.),
                mix(theme::subdued(), theme::text(), state.hover),
            ),
            ButtonVariant::Danger => (
                scaled_layer(1.).bg(brighten(theme::danger(), bright)),
                theme::black(1.),
            ),
        };
        // The whole button is drawn at half strength when off. The label must not let its own
        // surface shine through, so there it is mixed instead.
        let (layer, color) = match self.variant {
            _ if !off => (layer, color),
            ButtonVariant::Primary | ButtonVariant::Danger => {
                (layer.opacity(0.5), mix(theme::surface(), color, 0.5))
            }
            ButtonVariant::Secondary | ButtonVariant::Ghost => {
                (layer.opacity(0.5), color.opacity(0.5))
            }
        };
        let base = div().id(self.id);
        let base = if off { base } else { state.track(base) };
        let mut button = base
            .role(Role::Button)
            .aria_label(self.label.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(u(8.))
            .rounded_full()
            .bold()
            .whitespace_nowrap()
            .text_color(color)
            .map(|this| match self.size {
                ButtonSize::Sm => this.h(u(32.)).px(u(16.)).font_px(13.),
                ButtonSize::Md => this.h(u(40.)).px(u(24.)).type_sm(),
                ButtonSize::Lg => this.h(u(48.)).px(u(32.)).type_base(),
            });
        button.style().refine(&self.style);
        button
            .when(!off, |this| this.cursor_pointer())
            .child(layer.rounded_full())
            .children(state.ring(999., cx))
            .children(if self.loading {
                Some(Spinner::new(16.).into_any_element())
            } else {
                self.icon.map(IntoElement::into_any_element)
            })
            .child(div().relative().child(self.label))
            .when_some(self.on_click.filter(|_| !off), |this, on_click| {
                this.on_click(move |event, window, cx| on_click(event, window, cx))
            })
    }
}

/// Round icon-only button (player controls, toolbar actions).
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    label: SharedString,
    icon: IconElement,
    size: f32,
    active: bool,
    disabled: bool,
    tooltip: bool,
    content: Option<Box<dyn FnOnce(f32) -> AnyElement>>,
    extra: Option<AnyElement>,
    style: StyleRefinement,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    /// `label` is the accessible name and the tooltip.
    pub fn new(id: impl Into<ElementId>, name: Icon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: icon(name).size(18.),
            size: 32.,
            active: false,
            disabled: false,
            tooltip: true,
            content: None,
            extra: None,
            style: StyleRefinement::default(),
            on_click: None,
        }
    }
    /// Edge length of the button in design pixels (default 32).
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
    /// Changes the icon: size (default 18), stroke, filled …
    pub fn icon(mut self, change: impl FnOnce(IconElement) -> IconElement) -> Self {
        self.icon = change(self.icon);
        self
    }
    pub fn icon_size(self, size: f32) -> Self {
        self.icon(|icon| icon.size(size))
    }
    /// Lit in the accent color.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    /// Draws something else instead of the icon; it gets the scale of the moment.
    pub fn content<E: IntoElement>(mut self, draw: impl FnOnce(f32) -> E + 'static) -> Self {
        self.content = Some(Box::new(|scale| draw(scale).into_any_element()));
        self
    }
    /// Something drawn over the icon, for example the dot of a badge.
    pub fn overlay(mut self, extra: impl IntoElement) -> Self {
        self.extra = Some(extra.into_any_element());
        self
    }
    pub fn no_tooltip(mut self) -> Self {
        self.tooltip = false;
        self
    }
    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }
}

impl Styled for IconButton {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let accent = cx.accent();
        let (rest, hovered) = if self.active {
            (accent.base, accent.hover)
        } else {
            (theme::subdued(), theme::text())
        };
        let base = div().id(self.id);
        let base: Stateful<Div> = if self.disabled {
            base
        } else {
            state.track(base)
        };
        let mut button = base
            .role(Role::Button)
            .aria_label(self.label.clone())
            .relative()
            .flex_none()
            .center()
            .size(u(self.size))
            .rounded_full()
            .text_color(mix(rest, hovered, state.hover));
        button.style().refine(&self.style);
        button
            .when(self.disabled, |this| this.opacity(0.4))
            .when(!self.disabled, |this| this.cursor_pointer())
            .when(self.tooltip, |this| this.tip(self.label))
            .children(state.ring(999., cx))
            .child(match self.content {
                Some(draw) => draw(state.scale(1.05, 0.9)),
                None => self.icon.scale(state.scale(1.05, 0.9)).into_any_element(),
            })
            .children(self.extra)
            .when_some(
                self.on_click.filter(|_| !self.disabled),
                |this, on_click| {
                    this.on_click(move |event, window, cx| on_click(event, window, cx))
                },
            )
    }
}
