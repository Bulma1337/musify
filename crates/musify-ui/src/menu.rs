//! Context menus, drop-down menus, choice boxes and popovers.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Bounds, Context, ElementId, FocusHandle, Hsla, KeyDownEvent,
    MouseButton, Pixels, Role, SharedString, StyleRefinement, Task, Window, div, px,
};

use crate::icon::{IconElement, icon};
use crate::icon_names::Icon;
use crate::motion::{Interaction, pop_in};
use crate::overlay::{Anchor, Overlays, Probe, overlays, restore_focus};
use crate::scroll::{Scroll, scroll_area};
use crate::text::TypeExt as _;
use crate::theme::{self, ThemeExt as _, mix, shadow, u, upx};
use crate::tooltip::TooltipExt as _;

type OnSelect = Rc<dyn Fn(&mut Window, &mut App)>;
type RenderCustom = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// One entry that can be chosen, or that opens a submenu.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    detail: Option<SharedString>,
    icon: Option<IconElement>,
    trailing: Option<IconElement>,
    color: Option<Hsla>,
    tip: Option<SharedString>,
    disabled: bool,
    on_select: Option<OnSelect>,
    submenu: Option<Menu>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            detail: None,
            icon: None,
            trailing: None,
            color: None,
            tip: None,
            disabled: false,
            on_select: None,
            submenu: None,
        }
    }
    /// Icon in front; 16 pixels unless it has another size.
    pub fn icon(mut self, icon: IconElement) -> Self {
        self.icon = Some(icon);
        self
    }
    /// A second, smaller line.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    /// Shows a check mark at the end.
    pub fn checked(mut self, checked: bool, cx: &App) -> Self {
        self.trailing = checked.then(|| icon(Icon::Check).color(cx.accent().base));
        self
    }
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }
    /// Tooltip, for example why the entry is disabled.
    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn on_select(mut self, on: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(on));
        self
    }
    pub fn submenu(mut self, menu: Menu) -> Self {
        self.submenu = Some(menu);
        self
    }
    /// Shows an arrow at the end, for an entry with a submenu.
    pub fn arrow(mut self) -> Self {
        self.trailing = Some(icon(Icon::ChevronRight));
        self
    }
}

#[derive(Clone)]
enum Entry {
    Item(Box<MenuItem>),
    Separator,
    Label(SharedString),
    Custom(RenderCustom),
}

/// The entries of a menu, from top to bottom.
#[derive(Clone, Default)]
pub struct Menu {
    entries: Vec<Entry>,
    width: Option<Pixels>,
    compact: bool,
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(Box::new(item)));
        self
    }
    pub fn items(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.entries
            .extend(items.into_iter().map(|item| Entry::Item(Box::new(item))));
        self
    }
    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }
    /// A small heading above the entries that follow.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Label(label.into()));
        self
    }
    /// Anything that cannot be chosen.
    pub fn custom(
        mut self,
        render: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.entries.push(Entry::Custom(Rc::new(render)));
        self
    }
    /// Adds what the function adds, for optional parts.
    pub fn with(self, add: impl FnOnce(Self) -> Self) -> Self {
        add(self)
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn selectable(&self, index: usize) -> Option<&MenuItem> {
        match self.entries.get(index) {
            Some(Entry::Item(item)) if !item.disabled => Some(item),
            _ => None,
        }
    }

    /// The next entry that can be chosen, `step` = 1 or -1, going around the ends.
    fn next(&self, from: Option<usize>, step: isize) -> Option<usize> {
        let count = self.entries.len() as isize;
        let start = from.map_or(if step > 0 { -1 } else { count }, |from| from as isize);
        (1..=count)
            .map(|i| (start + step * i).rem_euclid(count) as usize)
            .find(|&index| self.selectable(index).is_some())
    }

    /// The next entry that begins with this letter.
    fn find(&self, from: Option<usize>, letter: &str) -> Option<usize> {
        let count = self.entries.len();
        let start = from.map_or(0, |from| from + 1);
        (0..count).map(|i| (start + i) % count).find(|&index| {
            self.selectable(index)
                .is_some_and(|item| item.label.to_lowercase().starts_with(letter))
        })
    }
}

/// One open level: the menu itself or a submenu.
struct Level {
    menu: Menu,
    highlighted: Option<usize>,
    anchor: Anchor,
    scroll: Scroll,
    size: Probe,
    /// Where each entry was drawn.
    entries: Vec<Probe>,
}

