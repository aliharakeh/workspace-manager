# Workspace Manager

A Rust workspace (edition 2024) that builds one executable with three modes: the
GPUI desktop app (default), `workspace-manager mcp` and `workspace-manager daemon`.
The daemon owns the database, the process runner and the blueprints. The GUI is
its client; it also runs git, the file dialogs and the path from terminal output
to the screen. The project was ported from Go/Wails/React (see
`docs/rust-migration-plan.md`); the wire protocol, database file and data folder
are unchanged.

## Layout

| Crate | Role |
|---|---|
| `crates/workspace-manager` | The binary. `src/main.rs` dispatches `daemon`, `mcp` or the GUI; `src/console.rs` attaches stdio for the console modes of the GUI-subsystem Windows release; `build.rs` embeds icon, manifest and version info from `build/windows`. |
| `crates/wm-api` | The contract both sides use: `methods.rs` (the method registry, with the `agent` flag), `events.rs`, `core.rs` (data folder, socket path, `VERSION`, error kinds), `types/` (JSON payloads), `util/` (pure helpers). `tests/fixtures/contract` are the recorded payload fixtures. |
| `crates/wm-rpc` | The wire protocol: `server.rs`, `conn.rs`, `wire.rs`, `transport.rs` (unix socket + TCP) and `client.rs` (dial, hello, auto-start). |
| `crates/wm-native` | OS helpers: process, ports, editor, folder, browser, notifications, PTY (`pty*.rs`). |
| `crates/wm-db` | SQLite (rusqlite). `schema.sql` (run at every startup), `schema.rs` (explicit upgrades, named-run migration), `repo/` (queries per domain), `logos.rs`, `lock.rs`, `seed.rs`. Only the daemon opens the database. |
| `crates/wm-services` | Runner, terminal buffer, ready URLs, templates (handlebars), env providers, diagnostics, blueprints, notifier. |
| `crates/wm-daemon` | `lifecycle.rs` (data-folder lock, socket/TCP, idle exit, `hello`, `server.stop`, method/handler check), `handlers/` (one handler per method; applies client-kind rules), `ops/` (every operation, with validation; each write is announced through a `Publisher`). |
| `crates/wm-mcp` | The MCP server (stdio) for external coding agents; an `agent` client of the daemon, starts it on demand. See its README. |
| `crates/wm-git` | Git and worktrees (`git.rs`, `links.rs`, `ops.rs`), reading what it needs from the daemon through a backend trait. |
| `crates/wm-gui` | The GPUI app: `link.rs` (connection to the daemon, auto-start, resubscribe, stale-daemon stop), `api.rs` (typed daemon calls), `state/`, `shell/`, `panels/`, `ui/` (theme, fonts), `terminal_view.rs`. `PANELS.md` and `PARITY.md` document the UI. |
| `build/` | Windows icon, manifest, version info and NSIS installer; macOS plists; the release exe goes to `build/bin-rust`. |

## Who does what

| Daemon | GUI process only |
|---|---|
| Database, migrations, seed | File and folder pickers, path validation, opening URLs/editors |
| Workspaces, apps, config sets, env vars, templates, run configs, package scripts, ready-URL patterns, ports | — |
| The runner: PTYs, sessions, terminal buffer, ready-URL and idle detection, template apply/restore, OS notifications | Git and worktrees (`wm-git`) |
| Settings (served to the GUI only) | Turning daemon events into UI updates; terminal rendering, resize and catch-up calls |
| Blueprints: CRUD and the runner | |

## How the pieces talk

- **Protocol.** One JSON message per line over a unix socket in the data folder
  (`wmd.sock`): `{id, method, params}` -> `{id, result}` or
  `{id, error:{code, message, kind}}`, plus pushed `{event, data}`
  notifications. Requests run concurrently per connection.
- **TCP endpoint.** Node cannot open the unix socket on Windows, so the daemon
  also listens on `127.0.0.1:<port>` and publishes `{addr, token}` in
  `wmd.endpoint` (mode 0600) in the data folder. A TCP connection must put the
  token in its `hello` (`ClientInfo.token`) before anything else runs; unix
  connections need none. AF_UNIX paths are limited to ~108 characters, so a long
  `WM_DATA_DIR` stops the daemon from starting.
