use std::io;
use std::process::Command;

use crate::run::spawn_detached;

/// Shows `path` in the system file manager.
pub fn open_folder(path: &str) -> io::Result<()> {
    // No hide_window on Windows: it would hide the Explorer window too.
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    spawn_detached(Command::new(program).arg(path))
}