impl Level {
    fn new(menu: Menu, anchor: Anchor) -> Self {
        Self {
            highlighted: None,
            anchor,
            scroll: Scroll::new(),
            size: Probe::default(),
            entries: menu.entries.iter().map(|_| Probe::default()).collect(),
            menu,
        }
    }

    fn highlight(&mut self, index: Option<usize>) {
        self.highlighted = index;
        if let Some(bounds) = index.map(|index| self.entries[index].bounds()) {
            let origin = self.scroll.viewport().top() - px(self.scroll.top());
            let (top, bottom) = (bounds.top() - origin, bounds.bottom() - origin);
            self.scroll.reveal(top / px(1.), bottom / px(1.));
        }
    }
}

enum Content {
    Levels(Vec<Level>),
    Popover {
        view: AnyView,
        anchor: Anchor,
        size: Probe,
    },
}

pub(crate) struct OpenMenu {
    id: usize,
    content: Content,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    /// Opens a submenu after the pointer has rested on its entry.
    hover: Option<Task<()>>,
}

fn open(content: Content, focus: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    close_menu(window, cx);
    let previous = window.focused(cx);
    let focus = focus.unwrap_or_else(|| cx.focus_handle());
    let own = focus.clone();
    overlays(cx).update(cx, |overlays, cx| {
        overlays.next_id += 1;
        overlays.menu = Some(OpenMenu {
            id: overlays.next_id,
            content,
            focus,
            previous,
            hover: None,
        });
        cx.notify();
    });
    own.focus(window, cx);
}

/// Opens a menu; an open one closes.
pub fn open_menu(menu: Menu, anchor: Anchor, window: &mut Window, cx: &mut App) {
    if !menu.is_empty() {
        open(
            Content::Levels(vec![Level::new(menu, anchor)]),
            None,
            window,
            cx,
        );
    }
}

/// Opens a small panel of its own beside something. It closes with a click elsewhere or Escape.
pub fn open_popover(view: impl Into<AnyView>, anchor: Anchor, window: &mut Window, cx: &mut App) {
    let content = Content::Popover {
        view: view.into(),
        anchor,
        size: Probe::default(),
    };
    open(content, None, window, cx);
}

/// Closes the open menu or popover.
pub fn close_menu(window: &mut Window, cx: &mut App) {
    let menu = overlays(cx).update(cx, |overlays, cx| {
        cx.notify();
        overlays.menu.take()
    });
    if let Some(menu) = menu {
        restore_focus(menu.previous, &menu.focus, window, cx);
    }
}

impl Overlays {
    fn levels(&mut self) -> Option<&mut Vec<Level>> {
        match self.menu.as_mut().map(|menu| &mut menu.content) {
            Some(Content::Levels(levels)) => Some(levels),
            _ => None,
        }
    }

    /// Opens the submenu of the highlighted entry of the innermost level, if it has one.
    fn open_submenu(&mut self, level: usize, with_keyboard: bool) -> bool {
        let Some(levels) = self.levels() else {
            return false;
        };
        levels.truncate(level + 1);
        let Some(parent) = levels.get(level) else {
            return false;
        };
        let Some(index) = parent.highlighted else {
            return false;
        };
        let Some(menu) = parent
            .menu
            .selectable(index)
            .and_then(|item| item.submenu.clone())
        else {
            return false;
        };
        let bounds = parent.entries[index].bounds();
        let mut opened = Level::new(menu, Anchor::Beside { bounds });
        if with_keyboard {
            opened.highlighted = opened.menu.next(None, 1);
        }
        levels.push(opened);
        true
    }

