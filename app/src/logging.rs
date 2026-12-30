//! The log file, for finding out what went wrong: `logs/Musify.log` in the cache folder, as before.
//! Never contains addresses with credentials (`http::redact_url`).

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::Path;

use log::{LevelFilter, Log, Metadata, Record};
use parking_lot::Mutex;

/// A new file is begun when the old one is this large; one old file is kept.
const MAX_BYTES: u64 = 2 << 20;

struct FileLog {
    file: Mutex<Option<File>>,
}

impl Log for FileLog {
    fn enabled(&self, metadata: &Metadata) -> bool {
        // Of other libraries only what may be a problem.
        let own = metadata.target().starts_with("musify");
        metadata.level()
            <= if own {
                LevelFilter::Info
            } else {
                LevelFilter::Warn
            }
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "[{}][{}][{}] {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            record.target(),
            record.level(),
            record.args()
        );
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
        if let Some(file) = &mut *self.file.lock() {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn flush(&self) {}
}

fn open(dir: &Path) -> std::io::Result<File> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("Musify.log");
    if path.metadata().is_ok_and(|info| info.len() > MAX_BYTES) {
        std::fs::rename(&path, dir.join("Musify.old.log"))?;
    }
    OpenOptions::new().create(true).append(true).open(path)
}

/// Starts logging. Panics are logged too.
pub fn start(dir: &Path) {
    let file = open(dir).map_err(|e| eprintln!("no log file: {e}")).ok();
    let log = FileLog {
        file: Mutex::new(file),
    };
    if log::set_boxed_logger(Box::new(log)).is_ok() {
        log::set_max_level(LevelFilter::Info);
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        usual(info);
    }));
}
