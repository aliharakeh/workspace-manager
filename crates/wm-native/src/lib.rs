//! OS helpers for the daemon and the GUI: processes, ports, editors, folders,
//! browser, notifications and pseudo-terminals. A port of `shared/native`.

mod browser;
mod editor;
mod error;
mod folder;
mod gpu;
mod notify;
mod ports;
mod process;
mod pty;
#[cfg(unix)]
#[path = "pty_unix.rs"]
mod pty_sys;
#[cfg(windows)]
#[path = "pty_windows.rs"]
mod pty_sys;
mod run;

pub use browser::open_url;
pub use editor::{Editor, editors, open_in_editor};
pub use error::{Error, Result};
pub use folder::open_folder;
pub use gpu::{
    GpuPreference, gpu_preference, gpu_preference_supported, parse_gpu_preference,
    set_gpu_preference, with_gpu_preference,
};
pub use notify::notify;
pub use ports::{
    ListeningProcess, USER_PORT_MAX, USER_PORT_MIN, list_listening_processes, parse_lsof,
    parse_netstat, parse_ss, parse_tasklist,
};
pub use process::{kill_pid, merge_terminal_env};
pub use pty::{DEFAULT_PTY_COLS, DEFAULT_PTY_ROWS, Pty};
pub use run::{RunResult, hide_window, run, spawn_detached};
