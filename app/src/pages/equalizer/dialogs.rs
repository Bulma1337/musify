//! The dialogs of the presets: name, delete, share as text and the AutoEQ import.

use std::io::Read as _;
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, ClipboardItem, Context, Div, Entity, PathPromptOptions, SharedString, Window, div, px,
};
use gpui_component::input::{Textarea, TextareaState};
use musify_core::equalizer::actions::{
    delete_preset, import_auto_eq, import_presets, rename_preset, save_current_as_preset,
    snapshot_dsp,
};
use musify_core::equalizer::presets_io::{MAX_PRESET_NAME, serialize_preset};
use musify_core::i18n::{t, t_with};
use musify_ui::*;

use crate::state::AppState as _;
use crate::state::actions::change_equalizer;

/// Larger files are no equalizer profiles and would stall the text field.
const MAX_PROFILE_BYTES: u64 = 1024 * 1024;
const PROFILE_EXAMPLE: &str = "Preamp: -6.2 dB\nFilter 1: ON PK Fc 105 Hz Gain -2.3 dB Q 0.70";

type Submit = Rc<dyn Fn(String, &mut App)>;

/// The name that is saved for a typed text: trimmed, not too long, not empty.
fn preset_name(typed: &str) -> Option<String> {
    let name: String = typed.trim().chars().take(MAX_PRESET_NAME).collect();
    (!name.is_empty()).then_some(name)
}

/// The buttons at the lower right.
fn buttons() -> Div {
    div().mt(u(8.)).flex().justify_end().gap(u(12.))
}

fn cancel_button(label: &str) -> Button {
    Button::new("eq-dialog-cancel", t(label))
        .ghost()
        .on_click(|_, window, cx| close_dialog(window, cx))
}

/// The prompt for "save as" and "rename".
struct NameForm {
    name: Entity<InputState>,
    confirm: SharedString,
    submit: Submit,
}

impl NameForm {
    fn on_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let typed = input.read(cx).value();
                if typed.chars().count() > MAX_PRESET_NAME {
                    let cut: String = typed.chars().take(MAX_PRESET_NAME).collect();
                    input.update(cx, |input, cx| input.set_value(cut, window, cx));
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => self.save(window, cx),
            _ => {}
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = preset_name(&self.name.read(cx).value()) else {
            return;
        };
        close_dialog(window, cx);
        (self.submit)(name, cx);
    }
}

impl Render for NameForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unnamed = preset_name(&self.name.read(cx).value()).is_none();
        let save = cx.listener(|this, _, window, cx| this.save(window, cx));
        div()
            .mt(u(16.))
            .flex()
            .flex_col()
            .gap(u(16.))
            .child(TextField::new(t("equalizer.presets.name"), &self.name))
            .child(
                buttons().child(cancel_button("equalizer.cancel")).child(
                    Button::new("eq-name-save", self.confirm.clone())
                        .disabled(unnamed)
                        .on_click(save),
                ),
            )
    }
}

fn open_name(
    title: String,
    initial: String,
    confirm: String,
    submit: Submit,
    window: &mut Window,
    cx: &mut App,
) {
    let initial: String = initial.chars().take(MAX_PRESET_NAME).collect();
    let name = text_input(initial, "", window, cx);
    let form = cx.new(|cx: &mut Context<NameForm>| {
        cx.subscribe_in(&name, window, NameForm::on_input).detach();
        NameForm {
            name: name.clone(),
            confirm: confirm.into(),
            submit,
        }
    });
    open_dialog(Dialog::new(title).view(form), window, cx);
    // After opening: the dialog takes the focus first.
    name.update(cx, |name, cx| name.focus(window, cx));
}

pub fn open_save_as(initial: String, window: &mut Window, cx: &mut App) {
    let submit: Submit = Rc::new(|name, cx| {
        change_equalizer(cx, |settings, memory| {
            save_current_as_preset(settings, memory, &name);
        });
        toast(
            t_with("equalizer.presets.saved", &[("name", name.into())]),
            cx,
        );
    });
    open_name(
        t("equalizer.presets.saveAs"),
        initial,
        t("equalizer.presets.save"),
        submit,
        window,
        cx,
    );
}

