//! `Db` (port of `open.go`/`db.go`) and the query wrapper `Q`.

use crate::error::{Error, Result};
use crate::{lock, schema, seed};
use rusqlite::{Connection, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The database file name inside the data folder (`paths.go`).
pub const DB_FILE: &str = "workspace-manager.sqlite";

/// `<data dir>/workspace-manager.sqlite`.
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILE)
}

/// The SQLite database of one data folder: one connection behind a mutex,
/// like Go's `SetMaxOpenConns(1)`.
///
/// `Db` is `Send + Sync`. Calls are synchronous and hold the connection for
/// their whole duration, so the daemon should call them from
/// `tokio::task::spawn_blocking` (or a dedicated thread), never directly on an
/// async worker, and keep closures short. Do not call `with`/`tx` again from
/// inside a closure: use the `Q` you were given (it is the same connection).
///
/// Every repo method lives on [`Q`], so the same code runs outside a
/// transaction (`db.with`) and inside one (`db.tx`).
pub struct Db {
    conn: Mutex<Connection>,
    data_dir: PathBuf,
}

impl Db {
    /// Opens the database of the default data folder (`WM_DATA_DIR` or the
    /// platform default), like Go's `db.Open()`.
    pub fn open() -> Result<Db> {
        Db::open_in(wm_api::data_dir())
    }

    /// Opens (creating if needed) the database in `data_dir`: sets the
    /// pragmas, applies `schema.sql` and the upgrades under the migration
    /// lock, then seeds the ready-URL patterns under the lock.
    pub fn open_in(data_dir: impl Into<PathBuf>) -> Result<Db> {
        let data_dir = data_dir.into();
        std::fs::create_dir_all(&data_dir)?;
        let conn = Connection::open(db_path(&data_dir))?;
        // The Go DSN: foreign_keys(1), journal_mode(DELETE), busy_timeout(5000).
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        conn.pragma_update(None, "journal_mode", "DELETE")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        lock::with_migration_lock(&data_dir, || schema::apply(&conn, &data_dir))?;
        lock::with_migration_lock(&data_dir, || {
            seed::ensure_ready_url_patterns_seeded(&Q::new(&conn, &data_dir))
        })?;
        Ok(Db {
            conn: Mutex::new(conn),
            data_dir,
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn guard(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `f` with the repo methods, outside any explicit transaction (each
    /// statement commits on its own, as with Go's `*DB`).
    pub fn with<T>(&self, f: impl FnOnce(&Q<'_>) -> Result<T>) -> Result<T> {
        let conn = self.guard();
        f(&Q::new(&conn, &self.data_dir))
    }

    /// Runs `f` in one transaction: committed when it returns `Ok`, rolled
    /// back on `Err` or panic. Repo methods that need atomicity use a
    /// savepoint, so they nest inside this.
    pub fn tx<T>(&self, f: impl FnOnce(&Q<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.guard();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let out = f(&Q::new(&tx, &self.data_dir))?;
        tx.commit()?;
        Ok(out)
    }

    /// The raw connection (Go's `d.SQL`), for ad-hoc statements and tests.
    pub fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        f(&self.guard())
    }

    /// Closes the connection, reporting a failure.
    pub fn close(self) -> Result<()> {
        let conn = self.conn.into_inner().unwrap_or_else(|e| e.into_inner());
        conn.close().map_err(|(_, e)| Error::Sqlite(e))
    }
}

/// Every query and repo operation, over a borrowed connection or transaction
/// (`rusqlite::Transaction` derefs to `Connection`). Cheap to copy.
///
/// Go: the sqlc `Queries` plus the `DB` repo methods, which share one receiver
/// there too.
#[derive(Clone, Copy)]
pub struct Q<'a> {
    conn: &'a Connection,
    data_dir: &'a Path,
}

impl<'a> Q<'a> {
    /// `data_dir` is where the logos live (`<data_dir>/logos`).
    pub fn new(conn: &'a Connection, data_dir: &'a Path) -> Q<'a> {
        Q { conn, data_dir }
    }

    pub fn conn(&self) -> &'a Connection {
        self.conn
    }

    pub fn data_dir(&self) -> &'a Path {
        self.data_dir
    }

    /// Runs `f` atomically: a savepoint, so it is a transaction on its own at
    /// the top level and nests inside `Db::tx`. Port of the `BeginTx`/`Commit`
    /// pairs in the Go repo methods.
    pub fn atomic<T>(&self, f: impl FnOnce(&Q<'a>) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("SAVEPOINT wm_atomic")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("RELEASE wm_atomic")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self
                    .conn
                    .execute_batch("ROLLBACK TO wm_atomic; RELEASE wm_atomic");
                Err(e)
            }
        }
    }
}

/// Converts a boolean to SQLite's integer representation (`values.go`).
pub fn bool_int(v: bool) -> i64 {
    i64::from(v)
}
