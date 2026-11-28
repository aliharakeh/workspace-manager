//! The migration file lock (port of `migratelock*.go`).
//!
//! More than one process may open the database; the schema upgrade checks for a
//! column and then alters the table, which must not happen twice at once. The
//! second process waits for the first. `File::lock` is `flock(LOCK_EX)` on
//! unix and `LockFileEx(LOCKFILE_EXCLUSIVE_LOCK)` on Windows, exactly what the
//! Go files call.

use crate::error::Result;
use std::fs::OpenOptions;
use std::path::Path;

pub fn with_migration_lock<T>(data_dir: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    std::fs::create_dir_all(data_dir)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_dir.join("migrate.lock"))?;
    file.lock()?;
    let out = f();
    let _ = file.unlock();
    out
}