    fn pointer_on(&mut self, level: usize, index: usize, cx: &mut Context<Self>) {
        let Some(levels) = self.levels() else { return };
        let Some(current) = levels.get_mut(level) else {
            return;
        };
        let enabled = current.menu.selectable(index).is_some();
        if current.highlighted == Some(index) {
            return;
        }
        current.highlighted = enabled.then_some(index);
        let submenu = current
            .menu
            .selectable(index)
            .is_some_and(|item| item.submenu.is_some());
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            this.update(cx, |this, cx| {
                if submenu {
                    this.open_submenu(level, false);
                } else if let Some(levels) = this.levels() {
                    levels.truncate(level + 1);
                }
                cx.notify();
            })
            .ok();
        });
        if let Some(menu) = &mut self.menu {
            menu.hover = Some(task);
        }
        cx.notify();
    }

    fn choose(&mut self, level: usize, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(levels) = self.levels() else { return };
        let Some(item) = levels
            .get(level)
            .and_then(|level| level.menu.selectable(index))
        else {
            return;
        };
        if item.submenu.is_some() {
            levels[level].highlighted = Some(index);
            self.open_submenu(level, false);
            cx.notify();
            return;
        }
        let on_select = item.on_select.clone();
        // Closed first: the entry may open a dialog, which takes the focus.
        window.defer(cx, move |window, cx| {
            close_menu(window, cx);
            if let Some(on_select) = on_select {
                on_select(window, cx);
            }
        });
    }

    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" || key == "tab" {
            cx.stop_propagation();
            window.defer(cx, close_menu);
            return;
        }
        let Some(levels) = self.levels() else { return };
        cx.stop_propagation();
        let depth = levels.len() - 1;
        let level = &mut levels[depth];
        match key {
            "down" => level.highlight(level.menu.next(level.highlighted, 1)),
            "up" => level.highlight(level.menu.next(level.highlighted, -1)),
            "home" => level.highlight(level.menu.next(None, 1)),
            "end" => level.highlight(level.menu.next(None, -1)),
            "left" if depth > 0 => {
                levels.pop();
            }
            "right" => {
                self.open_submenu(depth, true);
            }
            "enter" | "space" => {
                if !self.open_submenu(depth, true)
                    && let Some(index) = self.levels().and_then(|levels| levels[depth].highlighted)
                {
                    self.choose(depth, index, window, cx);
                }
            }
            key if key.chars().count() == 1 && !event.keystroke.modifiers.control => {
                let found = level.menu.find(level.highlighted, &key.to_lowercase());
                if found.is_some() {
                    level.highlight(found);
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

/// The look shared by menus and popovers.
fn panel() -> gpui::Div {
    div()
        .rounded(u(6.))
        .bg(theme::elevated())
        .type_sm()
        .text_color(theme::text())
        .shadow(vec![shadow(16., 24., 0.3), shadow(6., 8., 0.2)])
}

impl OpenMenu {
    pub(crate) fn render(&self, window: &mut Window, cx: &mut Context<Overlays>) -> AnyElement {
        let panels: Vec<AnyElement> = match &self.content {
            Content::Levels(levels) => (0..levels.len())
                .map(|depth| self.render_level(&levels[depth], depth, window, cx))
                .collect(),
            Content::Popover { view, anchor, size } => {
                vec![self.placed(
                    "popover",
                    *anchor,
                    size,
                    panel().child(view.clone()),
                    window,
                )]
            }
        };
        div()
            .id(("menu-layer", self.id))
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .occlude()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Overlays::menu_key))
            .on_any_mouse_down(|_, window, cx| {
                cx.stop_propagation();
                window.defer(cx, close_menu);
            })
            .children(panels)
            .into_any_element()
    }

    /// Puts a panel at its anchor. Its size is known from the second frame on; until then it is
    /// invisible.
    fn placed(
        &self,
        name: &'static str,
        anchor: Anchor,
        size: &Probe,
        panel: gpui::Div,
        window: &Window,
    ) -> AnyElement {
        let known = size.bounds().size;
        let at = anchor.place(known, window);
        let panel = panel
            .id((name, self.id))
            .relative()
            .occlude()
            .child(size.watch())
            // Clicks inside do not close it.
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation());
        div()
            .absolute()
            .left(at.x)
            .top(at.y)
            .when(known.width <= px(0.), |this| this.invisible())
            .child(pop_in((name, self.id * 1000), div().child(panel)))
            .into_any_element()
    }

    fn render_level(
        &self,
        level: &Level,
        depth: usize,
        window: &mut Window,
        cx: &mut Context<Overlays>,
    ) -> AnyElement {
        let height = window.viewport_size().height;
        let rows: Vec<AnyElement> = level
            .menu
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| match entry {
                Entry::Separator => div()
                    .my(u(4.))
                    .h(px(1.))
                    .bg(theme::divider())
                    .into_any_element(),
                Entry::Label(label) => div()
                    .px(u(12.))
                    .py(u(4.))
                    .type_xs()
                    .text_color(theme::subdued())
                    .child(label.clone())
                    .into_any_element(),
                Entry::Custom(render) => render(window, cx),
                Entry::Item(item) => {
                    let lit = level.highlighted == Some(index);
                    div()
                        .id(("menu-item", depth * 10_000 + index))
                        .role(Role::MenuItem)
                        .aria_label(item.label.clone())
                        .relative()
                        .child(level.entries[index].element())
                        .flex()
                        .items_center()
                        .gap(u(12.))
                        .h(u(if level.menu.compact { 32. } else { 40. }))
                        .px(u(12.))
                        .rounded(u(4.))
                        .when(lit, |this| this.bg(theme::highlight()))
                        .when(item.disabled, |this| this.opacity(0.4))
                        .when_some(item.color, |this, color| this.text_color(color))
                        .when_some(item.tip.clone(), |this, tip| this.tip(tip))
                        .children(item.icon)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(item.label.clone()))
                                .children(item.detail.clone().map(|detail| {
                                    div()
                                        .truncate()
                                        .type_xs()
                                        .text_color(theme::subdued())
                                        .child(detail)
                                })),
                        )
                        .children(item.trailing)
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            this.pointer_on(depth, index, cx);
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose(depth, index, window, cx);
                        }))
                        .into_any_element()
                }
            })
            .collect();
        let share = if depth > 0 { 0.6 } else { 0.9 };
        let panel = panel()
            .when_none(&level.menu.width, |this| this.min_w(u(220.)).max_w(u(340.)))
            .when_some(level.menu.width, |this, width| this.w(width))
            .child(
                scroll_area(("menu-scroll", depth), &level.scroll)
                    .fit(height * share)
                    .p(u(4.))
                    .children(rows),
            );
        let name = if depth == 0 { "menu" } else { "submenu" };
        self.placed(name, level.anchor, &level.size, panel, window)
    }
}

