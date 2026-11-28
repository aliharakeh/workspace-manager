use std::io;
use std::process::Command;

use crate::run::{hide_window, spawn_detached};

/// Shows a URL in the system's default browser.
pub fn open_url(url: &str) -> io::Result<()> {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    hide_window(&mut cmd);
    spawn_detached(&mut cmd)
}
