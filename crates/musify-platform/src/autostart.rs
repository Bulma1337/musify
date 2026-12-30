//! Starting with Windows: the entry of the user's `Run` key, the same one version 1 wrote.

use musify_core::paths::{IDENTIFIER, identifier};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_BINARY, REG_SZ, RRF_RT_ANY, RRF_RT_REG_BINARY, RegDeleteKeyValueW,
    RegGetValueW, RegSetKeyValueW,
};
use windows::core::HSTRING;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where the Task Manager notes that the user switched an entry off.
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// As version 1 called it.
const VALUE: &str = "Musify";
/// What the Task Manager writes for "enabled"; version 1 reset its note the same way.
const APPROVED_ON: [u8; 12] = [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The name of the entry. A test profile has its own, so that it never replaces the user's.
fn value(identifier: &str) -> String {
    match identifier.strip_prefix(IDENTIFIER) {
        Some(profile) if !profile.is_empty() => format!("{VALUE} ({})", &profile[1..]),
        _ => VALUE.to_owned(),
    }
}

/// Whether Windows starts Musify when the user signs in. Reads the registry.
pub fn is_enabled() -> bool {
    // SAFETY: no buffers are given, so this only asks whether the value exists.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_KEY),
            &HSTRING::from(value(&identifier())),
            RRF_RT_ANY,
            None,
            None,
            None,
        )
    };
    found == ERROR_SUCCESS && !switched_off()
}

/// Adds or removes the entry. Musify is started with `--minimized`.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if !enabled {
        return remove();
    }
    let exe = std::env::current_exe().map_err(|e| format!("path of the program: {e}"))?;
    let command = exe
        .to_str()
        .and_then(command_line)
        .ok_or("the path of the program cannot be used for autostart")?;
    let name = value(&identifier());
    set_string(RUN_KEY, &name, &command)?;
    // Without this an entry switched off in the Task Manager would stay off.
    set_value(APPROVED_KEY, &name, REG_BINARY.0, &APPROVED_ON)
}

/// Writes a text below the user's part of the registry; missing keys are created.
pub(crate) fn set_string(key: &str, name: &str, value: &str) -> Result<(), String> {
    let data: Vec<u8> = value
        .encode_utf16()
        .chain(Some(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    set_value(key, name, REG_SZ.0, &data)
}

fn set_value(key: &str, name: &str, kind: u32, data: &[u8]) -> Result<(), String> {
    // SAFETY: pointer and length describe `data`, which outlives the call.
    let done = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    };
    done.ok().map_err(|e| format!("registry: {e}"))
}

fn remove() -> Result<(), String> {
    remove_value(RUN_KEY)?;
    remove_value(APPROVED_KEY)
}

fn remove_value(key: &str) -> Result<(), String> {
    // SAFETY: plain registry call with valid strings.
    let done = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(value(&identifier())),
        )
    };
    if done == ERROR_FILE_NOT_FOUND {
        return Ok(());
    }
    done.ok().map_err(|e| format!("registry: {e}"))
}

fn switched_off() -> bool {
    let mut data = [0u8; 32];
    let mut length = data.len() as u32;
    // SAFETY: `length` is the size of `data`.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(APPROVED_KEY),
            &HSTRING::from(value(&identifier())),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut length),
        )
    };
    found == ERROR_SUCCESS && data.get(..length as usize).is_some_and(says_off)
}

/// The last eight bytes hold the time it was switched off; all zero means it is on.
fn says_off(note: &[u8]) -> bool {
    note.len() >= 8 && note[note.len() - 8..].iter().any(|&byte| byte != 0)
}

/// `"<exe>" --minimized`, or `None` for a path that cannot be quoted.
fn command_line(exe: &str) -> Option<String> {
    if exe.is_empty() || exe.contains(['"', '\0']) {
        return None;
    }
    Some(format!("\"{exe}\" --minimized"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_is_written_like_version_1_wrote_it() {
        assert_eq!(
            command_line(r"C:\Program Files\Musify\musify.exe").as_deref(),
            Some(r#""C:\Program Files\Musify\musify.exe" --minimized"#),
        );
        assert_eq!(command_line(""), None);
        assert_eq!(command_line("a\"b.exe"), None);
    }

    #[test]
    fn a_test_profile_leaves_the_users_entry_alone() {
        assert_eq!(value(IDENTIFIER), "Musify");
        assert_eq!(value(&format!("{IDENTIFIER}.dev")), "Musify (dev)");
        assert_ne!(value(&identifier()), "Musify", "tests run with a profile");
    }

    /// Writes and removes the entry of the test profile, never the user's.
    #[test]
    fn the_entry_can_be_added_and_removed() {
        set_enabled(true).unwrap();
        assert!(is_enabled());
        set_enabled(false).unwrap();
        assert!(!is_enabled());
        set_enabled(false).unwrap();
    }

    #[test]
    fn reads_the_note_of_the_task_manager() {
        assert!(!says_off(&APPROVED_ON));
        assert!(says_off(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]));
        assert!(!says_off(&[3, 0]));
    }
}
