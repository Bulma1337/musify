//! Things the UI toolkit can't do with its own window: stay above others, change the smallest size,
//! hide in the tray, go back to an exact place.
//!
//! These calls send messages to the window's own procedure at once. Make them from a spawned task,
//! never while the toolkit is in the middle of drawing or handling an event.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowPlacement, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic,
    IsWindowVisible, MINMAXINFO, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPlacement, SetWindowPos, ShowWindow,
    WINDOWPLACEMENT, WM_GETMINMAXINFO,
};

const SUBCLASS_ID: usize = 0x6d69_6e73;

thread_local! {
    /// The smallest inner size in logical pixels. The app has one window.
    static MIN_SIZE: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
}

/// The app's window, by its handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeWindow(isize);

/// Where a window is, exactly as Windows knows it (on which screen, maximized or not).
#[derive(Clone, Copy)]
pub struct Placement(WINDOWPLACEMENT);

impl NativeWindow {
    pub fn new(handle: isize) -> Self {
        Self(handle)
    }

    pub fn handle(self) -> isize {
        self.0
    }

    fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    fn scale(self) -> f64 {
        // SAFETY: an invalid handle returns 0.
        match unsafe { GetDpiForWindow(self.hwnd()) } {
            0 => 1.0,
            dpi => f64::from(dpi) / 96.0,
        }
    }

    /// Width and height of the frame around the inner area, in pixels.
    fn frame(self) -> (i32, i32) {
        let (mut outer, mut inner) = (RECT::default(), RECT::default());
        // SAFETY: both only write into the given rectangles.
        let known = unsafe {
            GetWindowRect(self.hwnd(), &mut outer).is_ok()
                && GetClientRect(self.hwnd(), &mut inner).is_ok()
        };
        if !known {
            return (0, 0);
        }
        (
            (outer.right - outer.left) - (inner.right - inner.left),
            (outer.bottom - outer.top) - (inner.bottom - inner.top),
        )
    }

    /// The smallest inner size the user can make the window, in logical pixels.
    pub fn set_min_size(self, width: f64, height: f64) {
        MIN_SIZE.set(Some((width, height)));
        // SAFETY: the procedure lives as long as the program; setting it again changes nothing.
        let set = unsafe { SetWindowSubclass(self.hwnd(), Some(min_size_proc), SUBCLASS_ID, 0) };
        if !set.as_bool() {
            log::warn!("the smallest window size could not be set");
        }
    }

    /// Inner size in logical pixels.
    pub fn set_size(self, width: f64, height: f64) {
        let (scale, frame) = (self.scale(), self.frame());
        let width = (width * scale).round() as i32 + frame.0;
        let height = (height * scale).round() as i32 + frame.1;
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: plain window call.
        if let Err(e) = unsafe { SetWindowPos(self.hwnd(), None, 0, 0, width, height, flags) } {
            log::warn!("the window size could not be set: {e}");
        }
    }

    pub fn set_on_top(self, on: bool) {
        let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: plain window call.
        if let Err(e) = unsafe { SetWindowPos(self.hwnd(), Some(place), 0, 0, 0, 0, flags) } {
            log::warn!("\"always on top\" could not be changed: {e}");
        }
    }

    /// Back to the normal size from maximized or minimized.
    pub fn restore(self) {
        // SAFETY: plain window call.
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_RESTORE);
        }
    }

    pub fn placement(self) -> Option<Placement> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: `length` is set as required.
        unsafe { GetWindowPlacement(self.hwnd(), &mut placement) }
            .ok()
            .map(|()| Placement(placement))
    }

    pub fn set_placement(self, placement: &Placement) {
        // SAFETY: the value comes from `placement`.
        if let Err(e) = unsafe { SetWindowPlacement(self.hwnd(), &placement.0) } {
            log::warn!("the window could not be put back: {e}");
        }
    }

    pub fn is_visible(self) -> bool {
        // SAFETY: plain window call.
        unsafe { IsWindowVisible(self.hwnd()).as_bool() }
    }

    /// Hides the window and its taskbar button.
    pub fn hide(self) {
        // SAFETY: plain window call.
        unsafe {
            let _ = ShowWindow(self.hwnd(), SW_HIDE);
        }
    }

    /// Shows the window in front of the others, also from the tray or when it is minimized.
    pub fn show(self) {
        // SAFETY: plain window calls.
        unsafe {
            let how = if IsIconic(self.hwnd()).as_bool() {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            let _ = ShowWindow(self.hwnd(), how);
            let _ = SetForegroundWindow(self.hwnd());
        }
    }
}

unsafe extern "system" fn min_size_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    // SAFETY: passes the message on unchanged.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_GETMINMAXINFO
        && let Some((width, height)) = MIN_SIZE.get()
    {
        let window = NativeWindow(hwnd.0 as isize);
        let (scale, frame) = (window.scale(), window.frame());
        // SAFETY: for this message `lparam` points to a MINMAXINFO that may be changed.
        let info = unsafe { &mut *(lparam.0 as *mut MINMAXINFO) };
        info.ptMinTrackSize.x = (width * scale).round() as i32 + frame.0;
        info.ptMinTrackSize.y = (height * scale).round() as i32 + frame.1;
        return LRESULT(0);
    }
    result
}
