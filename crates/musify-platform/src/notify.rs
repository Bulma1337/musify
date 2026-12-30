//! Notifications of Windows.

use std::path::Path;
use std::sync::OnceLock;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::{HSTRING, IInspectable};

use crate::autostart::set_string;

/// One tag for all of them, so that a new notification takes the place of the last.
const TAG: &str = "musify";

/// The id set by `init`.
static APP_ID: OnceLock<String> = OnceLock::new();

/// To be called once at the start: Windows shows notifications only of apps it knows by name.
pub fn init(identifier: &str, name: &str) {
    register(identifier, "DisplayName", name);
    if APP_ID.set(identifier.to_owned()).is_err() {
        log::warn!("notifications were set up twice");
    }
}

/// The picture beside the app's name (a PNG or ICO file that stays where it is). After `init`.
pub fn set_icon(icon: &Path) {
    let Some(identifier) = APP_ID.get() else {
        log::warn!("notification icon given before the notifications were set up");
        return;
    };
    match icon.to_str() {
        Some(path) if icon.is_file() => register(identifier, "IconUri", path),
        _ => log::warn!("the icon for notifications was not found"),
    }
}

fn register(identifier: &str, name: &str, value: &str) {
    let key = format!(r"Software\Classes\AppUserModelId\{identifier}");
    if let Err(e) = set_string(&key, name, value) {
        log::warn!("notifications could not be set up: {e}");
    }
}

/// Tells Windows which app this process belongs to, so that the media overlay, the taskbar and the
/// notifications show its name and icon. Before the first window.
pub fn set_process_id(identifier: &str) {
    // SAFETY: the text lives until the call returns.
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(identifier)) };
    if let Err(e) = result {
        log::warn!("the app could not be named to Windows: {e}");
    }
}

/// Shows a notification; it replaces the last one. `on_click` runs on another thread.
pub fn show(title: &str, body: &str, on_click: impl Fn() + Send + 'static) {
    let Some(identifier) = APP_ID.get() else {
        log::warn!("notification before the notifications were set up");
        return;
    };
    if let Err(e) = try_show(identifier, title, body, on_click) {
        log::warn!("the notification could not be shown: {e}");
    }
}

fn try_show(
    identifier: &str,
    title: &str,
    body: &str,
    on_click: impl Fn() + Send + 'static,
) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&HSTRING::from(TAG))?;
    let clicked: TypedEventHandler<ToastNotification, IInspectable> =
        TypedEventHandler::new(move |_, _| {
            on_click();
            Ok(())
        });
    toast.Activated(&clicked)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(identifier))?.Show(&toast)
}

/// Silent: a music player must not put a sound over the music.
fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    )
}

/// Text for XML. Characters XML does not allow at all are left out, since one of them (from a tag
/// of a music file, say) would make Windows refuse the whole notification.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped_for_xml() {
        assert_eq!(
            escape("Tom & \"Jerry\" <'1'>"),
            "Tom &amp; &quot;Jerry&quot; &lt;&apos;1&apos;&gt;",
        );
        assert_eq!(escape("a\u{1}b\0c\nd é 😀"), "abc\nd é 😀");
    }

    #[test]
    fn the_toast_is_silent() {
        let xml = toast_xml("A<B", "C");
        assert!(xml.contains("<text>A&lt;B</text><text>C</text>"));
        assert!(xml.contains("<audio silent=\"true\"/>"));
    }
}
