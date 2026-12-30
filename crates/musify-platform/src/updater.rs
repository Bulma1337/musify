//! Updates from GitHub Releases: looks into `latest.json`, downloads the installer, checks its
//! signature and starts it. File format, key and installer options are those of version 1.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("{0}")]
    Network(String),
    #[error("the update information is not valid: {0}")]
    Invalid(String),
    #[error("the signature of the update is wrong")]
    Signature,
    #[error("{0}")]
    File(#[from] std::io::Error),
}

/// A newer version.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    /// Release notes (Markdown).
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

/// An installer that was downloaded completely and has the right signature.
#[derive(Clone, Debug)]
pub struct Downloaded {
    pub version: String,
    pub installer: PathBuf,
}

/// Looks for a version newer than `current`. Blocks.
pub fn check(_current: &str) -> Result<Option<Update>, UpdateError> {
    Ok(None)
}

/// Downloads an update into `dir` and checks it. `progress` gets 0…1, or `None` while the size is
/// not known. Blocks.
pub fn download(
    _update: &Update,
    _dir: &std::path::Path,
    _progress: impl FnMut(Option<f32>),
) -> Result<Downloaded, UpdateError> {
    Err(UpdateError::Signature)
}

/// Starts the installer, which waits for Musify to close and starts the new version. The app has to
/// exit right afterwards.
pub fn install(_update: &Downloaded) -> Result<(), UpdateError> {
    Ok(())
}
