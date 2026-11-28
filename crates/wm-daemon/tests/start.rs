//! Port of `daemon/start_test.go`. Its own test binary because it sets
//! `WM_DATA_DIR` for the whole process.

#[test]
fn run_locks_before_opening_database() {
    let dir = tempfile::tempdir().unwrap();
    // SAFETY: the only test of this binary, so nothing else reads the environment.
    unsafe { std::env::set_var("WM_DATA_DIR", dir.path()) };
    let _lock = wm_daemon::acquire_lock(&wm_api::lock_path()).unwrap();
    assert!(wm_daemon::run().is_err(), "a competing daemon started");
    assert!(
        !dir.path().join(wm_db::DB_FILE).exists(),
        "competing startup touched the database"
    );
}
