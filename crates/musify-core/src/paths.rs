//! Where the app keeps its data. The identifier names the folders and must never change: settings,
//! downloads, history and sign-ins of installed versions are stored under it.

use std::path::{Path, PathBuf};

pub const IDENTIFIER: &str = "io.github.bulma1337.musify";
/// Before the rename (Navify → Musify).
pub const OLD_IDENTIFIER: &str = "io.github.bulma1337.navify";

/// The identifier in use. `MUSIFY_PROFILE=<name>` gives test runs folders and a keyring of their own.
/// Debug builds always have some: they must never touch what the installed app keeps.
pub fn identifier() -> String {
    let profile = std::env::var("MUSIFY_PROFILE").ok();
    named(profile.as_deref(), cfg!(debug_assertions))
}

fn named(profile: Option<&str>, debug: bool) -> String {
    match profile.filter(|name| !name.is_empty()) {
        Some(name) => format!("{IDENTIFIER}.{name}"),
        None if debug => format!("{IDENTIFIER}.dev"),
        None => IDENTIFIER.to_owned(),
    }
}

fn base(var: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Settings, server list, database (`%APPDATA%\<identifier>`).
pub fn data_dir() -> PathBuf {
    base("APPDATA").join(identifier())
}

/// Streaming cache, covers, logs (`%LOCALAPPDATA%\<identifier>`).
pub fn cache_dir() -> PathBuf {
    base("LOCALAPPDATA").join(identifier())
}

/// The file a `file:` URL names, such as a cover saved with a download.
pub fn from_file_url(url: &str) -> Option<PathBuf> {
    url::Url::parse(url).ok()?.to_file_path().ok()
}

/// Moves the data of the app from before its rename to the new folders, once. Runs before anything
/// opens a file in them.
pub fn move_old_data() {
    if identifier() != IDENTIFIER {
        return;
    }
    for var in ["APPDATA", "LOCALAPPDATA"] {
        let (old, new) = (base(var).join(OLD_IDENTIFIER), base(var).join(IDENTIFIER));
        if old.is_dir() && !new.exists() {
            // Same volume: a rename is instant, also for many gigabytes of downloads.
            if let Err(e) = std::fs::rename(&old, &new) {
                eprintln!("could not move {} to {}: {e}", old.display(), new.display());
            }
        }
    }
}

/// Deletes what the browser engine of version 1 kept: often several hundred megabytes that nothing
/// reads any more. Takes a moment. Panel sizes, zoom and lyrics offsets were only in there until
/// 1.2.3 copied them to `webview.json`; without that copy their small folder stays.
pub fn remove_browser_data() {
    let copied = data_dir().join("webview.json").is_file();
    remove_browser_data_in(&cache_dir(), copied);
}

fn remove_browser_data_in(dir: &Path, copied: bool) {
    let old = dir.join("EBWebView");
    if !old.is_dir() {
        return;
    }
    let removed = if copied {
        std::fs::remove_dir_all(&old).map(|()| true)
    } else {
        remove_all_but(&old, "Default").and_then(|removed| {
            let profile = old.join("Default");
            let inside = profile.is_dir() && remove_all_but(&profile, "Local Storage")?;
            Ok(removed || inside)
        })
    };
    match removed {
        Ok(true) => log::info!("removed the browser data of version 1"),
        Ok(false) => {}
        // The next start tries again.
        Err(e) => log::warn!("could not remove the browser data of version 1: {e}"),
    }
}

/// Empties a folder except for one entry; tells whether there was anything else.
fn remove_all_but(dir: &Path, kept: &str) -> std::io::Result<bool> {
    let mut removed = false;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name() == kept {
            continue;
        }
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
        removed = true;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_release_build_uses_the_real_folders() {
        assert_eq!(named(None, false), IDENTIFIER);
        assert_eq!(named(Some(""), false), IDENTIFIER);
        assert_ne!(named(None, true), IDENTIFIER);
        assert_ne!(named(Some(""), true), IDENTIFIER);
        assert_eq!(named(Some("x"), true), format!("{IDENTIFIER}.x"));
        assert_eq!(named(Some("x"), false), format!("{IDENTIFIER}.x"));
    }

    #[test]
    fn only_the_browser_data_goes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("EBWebView/Default/Cache")).unwrap();
        std::fs::write(dir.path().join("EBWebView/Default/Cache/data_0"), "x").unwrap();
        std::fs::create_dir(dir.path().join("covers")).unwrap();
        std::fs::create_dir_all(dir.path().join("EBWebView/Default/Local Storage/leveldb"))
            .unwrap();
        std::fs::write(dir.path().join("EBWebView/Local State"), "x").unwrap();

        remove_browser_data_in(dir.path(), false);
        let profile = dir.path().join("EBWebView/Default");
        assert!(profile.join("Local Storage/leveldb").is_dir());
        assert!(!profile.join("Cache").exists());
        assert!(!dir.path().join("EBWebView/Local State").exists());

        remove_browser_data_in(dir.path(), true);
        assert!(!dir.path().join("EBWebView").exists());
        assert!(dir.path().join("covers").is_dir());
        remove_browser_data_in(dir.path(), true);
    }
}
