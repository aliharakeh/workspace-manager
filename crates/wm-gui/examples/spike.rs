//! Phase 3 spike: runs the GUI directly. Set `WM_DAEMON` to the
//! `workspace-manager` executable and `WM_DATA_DIR` to an isolated folder.
fn main() {
    wm_gui::run();
}
