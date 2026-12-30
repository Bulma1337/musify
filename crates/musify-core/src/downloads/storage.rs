//! Disk side of the downloads folder: sizes and moving Musify's files to another folder.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MoveProgress {
    pub moved_bytes: u64,
    pub total_bytes: u64,
    pub moved_files: u64,
    pub total_files: u64,
    pub done: bool,
}

/// Total size of all files below `dir` (0 when it does not exist).
pub fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Why a move failed, and whether its files may now be in both folders.
#[derive(Debug)]
pub struct MoveError {
    pub message: String,
    pub split: bool,
}

fn same_or_nested(a: &Path, b: &Path) -> bool {
    let a = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let b = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    a.starts_with(&b) || b.starts_with(&a)
}

/// Where a copy to `to` is written until it is complete.
fn temp_path(to: &Path) -> PathBuf {
    let mut temp = to.as_os_str().to_owned();
    temp.push(".moving");
    PathBuf::from(temp)
}

/// Moves a file; across drives (where `rename` fails) it is copied and the source deleted. The copy
/// gets its name only once it is complete, so a quit in between never leaves half a file there.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let temp = temp_path(to);
    if let Err(e) = fs::copy(from, &temp).and_then(|_| fs::rename(&temp, to)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    if let Err(e) = fs::remove_file(from) {
        let _ = fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    let mut left = fs::metadata(a)?.len();
    if fs::metadata(b)?.len() != left {
        return Ok(false);
    }
    let (mut a, mut b) = (fs::File::open(a)?, fs::File::open(b)?);
    let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    while left > 0 {
        let n = left.min(x.len() as u64) as usize;
        a.read_exact(&mut x[..n])?;
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
        left -= n as u64;
    }
    Ok(true)
}

/// Removes the folders that held `files` (relative to `root`) as far as they are empty now. Other
/// empty folders are not ours to delete.
fn remove_emptied_dirs(root: &Path, files: &[PathBuf]) {
    for rel in files {
        for dir in rel
            .ancestors()
            .skip(1)
            .take_while(|d| !d.as_os_str().is_empty())
        {
            if fs::remove_dir(root.join(dir)).is_err() {
                break;
            }
        }
    }
}

/// Moves `files` (relative to `old`) to `new`, keeping the layout; nothing else in either folder is
/// touched. If anything fails, files that were already moved go back, so the downloads never end up
/// split across two folders. `resume` finishes a move that a quit interrupted: what has arrived
/// counts as moved.
pub fn move_files(
    old: &Path,
    new: &Path,
    files: &[PathBuf],
    resume: bool,
    progress: &mut dyn FnMut(MoveProgress),
) -> Result<(), MoveError> {
    // When resuming, earlier files may be over there already, whatever goes wrong now.
    let early = |message: String| MoveError {
        message,
        split: resume,
    };
    if new.as_os_str().is_empty() {
        return Err(early("no folder given".into()));
    }
    fs::create_dir_all(new).map_err(|e| early(format!("cannot create the folder: {e}")))?;
    if same_or_nested(old, new) {
        return Err(early(
            "the new folder must be separate from the current one".into(),
        ));
    }
    // (relative path, size, already in the new folder)
    let mut plan: Vec<(&PathBuf, u64, bool)> = Vec::new();
    for rel in files {
        let (from, to) = (old.join(rel), new.join(rel));
        if resume {
            // What the interrupted copy left behind.
            let _ = fs::remove_file(temp_path(&to));
        }
        match fs::metadata(&from) {
            Ok(meta) if meta.is_file() => {
                // Existing files in the target would be overwritten; refuse instead, unless it is
                // the copy this move made before it was interrupted.
                if to.exists() && !(resume && same_content(&from, &to).unwrap_or(false)) {
                    return Err(early(format!(
                        "the target already contains {}",
                        rel.display()
                    )));
                }
                plan.push((rel, meta.len(), false));
            }
            _ => {
                if resume
                    && let Ok(meta) = fs::metadata(&to)
                    && meta.is_file()
                {
                    plan.push((rel, meta.len(), true));
                }
            }
        }
    }
    let total_bytes: u64 = plan.iter().map(|(_, size, _)| size).sum();
    let total_files = plan.len() as u64;

    // Arrived files are listed first: a failure takes them back as well.
    plan.sort_by_key(|&(_, _, arrived)| !arrived);
    let mut moved: Vec<&PathBuf> = Vec::new();
    let mut moved_bytes = 0;
    progress(MoveProgress {
        moved_bytes,
        total_bytes,
        moved_files: 0,
        total_files,
        done: false,
    });
    for &(rel, size, arrived) in &plan {
        let (from, to) = (old.join(rel), new.join(rel));
        // Not only resumed files: two records can name one file in different letter case.
        if !arrived && (from.exists() || !to.exists()) {
            let result = to
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| move_file(&from, &to));
            if let Err(e) = result {
                let mut split = false;
                for back in moved.iter().rev() {
                    split |= move_file(&new.join(back), &old.join(back)).is_err();
                }
                remove_emptied_dirs(new, files);
                return Err(MoveError {
                    message: format!("cannot move {}: {e}", rel.display()),
                    split,
                });
            }
        }
        moved.push(rel);
        moved_bytes += size;
        progress(MoveProgress {
            moved_bytes,
            total_bytes,
            moved_files: moved.len() as u64,
            total_files,
            done: false,
        });
    }
    remove_emptied_dirs(old, files);
    progress(MoveProgress {
        moved_bytes,
        total_bytes,
        moved_files: total_files,
        total_files,
        done: true,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    fn move_listed(
        old: &Path,
        new: &Path,
        files: &[&str],
        progress: &mut dyn FnMut(MoveProgress),
    ) -> Result<(), String> {
        let files: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
        move_files(old, new, &files, false, progress).map_err(|e| e.message)
    }

    #[test]
    fn moves_files_and_reports_progress() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let new = root.path().join("new");
        write(&old.join("Home/A/B/01 x.flac"), 100);
        write(&old.join("Home/A/B/cover.jpg"), 20);
        write(&old.join(".partial/abc.part"), 5);

        let mut seen = Vec::new();
        let files = [
            "Home/A/B/01 x.flac",
            "Home/A/B/cover.jpg",
            ".partial/abc.part",
        ];
        move_listed(&old, &new, &files, &mut |p| seen.push(p)).unwrap();

        assert_eq!(fs::read(new.join("Home/A/B/01 x.flac")).unwrap().len(), 100);
        assert!(new.join("Home/A/B/cover.jpg").is_file());
        assert!(new.join(".partial/abc.part").is_file());
        assert!(!old.join("Home").exists(), "emptied folders are removed");
        let last = seen.last().unwrap();
        assert!(last.done);
        assert_eq!(
            (last.moved_bytes, last.total_bytes, last.moved_files),
            (125, 125, 3)
        );
        assert!(
            seen.windows(2)
                .all(|w| w[0].moved_bytes <= w[1].moved_bytes)
        );
        assert_eq!(dir_size(&new), 125);
    }

    #[test]
    fn rejects_nested_or_identical_targets() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        write(&old.join("a.flac"), 1);
        assert!(move_listed(&old, &old, &["a.flac"], &mut |_| {}).is_err());
        assert!(move_listed(&old, &old.join("inner"), &["a.flac"], &mut |_| {}).is_err());
        assert!(move_listed(&old, root.path(), &["a.flac"], &mut |_| {}).is_err());
        assert!(old.join("a.flac").is_file());
    }

    #[test]
    fn refuses_to_overwrite_and_leaves_everything_in_place() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let new = root.path().join("new");
        write(&old.join("a/1.flac"), 10);
        write(&old.join("a/2.flac"), 10);
        write(&new.join("a/2.flac"), 99);
        let err = move_listed(&old, &new, &["a/1.flac", "a/2.flac"], &mut |_| {}).unwrap_err();
        assert!(err.contains("already contains"), "{err}");
        assert!(old.join("a/1.flac").is_file() && old.join("a/2.flac").is_file());
        assert_eq!(fs::read(new.join("a/2.flac")).unwrap().len(), 99);
    }

    #[test]
    fn a_missing_source_folder_is_an_empty_move() {
        let root = tempfile::tempdir().unwrap();
        let new = root.path().join("new");
        move_listed(&root.path().join("nothing"), &new, &[], &mut |_| {}).unwrap();
        assert!(new.is_dir());
    }

    #[test]
    fn leaves_the_users_files_and_folders_alone() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old");
        let new = root.path().join("new");
        write(&old.join("Home/A/B/01 x.flac"), 10);
        write(&old.join("holiday.jpg"), 3);
        write(&old.join("Other/song.mp3"), 4);
        fs::create_dir_all(old.join("Empty")).unwrap();

        move_listed(&old, &new, &["Home/A/B/01 x.flac"], &mut |_| {}).unwrap();

        assert!(new.join("Home/A/B/01 x.flac").is_file());
        assert!(!old.join("Home").exists());
        assert!(old.join("holiday.jpg").is_file() && old.join("Other/song.mp3").is_file());
        assert!(old.join("Empty").is_dir());
        assert_eq!(dir_size(&new), 10);
    }

    #[test]
    fn dir_size_counts_nested_files() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("a/b/c.bin"), 30);
        write(&root.path().join("d.bin"), 12);
        assert_eq!(dir_size(root.path()), 42);
        assert_eq!(dir_size(&root.path().join("missing")), 0);
    }
}