/// A choice box: shows the chosen entry and opens the others below it.
#[derive(IntoElement)]
pub struct Select {
    id: ElementId,
    label: SharedString,
    chosen: SharedString,
    outlined: bool,
    soft_arrow: bool,
    menu: Rc<dyn Fn(&App) -> Menu>,
    style: StyleRefinement,
}

/// `menu` makes the entries when the box is opened; mark the chosen one with
/// [`MenuItem::checked`].
pub fn select(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: impl Into<SharedString>,
    menu: impl Fn(&App) -> Menu + 'static,
) -> Select {
    Select {
        id: id.into(),
        label: label.into(),
        chosen: chosen.into(),
        outlined: false,
        soft_arrow: false,
        menu: Rc::new(menu),
        style: StyleRefinement::default(),
    }
}

impl Select {
    /// With a border on the surface color instead of a filled box.
    pub fn outlined(mut self) -> Self {
        self.outlined = true;
        self
    }

    /// With a dimmed arrow.
    pub fn soft_arrow(mut self) -> Self {
        self.soft_arrow = true;
        self
    }
}

impl Styled for Select {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = Interaction::new(self.id.clone(), window, cx);
        let probe = Probe::new(self.id.clone(), window, cx);
        let menu = self.menu;
        let soft_arrow = self.soft_arrow;
        let bounds = probe.clone();
        let mut field = state
            .track(div().id(self.id))
            .role(Role::ComboBox)
            .aria_label(self.label)
            .relative()
            .flex()
            .items_center()
            .gap(u(8.))
            .h(u(40.))
            .px(u(12.))
            .rounded(u(6.))
            .type_sm()
            .text_color(theme::text())
            .cursor_pointer()
            .map(|this| {
                if self.outlined {
                    this.border_1()
                        .border_color(mix(theme::muted(), theme::subdued(), state.hover))
                        .bg(theme::surface())
                } else {
                    this.bg(mix(theme::highlight(), theme::press(), state.hover))
                }
            });
        field.style().refine(&self.style);
        field
            .child(probe.element())
            .children(state.ring(6., cx))
            .child(div().flex_1().min_w_0().truncate().child(self.chosen))
            .child(
                icon(Icon::ChevronDown)
                    .size(16.)
                    .when(soft_arrow, |icon| icon.color(theme::subdued())),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| {
                let bounds: Bounds<Pixels> = bounds.bounds();
                let mut menu = menu(cx);
                menu.width = Some(bounds.size.width.max(upx(160., window)));
                menu.compact = true;
                let anchor = Anchor::Below {
                    bounds,
                    end: false,
                    gap: 2.,
                };
                open_menu(menu, anchor, window, cx);
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyboard_skips_what_cannot_be_chosen() {
        let menu = Menu::new()
            .label("Heading")
            .item(MenuItem::new("Alpha"))
            .separator()
            .item(MenuItem::new("Beta").disabled(true))
            .item(MenuItem::new("Bravo"));
        assert_eq!(menu.next(None, 1), Some(1));
        assert_eq!(menu.next(Some(1), 1), Some(4));
        assert_eq!(menu.next(Some(4), 1), Some(1));
        assert_eq!(menu.next(None, -1), Some(4));
        assert_eq!(menu.find(Some(1), "b"), Some(4));
        assert_eq!(menu.find(None, "z"), None);
        assert_eq!(Menu::new().separator().next(None, 1), None);
    }
}
