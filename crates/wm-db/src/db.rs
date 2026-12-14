//! `Db` (port of `open.go`/`db.go`) and the query wrapper `Q`.

use crate::error::{Error, Result};
use crate::{lock, schema, seed};
use rusqlite::{Connection, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
    ckpt: Mutex<CheckpointState>,
}

/// Prepared statements kept per connection.
const STATEMENT_CACHE: usize = 128;

/// A busy database is checkpointed at least this often, even if its writes
/// never pause.
pub const CHECKPOINT_MAX_DELAY: Duration = Duration::from_secs(30);

/// What `checkpoint_tick` remembers between ticks.
struct CheckpointState {
    /// `total_changes` at the previous tick.
    seen: u64,
    /// `total_changes` at the last checkpoint.
    done: u64,
    /// When the first write not yet checkpointed was noticed.
    pending_since: Option<Instant>,
}

impl CheckpointState {
    fn new(changes: u64) -> Self {
        CheckpointState {
            seen: changes,
            done: changes,
            pending_since: None,
        }
    }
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
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        // Write-ahead log: a commit appends to `-wal` instead of creating,
        // syncing and deleting a rollback journal (about 4.5 ms per commit on
        // Windows). With `synchronous=NORMAL` a commit is not fsynced; the
        // daemon checkpoints the log into the main file once writes go quiet
        // and at shutdown (`checkpoint_tick`, `checkpoint`), so only an OS
        // crash or power cut in that short window can lose the latest commits,
        // and never corrupts the file. A crash of the process itself loses
        // nothing. The Go build opens with journal_mode(DELETE), which turns
        // WAL off again; both directions are safe.
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            // Filesystems without shared memory (network drives) refuse WAL:
            // keep the rollback journal and full syncs there.
            conn.pragma_update(None, "journal_mode", "DELETE")?;
        } else {
            conn.pragma_update(None, "synchronous", "NORMAL")?;
        }
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // The repo has about 90 distinct statements; rusqlite caches 16 by
        // default, so most `prepare_cached` calls would re-prepare.
        conn.set_prepared_statement_cache_capacity(STATEMENT_CACHE);
        lock::with_migration_lock(&data_dir, || schema::apply(&conn, &data_dir))?;
        lock::with_migration_lock(&data_dir, || {
            seed::ensure_ready_url_patterns_seeded(&Q::new(&conn, &data_dir))
        })?;
        let changes = conn.total_changes();
        let db = Db {
            conn: Mutex::new(conn),
            data_dir,
            ckpt: Mutex::new(CheckpointState::new(changes)),
        };
        // Folds a log left by a crashed daemon into the main file right away.
        let _ = db.checkpoint();
        Ok(db)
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

    /// Copies every committed transaction from the write-ahead log into the
    /// main database file, syncs it and empties the log
    /// (`wal_checkpoint(TRUNCATE)`). A no-op without WAL. Called at shutdown
    /// and by `checkpoint_tick`.
    pub fn checkpoint(&self) -> Result<()> {
        let conn = self.guard();
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        let changes = conn.total_changes();
        drop(conn);
        if busy != 0 {
            // Another connection (a test, an external tool) holds a read
            // lock; the next tick tries again.
            return Err(Error::msg("checkpoint blocked by another connection"));
        }
        let mut s = self.ckpt.lock().unwrap_or_else(|e| e.into_inner());
        s.seen = changes;
        s.done = changes;
        s.pending_since = None;
        Ok(())
    }

    /// Called periodically: checkpoints once the database has been written to
    /// and then stayed quiet for a whole tick, or when writes have kept coming
    /// for `CHECKPOINT_MAX_DELAY`. Returns whether it checkpointed.
    pub fn checkpoint_tick(&self) -> Result<bool> {
        let changes = self.guard().total_changes();
        let due = {
            let mut s = self.ckpt.lock().unwrap_or_else(|e| e.into_inner());
            if changes == s.done {
                return Ok(false);
            }
            let since = *s.pending_since.get_or_insert_with(Instant::now);
            let quiet = changes == s.seen;
            s.seen = changes;
            quiet || since.elapsed() >= CHECKPOINT_MAX_DELAY
        };
        if due {
            self.checkpoint()?;
        }
        Ok(due)
    }

    /// Closes the connection, reporting a failure. The last connection to
    /// close also checkpoints the log and removes it.
    pub fn close(self) -> Result<()> {
        let _ = self.checkpoint();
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
