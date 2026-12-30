//! Panel sizes, zoom and which form the window has.

use gpui::App;
use musify_core::layout::{Layout, PlayerView, PlayerViewState, WindowCommand, WindowGeometry};
use musify_ui::theme;

use super::{AppState as _, Models};

pub struct LayoutModel {
    layout: Layout,
    view: PlayerViewState,
}

impl LayoutModel {
    pub(super) fn new(layout: Layout) -> Self {
        Self {
            layout,
            view: PlayerViewState::default(),
        }
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn view(&self) -> PlayerView {
        self.view.view()
    }
}

pub(super) fn update<R>(cx: &mut App, change: impl FnOnce(&mut Layout) -> R) -> R {
    let models = cx.global::<Models>().clone();
    let (result, zoom) = models.layout.update(cx, |model, cx| {
        let old = model.layout.clone();
        let result = change(&mut model.layout);
        if model.layout != old {
            model.layout.save(&models.services.persist);
            cx.notify();
        }
        (
            result,
            (old.zoom != model.layout.zoom).then_some(model.layout.zoom),
        )
    });
    if let Some(zoom) = zoom {
        theme::set_zoom(zoom as f32, cx);
    }
    result
}

/// Remembers where the window is. Nothing is drawn again for it.
pub(super) fn remember_window(cx: &mut App, place: WindowGeometry) {
    let models = cx.global::<Models>().clone();
    models.layout.update(cx, |model, _| {
        let old = model.layout.window;
        model.layout.remember_window(model.view.view(), place);
        if model.layout.window != old {
            model.layout.save(&models.services.persist);
        }
    });
}

/// Changes the form of the window; the commands are for the window itself.
pub(super) fn change_view(
    cx: &mut App,
    change: impl FnOnce(&mut PlayerViewState, bool) -> Vec<WindowCommand>,
) -> Vec<WindowCommand> {
    let on_top = cx.layout().mini_on_top;
    let model = cx.global::<Models>().layout.clone();
    model.update(cx, |model, cx| {
        cx.notify();
        change(&mut model.view, on_top)
    })
}

/// The command for a changed "always on top", if the miniplayer is open.
pub(super) fn on_top_command(cx: &App) -> Option<WindowCommand> {
    let model = cx.global::<Models>().layout.read(cx);
    model.view.on_top_changed(model.layout.mini_on_top)
}
