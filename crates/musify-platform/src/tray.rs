//! The icon in the corner of the taskbar and its menu.
//!
//! The crates `tray-icon` and `muda` report clicks to one global handler each. They call it from the
//! window procedure of the icon's hidden window, so on the thread that made the [`Tray`].

use std::sync::{Arc, Once};

use parking_lot::Mutex;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, GetSystemMetrics, LR_DEFAULTCOLOR, SM_CXSMICON,
};

/// Windows keeps 128 units for the tooltip, one of them for the closing zero.
const TOOLTIP_UNITS: usize = 127;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Bring the window to the front (also a click on the icon).
    Open,
    TogglePlay,
    Next,
    Previous,
    Quit,
}

/// Texts in the language of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayLabels {
    pub open: String,
    pub play: String,
    pub pause: String,
    pub next: String,
    pub previous: String,
    pub quit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub labels: TrayLabels,
    pub playing: bool,
    pub has_track: bool,
    pub tooltip: String,
}

type Handler = Arc<dyn Fn(TrayAction) + Send + Sync>;

/// The crates accept their handlers only once per process, so they look up the current one here.
static HANDLER: Mutex<Option<Handler>> = Mutex::new(None);
static LISTEN: Once = Once::new();

/// The icon; it disappears with this. Belongs to the thread of the window (which runs its messages).
pub struct Tray {
    icon: TrayIcon,
    open: MenuItem,
    toggle: MenuItem,
    next: MenuItem,
    previous: MenuItem,
    quit: MenuItem,
    shown: TrayState,
}

impl Tray {
    /// `icon` is a PNG or ICO file. `on_action` is called on the same thread.
    pub fn new(
        icon: &[u8],
        state: &TrayState,
        on_action: impl Fn(TrayAction) + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let picture = load_icon(icon)?;
        let labels = &state.labels;
        let enabled = state.has_track;
        let open = MenuItem::with_id("open", &labels.open, true, None);
        let toggle = MenuItem::with_id("toggle", toggle_label(state), enabled, None);
        let next = MenuItem::with_id("next", &labels.next, enabled, None);
        let previous = MenuItem::with_id("previous", &labels.previous, enabled, None);
        let quit = MenuItem::with_id("quit", &labels.quit, true, None);
        let above = PredefinedMenuItem::separator();
        let below = PredefinedMenuItem::separator();
        let menu = Menu::with_items(&[&open, &above, &toggle, &next, &previous, &below, &quit])
            .map_err(|e| format!("tray menu: {e}"))?;

        *HANDLER.lock() = Some(Arc::new(on_action));
        LISTEN.call_once(listen);

        let icon = TrayIconBuilder::new()
            .with_icon(picture)
            .with_tooltip(tooltip_text(&state.tooltip))
            .with_menu(Box::new(menu))
            // The left button opens the window; the menu stays on the right one.
            .with_menu_on_left_click(false)
            .build()
            .map_err(|e| format!("tray icon: {e}"))?;

        Ok(Self {
            icon,
            open,
            toggle,
            next,
            previous,
            quit,
            shown: state.clone(),
        })
    }

    /// Changes only what is different.
    pub fn update(&mut self, state: &TrayState) {
        if *state == self.shown {
            return;
        }
        let (old, new) = (&self.shown.labels, &state.labels);
        for (item, was, is) in [
            (&self.open, &old.open, &new.open),
            (&self.next, &old.next, &new.next),
            (&self.previous, &old.previous, &new.previous),
            (&self.quit, &old.quit, &new.quit),
        ] {
            if was != is {
                item.set_text(is);
            }
        }
        if toggle_label(&self.shown) != toggle_label(state) {
            self.toggle.set_text(toggle_label(state));
        }
        if self.shown.has_track != state.has_track {
            for item in [&self.toggle, &self.next, &self.previous] {
                item.set_enabled(state.has_track);
            }
        }
        if self.shown.tooltip != state.tooltip
            && let Err(e) = self.icon.set_tooltip(Some(tooltip_text(&state.tooltip)))
        {
            log::warn!("the tray tooltip could not be changed: {e}");
        }
        self.shown = state.clone();
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // Taken out first, so that the lock is free when the handler is destroyed.
        let handler = HANDLER.lock().take();
        drop(handler);
    }
}

fn listen() {
    TrayIconEvent::set_event_handler(Some(|event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            dispatch(TrayAction::Open);
        }
    }));
    MenuEvent::set_event_handler(Some(|event: MenuEvent| {
        if let Some(action) = action_of(event.id.as_ref()) {
            dispatch(action);
        }
    }));
}

fn dispatch(action: TrayAction) {
    // Cloned so that the lock is not held while the app's code runs.
    let handler = HANDLER.lock().clone();
    if let Some(handler) = handler {
        handler(action);
    }
}

fn action_of(id: &str) -> Option<TrayAction> {
    match id {
        "open" => Some(TrayAction::Open),
        "toggle" => Some(TrayAction::TogglePlay),
        "next" => Some(TrayAction::Next),
        "previous" => Some(TrayAction::Previous),
        "quit" => Some(TrayAction::Quit),
        _ => None,
    }
}

