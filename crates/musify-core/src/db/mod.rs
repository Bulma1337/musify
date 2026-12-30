//! Local SQLite database (`musify.db` in the app data folder): downloads and listening history.
//!
//! One connection behind a mutex is plenty for this workload. Never call [`Db::with`] on the UI
//! thread: it blocks, so callers run it on the I/O threads (`crate::io`).

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

/// Schema migrations, applied in order; `PRAGMA user_version` stores how many ran.
///
/// Databases of released versions are in use: only append new ones.
const MIGRATIONS: &[(&str, &str)] = &[
    ("downloads", include_str!("migrations/0001_downloads.sql")),
    ("history", include_str!("migrations/0002_history.sql")),
    ("lyrics", include_str!("migrations/0003_lyrics.sql")),
];

pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> rusqlite::Result<Self> {
        conn.pragma_update(None, "foreign_keys", true)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Runs `f` with the connection. Blocks; keep it off the UI thread.
    pub fn with<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> Result<T, String> {
        // A panic while holding the lock leaves the connection itself intact, so recover it.
        let mut conn = self.conn.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut conn).map_err(|e| e.to_string())
    }
}

fn migrate(conn: &mut Connection) -> rusqlite::Result<()> {
    let done: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (index, (name, sql)) in MIGRATIONS.iter().enumerate().skip(done.max(0) as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
        log::info!("database migration {} ({name}) applied", index + 1);
    }
    Ok(())
}

/// Opens `musify.db` in `dir`, the app data folder (`crate::paths::data_dir`). A database that
/// can't be opened (corrupt) is moved aside so the app still starts; as a last resort it runs in
/// memory.
pub fn open_app_db(dir: &Path) -> Arc<Db> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        log::error!("cannot create the app data folder: {e}");
    }
    let path = dir.join("musify.db");
    // Database file from before the rename (Navify): take it over once.
    let old = dir.join("navify.db");
    if !path.exists() && old.exists() {
        for suffix in ["", "-wal", "-shm"] {
            let from = dir.join(format!("navify.db{suffix}"));
            if from.exists() {
                let _ = std::fs::rename(&from, dir.join(format!("musify.db{suffix}")));
            }
        }
    }
    match Db::open(&path) {
        Ok(db) => return Arc::new(db),
        Err(e) => log::error!("cannot open the database, moving it aside: {e}"),
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = std::fs::rename(&path, dir.join(format!("musify.db.broken-{stamp}")));
    Db::open(&path).map(Arc::new).unwrap_or_else(|e| {
        log::error!("cannot create a new database, using memory: {e}");
        Arc::new(Db::open_in_memory().expect("in-memory database"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_once() {
        let db = Db::open_in_memory().unwrap();
        let version: i64 = db
            .with(|c| c.query_row("PRAGMA user_version", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        // Running again is a no-op.
        db.with(migrate).unwrap();
    }

    #[test]
    fn reopening_a_file_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reopen.db");
        {
            let db = Db::open(&path).unwrap();
            db.with(|c| {
                c.execute(
                    "INSERT INTO play_history (server_id, track_id, started_at, played_ms, duration_ms,
                       completed, skipped, title, artist, tz_offset_min)
                     VALUES ('s', 't', 1, 2, 3, 1, 0, 'Title', 'Artist', 60)",
                    [],
                )
            })
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let count: i64 = db
            .with(|c| c.query_row("SELECT COUNT(*) FROM play_history", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn a_broken_database_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("musify.db"),
            "this is not a database".repeat(100),
        )
        .unwrap();
        let db = open_app_db(dir.path());
        db.with(|c| c.query_row("SELECT COUNT(*) FROM downloads", [], |r| r.get::<_, i64>(0)))
            .unwrap();
        let aside = std::fs::read_dir(dir.path()).unwrap().flatten().any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("musify.db.broken-")
        });
        assert!(aside);
    }
}
