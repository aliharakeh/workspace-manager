//! The MCP server (stdio) for external coding agents (port of `mcp/`): a
//! hand-rolled newline-delimited JSON-RPC 2.0 loop, the daemon connection as
//! an `agent` client, and the `wm_*` tools.
//!
//! Stdout is reserved for JSON-RPC; diagnostics go to stderr.

mod daemon;
mod server;
mod tools;

pub use daemon::DaemonLink;
pub use server::{handle_line, serve};
pub use tools::{Output, Tool, all_tools, covered_methods, tool_schemas};

/// Serves MCP on the process's stdin/stdout until the client closes stdin,
/// talking to the daemon the environment names (`WM_DATA_DIR`, `WM_SOCKET`,
/// `WM_DAEMON`) and starting it on demand.
pub fn run() -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        serve(
            tokio::io::stdin(),
            tokio::io::stdout(),
            DaemonLink::from_env(),
        )
        .await
    })
}
