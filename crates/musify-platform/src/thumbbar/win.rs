//! Win32 side of the thumbnail buttons: `ITaskbarList3` buttons on the window and a window
//! subclass that receives their clicks and the "TaskbarButtonCreated" message.
//!
//! Calls to Explorer let Windows deliver other messages while they wait. The UI toolkit must not
//! get those while it is in the middle of an update, so `install` and `set_state` only note what
//! to do and post a message; the calls are made when the message loop brings it back.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    DefSubclassProc, ITaskbarList3, RemoveWindowSubclass, SetWindowSubclass, THB_FLAGS, THB_ICON,
    THB_TOOLTIP, THBF_DISABLED, THBF_ENABLED, THBF_HIDDEN, THBN_CLICKED, THUMBBUTTON, TaskbarList,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateIcon, DestroyIcon, HICON, IsWindowVisible, MSGFLT_ALLOW,
    PostMessageW, RegisterWindowMessageW, SM_CXSMICON, WM_COMMAND, WM_DPICHANGED, WM_NCDESTROY,
    WM_SETTINGCHANGE,
};
use windows::core::w;

use super::glyphs::{self, Glyph};
use super::{ThumbButton, ThumbState, button_views, tooltip_utf16};

const SUBCLASS_ID: usize = 0x7468_756d;

/// Id of the "TaskbarButtonCreated" message (0 until registered).
static BUTTON_CREATED: AtomicU32 = AtomicU32::new(0);
/// Id of our own "send the buttons now" message (0 until registered).
static PUSH: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static BAR: RefCell<Option<Bar>> = const { RefCell::new(None) };
}

struct Bar {
    hwnd: HWND,
    /// Shared so that it can be called without the bar being borrowed.
    on_click: Rc<dyn Fn(ThumbButton)>,
    taskbar: Option<ITaskbarList3>,
    /// Counts the taskbar buttons this window has had.
    generation: u32,
    /// The buttons are on the current taskbar button.
    added: bool,
    /// A call to Explorer is running, and whether something changed meanwhile.
    pushing: bool,
    again: bool,
    state: Option<ThumbState>,
    icons: Option<Icons>,
    /// The icons before the last change, kept until the next one: Explorer may still draw them.
    retired: Option<Icons>,
}

impl Bar {
    /// Makes the icons for the window's DPI and the taskbar theme if either changed.
    fn refresh_icons(&mut self) -> bool {
        let size = icon_size(self.hwnd);
        let light = light_taskbar();
        if self
            .icons
            .as_ref()
            .is_some_and(|i| i.size == size && i.light == light)
        {
            return false;
        }
        match Icons::create(size, light) {
            Some(icons) => {
                self.retired = self.icons.replace(icons);
                true
            }
            None => false,
        }
    }
}

struct Icons {
    size: u32,
    light: bool,
    handles: [HICON; Glyph::ALL.len()],
}

impl Icons {
    fn create(size: u32, light: bool) -> Option<Self> {
        let color = if light {
            glyphs::DARK_GLYPH
        } else {
            glyphs::LIGHT_GLYPH
        };
        let mut icons = Self {
            size,
            light,
            handles: [HICON::default(); Glyph::ALL.len()],
        };
        for glyph in Glyph::ALL {
            match create_icon(&glyphs::render(glyph, size, color), size) {
                Ok(icon) => icons.handles[glyph.index()] = icon,
                Err(e) => {
                    log::warn!("thumbnail buttons: cannot create icon: {e}");
                    return None;
                }
            }
        }
        Some(icons)
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in self.handles {
            if !icon.is_invalid() {
                // SAFETY: the icons were created by `create_icon` and are owned by this set.
                let _ = unsafe { DestroyIcon(icon) };
            }
        }
    }
}

/// An icon from RGBA pixels (straight alpha, top to bottom).
fn create_icon(rgba: &[u8], size: u32) -> windows::core::Result<HICON> {
    let bgra: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [b, g, r, a])
        .collect();
    // The monochrome mask (1 bit per pixel, rows padded to 16 bits) is unused with an alpha channel.
    let mask = vec![0u8; size.div_ceil(16) as usize * 2 * size as usize];
    let size = size as i32;
    // SAFETY: both buffers hold `size` rows in the formats given.
    unsafe { CreateIcon(None, size, size, 1, 32, mask.as_ptr(), bgra.as_ptr()) }
}