pub fn open_rename(id: String, current: String, window: &mut Window, cx: &mut App) {
    let submit: Submit = Rc::new(move |name, cx| {
        change_equalizer(cx, |settings, _| rename_preset(settings, &id, &name));
    });
    open_name(
        t("equalizer.presets.rename"),
        current,
        t("equalizer.presets.renameConfirm"),
        submit,
        window,
        cx,
    );
}

/// Asks before a custom preset is deleted. A click beside the question closes it, as before.
pub fn open_delete(id: String, name: &str, window: &mut Window, cx: &mut App) {
    let title = t_with(
        "equalizer.presets.deleteTitle",
        &[("name", name.to_owned().into())],
    );
    let dialog = Dialog::new(title)
        .description(t("equalizer.presets.deleteHint"))
        .body(move |_, _| {
            let id = id.clone();
            buttons()
                .mt(u(24.))
                .child(cancel_button("equalizer.cancel"))
                .child(
                    Button::new("eq-delete-confirm", t("equalizer.presets.delete"))
                        .danger()
                        .on_click(move |_, window, cx| {
                            close_dialog(window, cx);
                            change_equalizer(cx, |settings, _| delete_preset(settings, &id));
                        }),
                )
                .into_any_element()
        });
    open_dialog(dialog, window, cx);
}

/// The large monospaced field of the share and import dialogs.
fn text_area(state: &Entity<TextareaState>, label: String, window: &Window, cx: &App) -> Div {
    let focused = state
        .read(cx)
        .presentation()
        .focus_handle()
        .is_focused(window);
    div()
        .w_full()
        .h(u(224.))
        .py(u(4.))
        .rounded(u(6.))
        .border_1()
        .border_color(if focused {
            theme::text()
        } else {
            theme::muted()
        })
        .when(!focused, |this| {
            this.hover(|style| style.border_color(theme::subdued()))
        })
        .bg(theme::surface())
        .font_family("Consolas")
        .child(
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .h(u(214.))
                .p(px(0.))
                .text_size(u(13.))
                .aria_label(label),
        )
}

fn error_line(error: &Option<SharedString>) -> Option<Div> {
    error
        .clone()
        .map(|error| div().font_px(13.).text_color(theme::danger()).child(error))
}

/// The current sound as text, to copy or to replace with a pasted one.
struct ShareForm {
    text: Entity<TextareaState>,
    error: Option<SharedString>,
}

impl ShareForm {
    fn on_input(
        &mut self,
        text: &Entity<TextareaState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.error = None;
                cx.notify();
            }
            InputEvent::Focus => {
                text.update(cx, |text, cx| text.select_all(window, cx));
                cx.notify();
            }
            InputEvent::Blur => cx.notify(),
            InputEvent::PressEnter { .. } => {}
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value().to_string();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        toast(t("equalizer.share.copied"), cx);
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value();
        let fallback = t("equalizer.share.importedName");
        let imported = change_equalizer(cx, |settings, memory| {
            import_presets(settings, memory, &text, &fallback)
        });
        match imported {
            Ok(count) => {
                toast(
                    t_with("equalizer.share.imported", &[("count", count.into())]),
                    cx,
                );
                close_dialog(window, cx);
            }
            Err(error) => {
                log::debug!("preset text not imported: {error}");
                self.error = Some(t("equalizer.share.invalid").into());
                cx.notify();
            }
        }
    }
}

impl Render for ShareForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.text.read(cx).value().trim().is_empty();
        let copy = cx.listener(|this, _, _, cx| this.copy(cx));
        let import = cx.listener(|this, _, window, cx| this.import(window, cx));
        div()
            .mt(u(16.))
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(text_area(
                &self.text,
                t("equalizer.share.textLabel"),
                window,
                cx,
            ))
            .children(error_line(&self.error))
            .child(
                buttons()
                    .child(cancel_button("equalizer.close"))
                    .child(
                        Button::new("eq-share-copy", t("equalizer.share.copy"))
                            .secondary()
                            .on_click(copy),
                    )
                    .child(
                        Button::new("eq-share-import", t("equalizer.share.import"))
                            .disabled(empty)
                            .on_click(import),
                    ),
            )
    }
}

