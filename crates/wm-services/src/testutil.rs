//! Shared fixtures for the unit tests.

use std::sync::Arc;
use std::time::{Duration, Instant};
use wm_db::Db;

/// A database in a fresh data folder (its `backups/` live there too).
pub struct TestEnv {
    pub db: Arc<Db>,
    #[allow(dead_code)]
    pub dir: tempfile::TempDir,
}

impl TestEnv {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Db::open_in(dir.path()).unwrap());
        TestEnv { db, dir }
    }
}

/// Polls `cond` until it holds or `secs` pass.
pub fn wait_until(secs: u64, what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}