/// Small icon size for the window's DPI (16 px at 100 %).
fn icon_size(hwnd: HWND) -> u32 {
    // SAFETY: plain queries; an invalid handle gives a DPI of 0.
    let size = unsafe {
        let dpi = GetDpiForWindow(hwnd);
        GetSystemMetricsForDpi(SM_CXSMICON, if dpi == 0 { 96 } else { dpi })
    };
    size.clamp(16, 64) as u32
}

/// Whether the taskbar, and with it the thumbnail preview, uses the light theme.
fn light_taskbar() -> bool {
    let mut value = 0u32;
    let mut len = size_of::<u32>() as u32;
    // SAFETY: `value` and `len` describe a DWORD buffer.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut len),
        )
    };
    result == ERROR_SUCCESS && value != 0
}

fn with_bar<R>(f: impl FnOnce(&mut Bar) -> R) -> Option<R> {
    BAR.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

/// Takes the bar out, so that it is dropped while nothing is borrowed.
fn take_bar(hwnd: HWND) -> Option<Bar> {
    BAR.with(|cell| cell.try_borrow_mut().ok()?.take_if(|bar| bar.hwnd == hwnd))
}

fn post(hwnd: HWND, message: u32) {
    // SAFETY: posting has no preconditions; an invalid handle is an error.
    if let Err(e) = unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) } {
        log::warn!("thumbnail buttons: cannot post to the window: {e}");
    }
}

pub(super) fn install(window: isize, on_click: Rc<dyn Fn(ThumbButton)>) {
    let hwnd = HWND(window as *mut _);
    // SAFETY: the names are constant strings.
    let (created, push) = unsafe {
        (
            RegisterWindowMessageW(w!("TaskbarButtonCreated")),
            RegisterWindowMessageW(w!("MusifyThumbbarPush")),
        )
    };
    if created == 0 || push == 0 {
        log::warn!("thumbnail buttons: cannot register the window messages");
        return;
    }
    BUTTON_CREATED.store(created, Ordering::Relaxed);
    PUSH.store(push, Ordering::Relaxed);
    // SAFETY: called on the window's thread; the procedure lives as long as the program.
    unsafe {
        // The toolkit has normally set up COM on this thread already; this only makes sure.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // Lets Explorer reach the window even when the app runs elevated.
        let _ = ChangeWindowMessageFilterEx(hwnd, created, MSGFLT_ALLOW, None);
        let _ = ChangeWindowMessageFilterEx(hwnd, WM_COMMAND, MSGFLT_ALLOW, None);
        if !SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0).as_bool() {
            log::warn!("thumbnail buttons: cannot subclass the window");
            return;
        }
    }
    let old = BAR.with(|cell| {
        cell.borrow_mut().replace(Bar {
            hwnd,
            on_click,
            taskbar: None,
            generation: 0,
            added: false,
            pushing: false,
            again: false,
            state: None,
            icons: None,
            retired: None,
        })
    });
    drop(old);
    // A visible window got its taskbar button before the subclass was there to hear about it.
    // SAFETY: plain query.
    if unsafe { IsWindowVisible(hwnd) }.as_bool() {
        post(hwnd, created);
    }
}

pub(super) fn set_state(window: isize, state: Option<ThumbState>) {
    let hwnd = HWND(window as *mut _);
    if with_bar(|bar| bar.state = state).is_some() {
        post(hwnd, PUSH.load(Ordering::Relaxed));
    }
}

pub(super) fn remove(window: isize) {
    let hwnd = HWND(window as *mut _);
    if let Some(bar) = take_bar(hwnd) {
        // SAFETY: removes the subclass installed in `install`, on the same thread.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
        drop(bar);
    }
}