fn toggle_label(state: &TrayState) -> &str {
    if state.playing {
        &state.labels.pause
    } else {
        &state.labels.play
    }
}

/// The tooltip as Windows can take it: never empty, and cut between characters. The tray crate
/// would otherwise cut in the middle of one and leave out the closing zero.
fn tooltip_text(text: &str) -> &str {
    if text.is_empty() {
        return "Musify";
    }
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > TOOLTIP_UNITS {
            return &text[..at];
        }
    }
    text
}

fn load_icon(bytes: &[u8]) -> Result<Icon, String> {
    // SAFETY: reads a system value.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
    if bytes.starts_with(&[0, 0, 1, 0]) {
        load_ico(bytes, size)
    } else {
        load_png(bytes, size)
    }
}

/// Windows reads the pictures inside an ICO file itself; `image` is built without that format.
fn load_ico(bytes: &[u8], size: u32) -> Result<Icon, String> {
    let picture = ico_picture(bytes, size).ok_or("the tray icon file is damaged")?;
    let side = size as i32;
    // SAFETY: the slice is one whole picture of the file and Windows copies it.
    let handle = unsafe {
        CreateIconFromResourceEx(picture, true, 0x0003_0000, side, side, LR_DEFAULTCOLOR)
    }
    .map_err(|e| format!("tray icon: {e}"))?;
    // The crate owns the handle from here on and destroys it.
    Ok(Icon::from_handle(handle.0 as isize))
}

/// The picture of an ICO file that fits `size` best: the smallest one that is large enough,
/// otherwise the largest; among equal sizes the one with more colors.
fn ico_picture(bytes: &[u8], size: u32) -> Option<&[u8]> {
    let word = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let count = usize::from(word(4)?);
    (0..count)
        .filter_map(|index| {
            let entry = 6 + index * 16;
            let width = match *bytes.get(entry)? {
                0 => 256,
                w => u32::from(w),
            };
            let depth = word(entry + 6)?;
            let length = long(entry + 8)? as usize;
            let start = long(entry + 12)? as usize;
            let picture = bytes.get(start..start.checked_add(length)?)?;
            Some((width, depth, picture))
        })
        .min_by_key(|&(width, depth, _)| {
            let too_small = width < size;
            let distance = width.abs_diff(size);
            (too_small, distance, u16::MAX - depth)
        })
        .map(|(_, _, picture)| picture)
}

fn load_png(bytes: &[u8], size: u32) -> Result<Icon, String> {
    let mut picture = image::load_from_memory(bytes)
        .map_err(|e| format!("tray icon: {e}"))?
        .into_rgba8();
    // Scaled here because the taskbar's own scaling of a large icon looks ragged.
    if picture.width() > size || picture.height() > size {
        picture =
            image::imageops::resize(&picture, size, size, image::imageops::FilterType::Lanczos3);
    }
    let (width, height) = picture.dimensions();
    Icon::from_rgba(picture.into_raw(), width, height).map_err(|e| format!("tray icon: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids_name_their_action() {
        assert_eq!(action_of("toggle"), Some(TrayAction::TogglePlay));
        assert_eq!(action_of("quit"), Some(TrayAction::Quit));
        assert_eq!(action_of("1000"), None);
    }

    #[test]
    fn tooltip_is_cut_between_characters() {
        assert_eq!(tooltip_text(""), "Musify");
        assert_eq!(tooltip_text("Song"), "Song");
        assert_eq!(tooltip_text(&"a".repeat(200)).len(), TOOLTIP_UNITS);
        // The emoji needs two units and only one is left.
        let long = format!("{}😀", "a".repeat(126));
        assert_eq!(tooltip_text(&long), "a".repeat(126));
    }

    /// An ICO file whose pictures are one byte each, holding their index.
    fn ico(widths: &[u8]) -> Vec<u8> {
        let mut file = vec![0, 0, 1, 0, widths.len() as u8, 0];
        let data = 6 + widths.len() * 16;
        for (index, &width) in widths.iter().enumerate() {
            file.extend([width, width, 0, 0, 1, 0, 32, 0]);
            file.extend(1u32.to_le_bytes());
            file.extend(((data + index) as u32).to_le_bytes());
        }
        file.extend(0..widths.len() as u8);
        file
    }

    #[test]
    fn picks_the_fitting_picture() {
        let file = ico(&[16, 0, 32, 48]);
        assert_eq!(ico_picture(&file, 16), Some(&[0u8][..]));
        assert_eq!(ico_picture(&file, 24), Some(&[2u8][..]));
        assert_eq!(ico_picture(&file, 64), Some(&[1u8][..]));
        assert_eq!(ico_picture(&ico(&[16, 32]), 48), Some(&[1u8][..]));
    }

    #[test]
    fn damaged_files_give_nothing() {
        assert_eq!(ico_picture(&[0, 0, 1, 0], 16), None);
        let mut file = ico(&[16]);
        file.pop();
        assert_eq!(ico_picture(&file, 16), None);
    }
}
