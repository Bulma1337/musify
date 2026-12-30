//! The dialogs that change or delete a playlist.

use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Context, Entity, Window, div};
use musify_core::i18n::{t, t_with};
use musify_core::model::Playlist;
use musify_core::provider::PlaylistChanges;
use musify_ui::*;

use crate::state::actions::{delete_playlist, update_playlist};

/// Name and description of a playlist.
struct EditForm {
    id: String,
    name: Entity<InputState>,
    description: Entity<InputState>,
    saving: bool,
    /// False once the dialog is gone: a late answer must not close another one.
    open: Rc<Cell<bool>>,
}

/// What is saved for the typed texts; nothing without a name.
fn changes(name: &str, description: &str) -> Option<PlaylistChanges> {
    let name = name.trim();
    (!name.is_empty()).then(|| PlaylistChanges {
        name: Some(name.to_owned()),
        comment: Some(description.trim().to_owned()),
        public: None,
    })
}

/// Opens the dialog with the current values of the playlist.
pub fn open_edit(playlist: &Playlist, window: &mut Window, cx: &mut App) {
    let name = text_input(playlist.name.clone(), "", window, cx);
    let description = text_input(
        playlist.comment.clone().unwrap_or_default(),
        t("playlist.descriptionPlaceholder"),
        window,
        cx,
    );
    let open = Rc::new(Cell::new(true));
    let form = cx.new(|cx: &mut Context<EditForm>| {
        for input in [&name, &description] {
            cx.subscribe_in(input, window, EditForm::on_input).detach();
        }
        EditForm {
            id: playlist.id.clone(),
            name: name.clone(),
            description: description.clone(),
            saving: false,
            open: open.clone(),
        }
    });
    let dialog = Dialog::new(t("playlist.editTitle"))
        .view(form)
        .on_close(move |_, _| open.set(false));
    open_dialog(dialog, window, cx);
    // After opening: the dialog takes the focus first.
    name.update(cx, |name, cx| name.focus(window, cx));
}

impl EditForm {
    fn on_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => self.save(window, cx),
            _ => {}
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Enter must not send the same change twice.
        if self.saving {
            return;
        }
        let typed = changes(
            &self.name.read(cx).value(),
            &self.description.read(cx).value(),
        );
        let Some(typed) = typed else { return };
        self.saving = true;
        cx.notify();

        let (form, open) = (cx.weak_entity(), self.open.clone());
        let handle = window.window_handle();
        let message = t("playlist.saved");
        update_playlist(&self.id, typed, message, cx, move |saved, cx| {
            if !saved {
                // Later: without a server this runs while the form is still being updated.
                cx.defer(move |cx| {
                    form.update(cx, |form, cx| {
                        form.saving = false;
                        cx.notify();
                    })
                    .ok();
                });
            } else if open.get() {
                handle
                    .update(cx, |_, window, cx| close_dialog(window, cx))
                    .ok();
            }
        });
    }
}

impl Render for EditForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unnamed = self.name.read(cx).value().trim().is_empty();
        let save = cx.listener(|this, _, window, cx| this.save(window, cx));
        div()
            .mt(u(16.))
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(TextField::new(t("playlist.name"), &self.name))
            .child(TextField::new(t("playlist.description"), &self.description))
            .child(
                div()
                    .mt(u(8.))
                    .flex()
                    .justify_end()
                    .gap(u(12.))
                    .child(
                        Button::new("edit-cancel", t("playlist.cancel"))
                            .ghost()
                            .on_click(|_, window, cx| close_dialog(window, cx)),
                    )
                    .child(
                        Button::new("edit-save", t("playlist.save"))
                            .loading(self.saving)
                            .disabled(unnamed)
                            .on_click(save),
                    ),
            )
    }
}

/// Asks before a playlist is deleted.
pub fn open_delete(playlist: &Playlist, window: &mut Window, cx: &mut App) {
    let title = t_with(
        "playlist.deleteTitle",
        &[("name", playlist.name.clone().into())],
    );
    let playlist = playlist.clone();
    // Not `confirm`: the text of this question is larger than a dialog's description.
    let dialog = Dialog::new(title).alert().body(move |_, _| {
        let playlist = playlist.clone();
        div()
            .child(
                div()
                    .mt(u(12.))
                    .text_color(theme::subdued())
                    .child(t("playlist.deleteBody")),
            )
            .child(
                div()
                    .mt(u(24.))
                    .flex()
                    .justify_end()
                    .gap(u(12.))
                    .child(
                        Button::new("delete-cancel", t("playlist.cancel"))
                            .ghost()
                            .on_click(|_, window, cx| close_dialog(window, cx)),
                    )
                    .child(
                        Button::new("delete-confirm", t("playlist.delete"))
                            .danger()
                            .on_click(move |_, window, cx| {
                                close_dialog(window, cx);
                                delete_playlist(&playlist, cx);
                            }),
                    ),
            )
            .into_any_element()
    });
    open_dialog(dialog, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_trimmed_and_a_name_is_needed() {
        assert_eq!(changes("  ", "text"), None);
        assert_eq!(
            changes(" Road ", "  "),
            Some(PlaylistChanges {
                name: Some("Road".into()),
                comment: Some(String::new()),
                public: None,
            })
        );
    }
}
