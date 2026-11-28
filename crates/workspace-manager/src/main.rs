//! The `workspace-manager` executable: dispatches the mode named by the first
//! argument (`daemon`, `mcp`) or starts the desktop app (GPUI).
//!
//! Release builds on Windows use the GUI subsystem so the desktop app opens no
//! console. `mcp` and `daemon` still work: standard handles passed by the
//! parent (pipes of an MCP client, a redirect) are used as they are; when there
//! are none and the parent has a console, [`console::attach`] connects to it.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod console;

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    match mode.as_str() {
        "daemon" => {
            console::attach();
            if let Err(e) = wm_daemon::run() {
                eprintln!("workspace-manager daemon: {e:#}");
                std::process::exit(1);
            }
        }
        "mcp" => {
            console::attach();
            if let Err(e) = wm_mcp::run() {
                eprintln!("workspace-manager mcp: {e}");
                std::process::exit(1);
            }
        }
        _ => wm_gui::run(),
    }
}