- **Client kinds.** Every client's first call is `hello`, stating `gui` or
  `agent`; the rpc layer refuses every other call until it has. Methods marked
  `agent: false` in `wm-api/src/methods.rs` are refused to agent clients
  (settings, the worktree support methods, `configSets.applyChanges`, terminal
  resizes), and env vars/templates marked `private` are blanked for agents.
  Private env vars and templates allow value/content-only replacements and
  deletion, but not renaming or making public. A client that omits its kind is an
  agent, the least-privileged kind, never the GUI. Any new secret-like value needs
  the same treatment in `wm-daemon/src/handlers`.
- **Lifecycle.** The daemon takes a lock in the data folder: one instance per
  data folder. `Link` (GUI) and the MCP server start it on demand
  (`wm_rpc::start_daemon` launches the same executable in `daemon` mode, detached,
  or uses `WM_DAEMON`). It exits after ten idle minutes with no client connected
  and nothing running. **Quitting the GUI does not stop the apps it started.**
  `WM_DATA_DIR` moves every end to another data folder (tests, sandboxes).
- **Stale daemon.** On connect, the GUI compares the daemon's version (from
  `hello`) with its own `wm_api::VERSION`; when they differ it calls `server.stop`
  once and reconnects, so the next dial starts the current build. The version is
  `WM_VERSION` at build time, else `git describe`, else the Cargo version
  (`crates/wm-api/build.rs`).
- **Events.** `runnerEvent` carries `{appId, event}`, `blueprintEvent` a
  `BlueprintLogEvent`, `dataChanged` an `api.DataChanged`. Keep the names and
  payload shapes. After a reconnect the GUI reloads its lists.
- **Writes announce themselves.** Every write goes through `ops`, which reports
  it as a `dataChanged` event (`DataChanged{entity, ids}`) so the UI refreshes:
  it reloads the lists on `app`/`workspace` and the open app's panels when its
  ids include the selected app. `ops` `changed` ids are app ids (workspace ids for
  a workspace), never row or config set ids; resolve them when a write only knows
  a child row. Git writes are announced by the GUI itself. A new kind of app data
  must be added to the GUI's app-data entity list (`wm-gui/src/state`).
- **The runner's terminal output** is raw bytes, base64-encoded in `LogEvent`;
  `wm-services/src/terminal.rs` keeps a plain-text copy for line-based work such
  as ready-URL detection. The GUI feeds `runnerEvent` into its terminal
  (`terminal_view.rs`) and catches up on a late open with `runner.output`.
- **No AI in the GUI.** External agents use `workspace-manager mcp`.
  `configSets.applyChanges` stays in the daemon (GUI-only) but nothing calls it.

## Rules

- Adding a daemon operation: add the method constant and registry entry in
  `wm-api/src/methods.rs` (set `agent`), put the operation in `wm-daemon/src/ops`
  (or a service), register a handler in `wm-daemon/src/handlers`, then add the
  typed call in `wm-gui/src/api.rs`. The daemon refuses to start if a method has
  no handler or a handler has no method. Param names must match the JSON keys the
  GUI sends.
- The MCP server has two tools: `wm_get` (every read, by `query`) and
  `wm_execute` (every write and run, as ordered `steps` plus a `run`). Exposing a
  new agent method means adding a query to `QUERIES` in `wm-mcp/src/tools/get.rs`
  or an op to `OPS` in `tools/execute.rs`, listing the daemon methods it calls;
  the handler code lives in `tools/<domain>.rs`. A test fails when a method with
  `agent: true` is reachable by neither, and when either one uses a GUI-only
  method. Don't add tools. `wm_execute` checks every step before writing (names,
  near-miss labels that need the user's confirmation token, private and shared
  rules) and stops at the first error. Map typed errors by kind.
  `crates/wm-mcp/tests/fixtures/tools_list.json` pins the tool list
  (`WM_UPDATE_FIXTURES=1` regenerates it).
