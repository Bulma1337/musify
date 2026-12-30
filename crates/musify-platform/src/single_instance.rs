//! Only one Musify at a time: a second start brings the window of the first one to the front.
//!
//! Version 1 (the Tauri plugin) used a mutex and a hidden window. Both are taken over here as well:
//! a version 1 that is started later only gives up if it finds that window.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM,
    LRESULT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, GetWindowThreadProcessId, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, RegisterClassW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::HSTRING;

/// The mark of the plugin's messages.
const PLUGIN_MESSAGE: usize = 1542;

thread_local! {
    /// Set by the hidden window when version 1 was started.
    static ASKED: Cell<bool> = const { Cell::new(false) };
}

/// All names that other processes look for.
struct Names {
    mutex: HSTRING,
    event: HSTRING,
    plugin_mutex: HSTRING,
    plugin_class: HSTRING,
    plugin_window: HSTRING,
}

impl Names {
    fn new(identifier: &str) -> Self {
        Self {
            mutex: HSTRING::from(format!("Local\\{identifier}-instance")),
            event: HSTRING::from(format!("Local\\{identifier}-show")),
            plugin_mutex: HSTRING::from(format!("{identifier}-sim")),
            plugin_class: HSTRING::from(format!("{identifier}-sic")),
            plugin_window: HSTRING::from(format!("{identifier}-siw")),
        }
    }
}

/// A handle that is closed with its owner.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed only here.
        if let Err(e) = unsafe { CloseHandle(self.0) } {
            log::warn!("a handle could not be closed: {e}");
        }
    }
}

enum Mutex {
    Ours(Owned),
    Taken,
    /// Windows would not say; better to start than to refuse for no reason.
    Unknown,
}

/// Keeps other starts away as long as it lives.
pub struct Instance {
    _mutexes: Vec<Owned>,
    event: Option<Owned>,
    stop: Arc<AtomicBool>,
}

impl Drop for Instance {
    fn drop(&mut self) {
        // The thread is not waited for: `on_start` may itself be waiting for the thread that
        // drops this.
        self.stop.store(true, Ordering::SeqCst);
        if let Some(event) = &self.event {
            signal(event);
        }
    }
}

/// `None`: Musify runs already; it has been told, and this process should exit. `on_start` is called
/// on a thread of its own whenever somebody starts it again.
pub fn claim(identifier: &str, on_start: impl Fn() + Send + 'static) -> Option<Instance> {
    let names = Names::new(identifier);
    // Made before the mutex: whoever finds the mutex taken then surely signals the same event
    // that the owner waits on.
    let event = new_event(&names.event);
    let mut mutexes = Vec::new();

    match new_mutex(&names.mutex) {
        Mutex::Ours(handle) => mutexes.push(handle),
        Mutex::Taken => {
            // Only the process the user just started may hand on the right to come to the front.
            allow_foreground(&names);
            if let Some(event) = &event {
                signal(event);
            }
            return None;
        }
        Mutex::Unknown => {}
    }
    match new_mutex(&names.plugin_mutex) {
        Mutex::Ours(handle) => mutexes.push(handle),
        Mutex::Taken => {
            tell_version_1(&names);
            return None;
        }
        Mutex::Unknown => {}
    }

    let stop = Arc::new(AtomicBool::new(false));
    // The thread gets a handle of its own, so it can never wait on a closed one.
    if let Some(waiting) = new_event(&names.event) {
        let raw = waiting.0.0 as isize;
        let stopped = stop.clone();
        let spawned = std::thread::Builder::new()
            .name("musify-instance".into())
            .spawn(move || listen(Owned(HANDLE(raw as *mut _)), &names, &stopped, on_start));
        match spawned {
            // The thread closes it.
            Ok(_) => std::mem::forget(waiting),
            Err(e) => log::warn!("further starts will go unnoticed: {e}"),
        }
    }
    Some(Instance {
        _mutexes: mutexes,
        event,
        stop,
    })
}

fn new_mutex(name: &HSTRING) -> Mutex {
    // SAFETY: the name is a valid string; GetLastError directly follows the call it belongs to.
    let (made, last) = unsafe {
        let made = CreateMutexW(None, false, name);
        (made, GetLastError())
    };
    match made {
        Ok(handle) if last == ERROR_ALREADY_EXISTS => {
            drop(Owned(handle));
            Mutex::Taken
        }
        Ok(handle) => Mutex::Ours(Owned(handle)),
        // It exists, made by a process with more rights (started as administrator).
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Mutex::Taken,
        Err(e) => {
            log::warn!("could not check for a running Musify: {e}");
            Mutex::Unknown
        }
    }
}