/// `name` is that of the selected preset; what is exported is the current sound.
pub fn open_share(name: &str, window: &mut Window, cx: &mut App) {
    let export = serialize_preset(name, &snapshot_dsp(&cx.settings().dsp));
    let text = cx.new(|cx| TextareaState::new(window, cx).default_value(export));
    let form = cx.new(|cx: &mut Context<ShareForm>| {
        cx.subscribe_in(&text, window, ShareForm::on_input).detach();
        ShareForm {
            text: text.clone(),
            error: None,
        }
    });
    let dialog = Dialog::new(t("equalizer.share.title"))
        .description(t("equalizer.share.description"))
        .wide()
        .view(form);
    open_dialog(dialog, window, cx);
    text.update(cx, |text, cx| text.focus(window, cx));
}

/// The text of a picked file; `None` if it can't be read or is far too large.
fn read_profile(path: &Path) -> Option<String> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PROFILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_PROFILE_BYTES {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    Some(text.trim_start_matches('\u{feff}').to_owned())
}

/// Import of an AutoEQ / Equalizer APO `ParametricEQ.txt`, pasted or from a file.
struct AutoEqForm {
    text: Entity<TextareaState>,
    error: Option<SharedString>,
}

impl AutoEqForm {
    fn on_input(
        &mut self,
        _: &Entity<TextareaState>,
        event: &InputEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(event, InputEvent::Change) {
            self.error = None;
        }
        cx.notify();
    }

    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move { read_profile(&path) })
                .await;
            // The dialog may be closed by now.
            let _ = this.update_in(cx, |this, window, cx| {
                match read {
                    Some(content) => {
                        this.error = None;
                        this.text
                            .update(cx, |text, cx| text.set_value(content, window, cx));
                    }
                    None => this.error = Some(t("equalizer.autoEq.readFailed").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text.read(cx).value();
        let imported = change_equalizer(cx, |settings, memory| {
            import_auto_eq(settings, memory, &text)
        });
        match imported {
            Ok(()) => {
                toast(t("equalizer.autoEq.imported"), cx);
                close_dialog(window, cx);
            }
            Err(error) => {
                let message = [("message", error.to_string().into())];
                self.error = Some(t_with("equalizer.autoEq.failed", &message).into());
                cx.notify();
            }
        }
    }
}

impl Render for AutoEqForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.text.read(cx).value().trim().is_empty();
        let pick = cx.listener(|this, _, window, cx| this.pick_file(window, cx));
        let import = cx.listener(|this, _, window, cx| this.import(window, cx));
        div()
            .mt(u(16.))
            .flex()
            .flex_col()
            .gap(u(12.))
            .child(text_area(
                &self.text,
                t("equalizer.autoEq.textLabel"),
                window,
                cx,
            ))
            .child(
                div().flex().child(
                    Button::new("eq-auto-eq-file", t("equalizer.autoEq.pickFile"))
                        .secondary()
                        .size(ButtonSize::Sm)
                        .icon(icon(Icon::Upload).size(16.))
                        .on_click(pick),
                ),
            )
            .children(error_line(&self.error))
            .child(
                buttons().child(cancel_button("equalizer.cancel")).child(
                    Button::new("eq-auto-eq-import", t("equalizer.autoEq.import"))
                        .disabled(empty)
                        .on_click(import),
                ),
            )
    }
}

pub fn open_auto_eq(window: &mut Window, cx: &mut App) {
    let text = cx.new(|cx| TextareaState::new(window, cx).placeholder(PROFILE_EXAMPLE));
    let form = cx.new(|cx: &mut Context<AutoEqForm>| {
        cx.subscribe_in(&text, window, AutoEqForm::on_input)
            .detach();
        AutoEqForm {
            text: text.clone(),
            error: None,
        }
    });
    let dialog = Dialog::new(t("equalizer.autoEq.title"))
        .description(t("equalizer.autoEq.description"))
        .wide()
        .view(form);
    open_dialog(dialog, window, cx);
    text.update(cx, |text, cx| text.focus(window, cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_shortened() {
        assert_eq!(preset_name("   "), None);
        assert_eq!(preset_name(" Warm "), Some("Warm".to_owned()));
        assert_eq!(preset_name(&"ä".repeat(70)), Some("ä".repeat(60)));
    }
}
