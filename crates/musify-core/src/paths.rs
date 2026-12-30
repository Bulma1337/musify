//! Where the app keeps its data. The identifier names the folders and must never change: settings,
//! downloads, history and sign-ins of installed versions are stored under it.

use std::path::{Path, PathBuf};

pub const IDENTIFIER: &str = "io.github.bulma1337.musify";
/// Before the rename (Navify → Musify).
pub const OLD_IDENTIFIER: &str = "io.github.bulma1337.navify";

/// The identifier in use. `MUSIFY_PROFILE=<name>` gives test runs folders and a keyring of their own.
pub fn identifier() -> String {
    match std::env::var("MUSIFY_PROFILE") {
        Ok(profile) if !profile.is_empty() => format!("{IDENTIFIER}.{profile}"),
        _ => IDENTIFIER.to_owned(),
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
/// reads any more. Takes a moment.
pub fn remove_browser_data() {
    remove_browser_data_in(&cache_dir());
}

fn remove_browser_data_in(dir: &Path) {
    let old = dir.join("EBWebView");
    if !old.is_dir() {
        return;
    }
    match std::fs::remove_dir_all(&old) {
        Ok(()) => log::info!("removed the browser data of version 1"),
        // The next start tries again.
        Err(e) => log::warn!("could not remove the browser data of version 1: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_browser_data_goes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("EBWebView/Default/Cache")).unwrap();
        std::fs::write(dir.path().join("EBWebView/Default/Cache/data_0"), "x").unwrap();
        std::fs::create_dir(dir.path().join("covers")).unwrap();
        remove_browser_data_in(dir.path());
        assert!(!dir.path().join("EBWebView").exists());
        assert!(dir.path().join("covers").is_dir());
        remove_browser_data_in(dir.path());
    }
}
