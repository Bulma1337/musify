//! The `.lrc` next to a downloaded track (`<track>.lrc`): read first when showing lyrics (also
//! offline, and the user's own files work too), and written once a download finishes.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use super::lrc::{parse_lrc, to_lrc};
use crate::model::{Lyrics, LyricsSource, Track};
use crate::provider::{MusicProvider, ProviderError};

#[derive(Debug, thiserror::Error)]
pub enum SidecarError {
    #[error(transparent)]
    Lookup(#[from] ProviderError),
    #[error("cannot write the lyrics file: {0}")]
    Write(#[from] io::Error),
}

pub fn sidecar_path(audio_path: &Path) -> PathBuf {
    audio_path.with_extension("lrc")
}

/// The lyrics file next to the downloaded file at `audio_path`, parsed; `None` without a file or
/// when it has no text.
pub fn read_local_lyrics(audio_path: &Path) -> Option<Lyrics> {
    let path = sidecar_path(audio_path);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                log::warn!("cannot read {}: {e}", path.display());
            }
            return None;
        }
    };
    parse_lrc(&String::from_utf8_lossy(&bytes), LyricsSource::Local).filter(super::has_lines)
}

/// Writes the lyrics file unless one is already there: the user's own files are never overwritten.
fn write_sidecar(audio_path: &Path, text: &str) -> io::Result<Option<PathBuf>> {
    let path = sidecar_path(audio_path);
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
        Err(e) => return Err(e),
    };
    if let Err(e) = file.write_all(text.as_bytes()) {
        // A half written file would count as the user's from now on.
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    Ok(Some(path))
}

/// Looks up and saves the lyrics of a track whose download just finished (blocking). Returns the
/// file it wrote, so the downloads can remember it as theirs (only such a file is deleted with its
/// track); `None` when there was nothing to do.
pub fn save_sidecar(
    provider: &dyn MusicProvider,
    track: &Track,
    audio_path: &Path,
    online: bool,
) -> Result<Option<PathBuf>, SidecarError> {
    if provider.server().id != track.server_id
        || !audio_path.is_file()
        || sidecar_path(audio_path).exists()
    {
        return Ok(None);
    }
    let found = super::resolve(provider, track, None, online)?;
    let Some(lyrics) = found.lyrics.filter(super::has_lines) else {
        return Ok(None);
    };
    // The download may have been removed while the lookup ran.
    if !audio_path.is_file() {
        return Ok(None);
    }
    Ok(write_sidecar(audio_path, &to_lrc(&lyrics))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_file_next_to_the_track() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("01 Song.flac");
        assert_eq!(read_local_lyrics(&audio), None);

        fs::write(dir.path().join("01 Song.lrc"), "[00:01.00]hi").unwrap();
        let lyrics = read_local_lyrics(&audio).unwrap();
        assert!(lyrics.synced);
        assert_eq!(lyrics.source, LyricsSource::Local);
        assert_eq!(lyrics.lines[0].text, "hi");
    }

    #[test]
    fn a_file_without_text_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.mp3");
        fs::write(sidecar_path(&audio), "[ar:Nobody]\n").unwrap();
        assert_eq!(read_local_lyrics(&audio), None);
    }

    #[test]
    fn an_existing_file_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.opus");
        let written = write_sidecar(&audio, "first\n").unwrap();
        assert_eq!(written, Some(dir.path().join("song.lrc")));
        assert_eq!(write_sidecar(&audio, "second\n").unwrap(), None);
        assert_eq!(fs::read_to_string(sidecar_path(&audio)).unwrap(), "first\n");
    }
}