- GUI-only operations (git, dialogs) live in `wm-git` or `wm-gui`; they reach
  data only through daemon calls, never the database.
- Schema changes: edit `crates/wm-db/schema.sql` and the query code in
  `wm-db/src/repo`. `schema.sql` runs at every startup with `IF NOT EXISTS`
  statements, so it only creates missing tables: a change to an existing table
  needs explicit upgrade code in `wm-db/src/schema.rs`. Migrations run under a
  file lock (`wm-db/src/lock.rs`). Existing databases written by the Go build
  must keep opening (`wm-db/tests/fixtures/go-current.db`).
- Env var options: a variable can be a choice. `env_vars.options` (JSON
  `[{label, value}]`) and `selected` (a label) sit next to `value`, which always
  equals the selected option's value, so readers of `value` need no change. Write
  through `wm_db::repo::env_vars::env_store` (and its value variant) so the three
  columns stay consistent (a value edit on a choice edits the selected option; the
  first option is selected by default). Option values are secret-like:
  `hide_env_var` blanks them for agents and agents cannot change the options or
  choice of a private variable. Copy-from and bundle export/import carry them;
  `wm_execute` `env.set` takes `options` and `selected`, `env.select` sets the
  selection.
- Shared config: a workspace owns config sets of env vars (`workspace_config_sets`,
  `workspace_env_vars`; `wm-daemon/src/ops/shared.rs`). An app config set links to
  one of them by hand (`config_sets.shared_set_id`, `configSets.linkShared`, any
  set whatever the names) and takes **all** its variables as ordinary `env_vars`
  rows that carry `shared_var_id`; a variable added to the shared set later is
  mirrored into every linked config set (`mirror_shared_set` in
  `ops/sharedlinks.rs`), and `sharedLinks.refresh` re-checks all links (the GUI
  calls it at startup; it never runs a script). Those rows are **live and
  read-only**: every write to a workspace variable (`sharedVars.update`/`delete`,
  through `merge_env_update`) rewrites or removes them in the same transaction, so
  the runner, templates, compare and export keep reading `env_vars.value`. Never
  write a shared row through `envVars.*`, an env import or `copyFrom` (they refuse
  or skip it); a new write path to `env_vars` must check `shared_var_id`. A rename
  that collides with a variable in a linked config set is refused, naming where.
  Private shared values follow the same rules as app variables (`hide_shared_var`
  in `handlers/shared.rs`). A bundle records the shared sets and each config set's
  link and keys (version 2; an export without shared config stays version 1).
  Shared writes announce `sharedSet` (workspace id) plus `envVar` for the apps they
  touched; the UI listens to `sharedSet`. The `shared.*` ops of `wm_execute` edit
  shared config over MCP.
- A config set holds any number of **named run configurations**, each with
  sequential or parallel commands. `run_configs.kind` is a stable key (legacy
  `dev`/`prod`/`build`/`setup` or a custom key), independent of the editable
  `name`. `detect_ready` controls ready-URL and idle detection. New apps/sets
  start empty. `runConfig.list`/`get`/`save`/`delete` manage them; `runner.start`
  takes the key. Legacy runner methods remain aliases for their original keys. One
  session per app still protects template apply/restore. The named-run migration
  preserves ids and commands and writes
  `backups/run-configs-before-named-*.json` beside the database before upgrading.
  Bundle version 4 carries names and readiness; older bundles still import.
  `CopyParts.run_configs` selects whole configurations by key; old per-kind
  command selectors remain supported. Workspace Start all prefers a populated
  `dev`, then a readiness-enabled configuration, then the first with commands.
- Temporary runs: `runner.start` (and `runner.startWorkspace`, per app id) take
  optional `overrides` (`RunOverrides`: `vars` `{KEY: {value}|{selected}, add}`
  and replacement `commands`). The runner checks labels exactly, layers the
  values last over the set's variables and env script output before the
  templates are filled, keeps them on reload (the GUI reload only while the
  active set is the same) and never stores them; the status reports
  `temporary` and `overriddenKeys`, and the GUI badge shows it. Temporary
  commands get negative ids. The MCP `run` of `wm_execute` builds on this:
  `persist` saves to the base set or a new one; linked shared variables are
  written only with `persistShared`.
