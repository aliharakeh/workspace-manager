//! The `workspace-manager` executable: dispatches the mode named by the first
//! argument (`daemon`, `mcp`) or starts the desktop app (GPUI).

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    match mode.as_str() {
        "daemon" => {
            if let Err(e) = wm_daemon::run() {
                eprintln!("workspace-manager daemon: {e:#}");
                std::process::exit(1);
            }
        }
        "mcp" => {
            if let Err(e) = wm_mcp::run() {
                eprintln!("workspace-manager mcp: {e}");
                std::process::exit(1);
            }
        }
        _ => wm_gui::run(),
    }
}