/// The window has a new taskbar button (first shown, back from the tray, Explorer restarted).
fn button_created() {
    // SAFETY: COM is initialized on this thread (see `install`).
    let taskbar =
        unsafe { CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER) }
            .and_then(|taskbar| unsafe { taskbar.HrInit() }.map(|()| taskbar));
    let taskbar = match taskbar {
        Ok(taskbar) => Some(taskbar),
        Err(e) => {
            log::warn!("thumbnail buttons: no taskbar: {e}");
            None
        }
    };
    let old = with_bar(|bar| {
        bar.generation = bar.generation.wrapping_add(1);
        bar.added = false;
        std::mem::replace(&mut bar.taskbar, taskbar)
    });
    drop(old);
    push();
}

/// Sends the buttons to the taskbar, one call at a time.
fn push() {
    let busy = with_bar(|bar| {
        let busy = bar.pushing;
        bar.again = busy;
        bar.pushing = true;
        busy
    });
    // The running call sends once more when it is done.
    if busy != Some(false) {
        return;
    }
    loop {
        send();
        let again = with_bar(|bar| {
            bar.pushing = std::mem::take(&mut bar.again);
            bar.pushing
        });
        if again != Some(true) {
            break;
        }
    }
}

/// Adds the buttons on a new taskbar button, updates them after that.
fn send() {
    let prepared = with_bar(|bar| {
        let taskbar = bar.taskbar.clone()?;
        bar.refresh_icons();
        let icons = bar.icons.as_ref()?;
        let buttons = button_views(bar.state.as_ref()).map(|view| THUMBBUTTON {
            dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
            iId: view.button.id(),
            iBitmap: 0,
            hIcon: icons.handles[view.glyph.index()],
            szTip: tooltip_utf16(view.tooltip),
            dwFlags: if view.hidden {
                THBF_HIDDEN
            } else if view.enabled {
                THBF_ENABLED
            } else {
                THBF_DISABLED
            },
        });
        Some((taskbar, bar.hwnd, buttons, !bar.added, bar.generation))
    })
    .flatten();
    let Some((taskbar, hwnd, buttons, add, generation)) = prepared else {
        return;
    };
    // Outside the borrow: the calls talk to Explorer and may dispatch messages to this window.
    // SAFETY: valid window handle and button array; the icons outlive the call (see `retired`).
    let result = unsafe {
        if add {
            // Added before means the created message came after the first try: update instead.
            taskbar
                .ThumbBarAddButtons(hwnd, &buttons)
                .or_else(|_| taskbar.ThumbBarUpdateButtons(hwnd, &buttons))
        } else {
            taskbar.ThumbBarUpdateButtons(hwnd, &buttons)
        }
    };
    match result {
        Ok(()) => {
            with_bar(|bar| {
                // A taskbar button that appeared during the call still has none.
                if bar.generation == generation {
                    bar.added = true;
                }
            });
        }
        // No taskbar button yet (hidden window): the created message brings the next try.
        Err(e) => log::debug!("thumbnail buttons: not set: {e}"),
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_COMMAND if (wparam.0 >> 16) & 0xFFFF == THBN_CLICKED as usize => {
            if let Some(button) = ThumbButton::from_id((wparam.0 & 0xFFFF) as u32) {
                // Called after the borrow has ended: it may come back to the bar.
                if let Some(on_click) = with_bar(|bar| bar.on_click.clone()) {
                    on_click(button);
                }
                // Handled here, so menu handlers further down never mistake it for a menu id.
                return LRESULT(0);
            }
        }
        // New DPI or theme: icons in the new size or color.
        WM_DPICHANGED | WM_SETTINGCHANGE => {
            if with_bar(Bar::refresh_icons) == Some(true) {
                post(hwnd, PUSH.load(Ordering::Relaxed));
            }
        }
        WM_NCDESTROY => {
            // SAFETY: removes the subclass installed in `install`.
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
            drop(take_bar(hwnd));
        }
        // The subclass exists only after both ids are registered, so neither is 0 here.
        _ if message == BUTTON_CREATED.load(Ordering::Relaxed) => button_created(),
        _ if message == PUSH.load(Ordering::Relaxed) => {
            push();
            return LRESULT(0);
        }
        _ => {}
    }
    // SAFETY: forwards the message to the next handler of this window.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}