- Apps are listed by `apps.sort_order` (per workspace), not by name: new apps go
  last and `apps.reorder` rewrites the order. The UI must not re-sort by name.
- Workspace logos are files, like note images: the daemon writes them to
  `<data folder>/logos/logo-*.{png,jpeg,gif}` (`wm-db/src/logos.rs`) and
  `workspaces.icon` holds only the file name. Clients send `logo_data` (base64 or
  a data URL; `""` removes, omitted keeps), get `logo_path`, and read the image
  with `workspaces.logo`. Writes and deletes remove the old file. A bundle carries
  the image as a data URL in `workspace.icon`.
- Workspaces are listed by `workspaces.sort_order` (new ones go last,
  `workspaces.reorder` rewrites the order) and carry a `pinned` flag
  (`workspaces.setPinned`); clients show pinned first, then the saved order, and
  must not re-sort by name. Collapse state in the sidebar stays per-device.
- Blueprints: the runner is `wm-services/src/blueprints.rs`. When you change the
  runner or the placeholder set (`{{app_name}}`, `{{folder_name}}`, `{{app_dir}}`),
  update the preview in the GUI's new-app-from-blueprint dialog
  (`wm-gui/src/panels/blueprints`).
- Git and worktrees go through `wm-git`: the main worktree and the app's own
  worktree can never be removed; a worktree can run the app's configs through
  `runner.startIn` (the GUI resolves the folders and asks the daemon); shared paths
  (`worktree_links`, stored by the daemon) link a worktree's loose files back to
  the app's folder and are added to the repo's `info/exclude`.
- Notification setting keys live in `wm-services/src/notifier.rs` and are mirrored
  in `wm-gui/src/state/settings.rs`; keep them in sync (a test pins the key
  strings). The daemon sends the OS notifications.
- The Rust types in `wm-api/src/types` are the single source of the JSON payloads;
  tags and names must match the recorded fixtures in
  `wm-api/tests/fixtures/contract`.
- Windows release builds use the GUI subsystem (no console window). `mcp` and
  `daemon` use the standard handles their parent passes (pipes) and otherwise
  attach to the parent console (`console.rs`). The daemon is spawned detached with
  no window (`wm_rpc::client`).

## Commands

From the repo root:

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
./build.ps1                    # release exe -> build/bin-rust/workspace-manager.exe, then cargo clean
```

**Builds:** always build the app with `./build.ps1`. It builds in release mode,
copies the exe to `build/bin-rust/` and then runs `cargo clean`. The exe always
goes to `build/bin-rust`; don't build into another folder with `-OutDir` (only
`bench/setup.ps1` does, for its own copy under `target/bench`).
Before building, the script closes every running copy of
`build/bin-rust/workspace-manager.exe` (GUI, `daemon`, `mcp`): the GUI and
`mcp` clients first, since they restart the daemon on demand, then the daemon
with `server.stop` (through its TCP endpoint; it stops the apps it runs), and it
checks again before copying the exe. `./build.ps1 -CloseOnly` does only that.
The daemon of the default data folder (or `WM_DATA_DIR`) is stopped cleanly; a
daemon of another data folder is ended.
Don't use `cargo build --release` by hand or leave artifacts in `target/`.
`-KeepTarget` skips the clean; only `bench/setup.ps1` uses it, because its files
live under `target/bench`.

Environment: `WM_DATA_DIR` isolates the data folder (always set it for tests and
experiments); `WM_DAEMON` overrides the executable clients start in `daemon` mode
(it must accept the `daemon` argument); `WM_SOCKET` points the MCP server at a
specific socket; `WM_VERSION` overrides the build version.

A stale daemon keeps running after a rebuild until the GUI replaces it (see
"Stale daemon"); stop it by hand with the `server.stop` method (for example
`cargo run -p wm-rpc --example ping -- stop` with `WM_DATA_DIR` set).
