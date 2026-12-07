# Architecture map

Workspace Manager has one owner of persistent data and running processes: the
`workspace-manager daemon` process. Desktop, editor and agent clients reach it
through the same RPC contract. Start with the crate that owns the behavior you
want to change.

## Where to look

| Responsibility | Source |
|---|---|
| Mode dispatch, Windows resources, console attach | `crates/workspace-manager` |
| Desktop connection, events, typed daemon calls | `crates/wm-gui/src/link.rs`, `api.rs`, `state/` |
| Desktop UI (shell, panels, theme, terminal) | `crates/wm-gui/src/shell`, `panels`, `ui`, `terminal_view.rs` |
| Git and worktree operations | `crates/wm-git` |
| Daemon startup and connection lifecycle | `crates/wm-daemon/src/lifecycle.rs` |
| RPC permissions, parameter decoding and private-value filtering | `crates/wm-daemon/src/handlers/` |
| Validation, data writes and change notifications | `crates/wm-daemon/src/ops/` |
| Running apps, terminals, templates and blueprints | `crates/wm-services` |
| Persistence, upgrades and repositories | `crates/wm-db` |
| Method registry, payloads and events | `crates/wm-api` |
| RPC transport and client startup/handshake | `crates/wm-rpc` |
| Operating-system integration | `crates/wm-native` |
| Agent tool definitions and stdio MCP protocol | `crates/wm-mcp` |

## Follow a request

For a desktop data operation, follow the typed call in `wm-gui/src/api.rs` to
the daemon handler, the operation or service, and the repository function. MCP
tools and editor clients call daemon methods directly. Only the daemon opens
SQLite, after acquiring the data-folder singleton lock. The GUI and each stdio
MCP client run as separate processes from the same executable.

Operations publish `dataChanged` after writes. Runner and blueprint services
publish their own events. The GUI's link maps these to UI events; editor clients
subscribe through their own connections.

## Database

`crates/wm-db/schema.sql` creates missing tables at every startup;
`schema.rs` holds explicit upgrades for existing databases (including the
named-run migration). Row models are in `models.rs`, the raw statements in
`queries.rs`, and the domain functions in `repo/` (workspaces, apps, config sets,
env vars, run configs, templates, ready URLs, settings, worktree links, config
copy). Workspace logos are files handled by `logos.rs`.

## MCP crate

`lib.rs` starts the stdio server; `server.rs` is the JSON-RPC layer;
`daemon.rs` holds the daemon connection and reference resolution. There are two
tools: `tools/get.rs` (`wm_get`, the query catalog) and `tools/execute.rs`
(`wm_execute`, the op catalog, the check pass and confirmation tokens);
`tools/runplan.rs` runs apps with temporary changes and `tools/matcher.rs` finds
near misses. The other `tools/<domain>.rs` modules are the handlers they
dispatch to. Permissions stay enforced by the daemon and the method registry.

## GUI crate

`shell/` composes the window (sidebar, workspace and app pages, palette,
settings); `panels/` holds one module per feature (run, config sets, env vars,
templates, git, notes, ports, ready URLs, blueprints, notifications, shortcuts,
terminal). `ui/` has the theme and fonts. `PANELS.md` is the guide for adding a
panel and `PARITY.md` records what differs from the earlier React app.

## Keeping changes readable

Split files at a responsibility boundary: an independent dialog, a domain's
repository operations or a tool handler. Keep small helpers with their caller
unless several domains need them. Preserve existing API signatures, events,
validation and transaction boundaries during structural changes.

See `AGENTS.md` for the detailed contracts and commands.