/// An event that resets itself; opens the existing one of that name.
fn new_event(name: &HSTRING) -> Option<Owned> {
    // SAFETY: the name is a valid string.
    match unsafe { CreateEventW(None, false, false, name) } {
        Ok(handle) => Some(Owned(handle)),
        Err(e) => {
            log::warn!("the event for further starts could not be made: {e}");
            None
        }
    }
}

fn signal(event: &Owned) {
    // SAFETY: the handle is open as long as `event` lives.
    if let Err(e) = unsafe { SetEvent(event.0) } {
        log::warn!("the running Musify could not be told: {e}");
    }
}

/// The hidden window of the running instance, and the right for it to come to the front.
fn allow_foreground(names: &Names) -> Option<HWND> {
    // SAFETY: both strings are valid; the id is written into a local.
    unsafe {
        let window = FindWindowW(&names.plugin_class, &names.plugin_window).ok()?;
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        if process != 0
            && let Err(e) = AllowSetForegroundWindow(process)
        {
            log::warn!("the running Musify may not come to the front: {e}");
        }
        Some(window)
    }
}

/// Sends what the plugin of version 1 sends itself: "folder|arguments". Its content is not used.
fn tell_version_1(names: &Names) {
    let Some(window) = allow_foreground(names) else {
        log::warn!("version 1 runs, but its window was not found");
        return;
    };
    let text = b"|musify\0";
    let data = COPYDATASTRUCT {
        dwData: PLUGIN_MESSAGE,
        cbData: text.len() as u32,
        lpData: text.as_ptr() as *mut _,
    };
    // SAFETY: `data` and `text` live until the call returns; the receiver only reads them.
    unsafe {
        SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG,
            3000,
            None,
        );
    }
}

/// Waits for the event of later starts and answers the hidden window's messages.
fn listen(event: Owned, names: &Names, stop: &AtomicBool, on_start: impl Fn()) {
    let window = hidden_window(names);
    loop {
        // SAFETY: the handle stays open during the loop.
        let woken =
            unsafe { MsgWaitForMultipleObjects(Some(&[event.0]), false, INFINITE, QS_ALLINPUT) };
        // 0 is the event, 1 a message; anything else is a failure that would repeat for ever.
        if woken.0 > WAIT_OBJECT_0.0 + 1 {
            log::warn!("further starts are no longer noticed");
            break;
        }
        let mut message = MSG::default();
        // SAFETY: only messages of this thread are taken and passed on.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let asked = ASKED.replace(false);
        if woken == WAIT_OBJECT_0 || asked {
            on_start();
        }
    }
    if let Some(window) = window {
        // SAFETY: the window was made by this thread.
        if let Err(e) = unsafe { DestroyWindow(window) } {
            log::warn!("the hidden window could not be closed: {e}");
        }
    }
}

/// The window a version 1 that starts later looks for.
fn hidden_window(names: &Names) -> Option<HWND> {
    // SAFETY: the class name outlives both calls and the procedure lives as long as the program.
    let made = unsafe {
        let instance = GetModuleHandleW(None).ok()?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: windows::core::PCWSTR(names.plugin_class.as_ptr()),
            ..Default::default()
        };
        // Fails if the class is there already; creating the window then works all the same.
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &names.plugin_class,
            &names.plugin_window,
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    };
    made.map_err(|e| log::warn!("version 1 will not notice this Musify: {e}"))
        .ok()
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_COPYDATA {
        // The data is not read: any process could send anything.
        ASKED.set(true);
        return LRESULT(1);
    }
    // SAFETY: passes the message on unchanged.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_second_claim_tells_the_first() {
        // Unique, so that a running Musify or another test run does not interfere.
        let id = format!("musify-test-{}", std::process::id());
        let (sender, started) = mpsc::channel();
        let first = claim(&id, move || {
            let _ = sender.send(());
        });
        assert!(first.is_some());
        assert!(claim(&id, || {}).is_none());
        assert!(started.recv_timeout(Duration::from_secs(5)).is_ok());
        drop(first);
        assert!(claim(&id, || {}).is_some());
    }
}
