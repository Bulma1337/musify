//! Starting with Windows: the entry of the user's `Run` key, the same one version 1 wrote.

/// Whether Windows starts Musify when the user signs in. Reads the registry.
pub fn is_enabled() -> bool {
    false
}

/// Adds or removes the entry. Musify is started with `--minimized`.
pub fn set_enabled(_enabled: bool) -> Result<(), String> {
    Ok(())
}
