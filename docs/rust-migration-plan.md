# Rust migration plan (GPUI desktop)

Status: completed (cutover done on branch `rust-migration`). See "Outcome" at the end.

Goal: replace the Go module (daemon, MCP server, Wails GUI) and the React
frontend with one Rust executable that keeps the same three modes
(`workspace-manager`, `workspace-manager mcp`, `workspace-manager daemon`), the
same data folder, the same database file and the same wire protocol. The
desktop UI is rebuilt natively with [GPUI](https://www.gpui.rs/) (Zed's UI
framework).

## 1. What we are migrating

| Area | Today | Size (non-test, approx.) |
|---|---|---|
| Daemon: ops, handlers, services, lifecycle | `daemon/**` | ~9.5k Go (+2.3k generated sqlc) |
| Contract | `shared/api/**` | ~1.9k Go |
| Wire protocol + client | `shared/rpc`, `shared/client` | ~0.8k Go |
| OS helpers (ConPTY/PTY, ports, editors, notifications, process kill) | `shared/native` | ~1.1k Go |
| MCP server (hand-rolled JSON-RPC over stdio, 16 tools) | `mcp/**` | ~2.1k Go |
| GUI host (Wails bindings, link, git/worktrees, dialogs) | `gui/**`, `main.go` | ~2.3k Go |
| Frontend (React, shadcn/base-ui, xterm.js, dnd-kit, markdown, diff view) | `frontend/**` | ~20k TS/TSX |
| Tests | `*_test.go`, `*.test.mjs` | ~6.9k Go |

Observations that shape the plan:

- **The process boundary is the seam.** Every client talks to `wmd` over a
  documented JSON-lines protocol (`{id, method, params}` → `{id, result|error}`
  plus `{event, data}`), and editor/Node clients use the TCP+token endpoint. If
  the Rust daemon speaks the identical protocol, Go and Rust pieces can be mixed
  during the migration (Go GUI → Rust daemon, Rust MCP → Go daemon) and existing
  external clients keep working.
- **The database is the other seam.** `schema.sql` is already plain SQL run at
  startup, and `schema.go` holds explicit upgrades. A Rust daemon must open
  existing user databases unchanged.
- `genkit` and `openai-go` in `go.mod` are not imported anywhere ("No AI in the
  GUI"); they are dropped, not ported.
- The largest and riskiest piece is the UI (~20k lines of React plus xterm.js),
  not the daemon.

## 2. Target architecture

A Cargo workspace at the repo root, next to the Go code until cutover:

```
Cargo.toml                 # [workspace]
crates/
  wm-api/        # shared/api: method registry (name + agent flag), event types,
                 # error kinds, DataChanged, all JSON payloads (serde), pure helpers (lib/)
  wm-rpc/        # shared/rpc + shared/client: framing, server, client conn,
                 # hello/handshake, TCP token, auto-start/detach, wmd.endpoint
  wm-native/     # shared/native: PTY (ConPTY / unix), ports, process-tree kill,
                 # editors, open folder/browser, OS notifications
  wm-db/         # daemon/db: schema.sql (reused verbatim), upgrades, repos, logos,
                 # migration lock
  wm-daemon/     # daemon, daemon/ops, daemon/handlers, daemon/services
  wm-mcp/        # mcp: stdio JSON-RPC, tools, wm_call allowlist from wm-api
  wm-git/        # gui/git: git CLI wrapper, worktrees, worktree links, operations
  wm-gui/        # GPUI app: Link, state models, views, terminal view
  workspace-manager/  # bin: mode dispatch (main.go)
```

### Crate choices

| Need | Go today | Rust choice | Notes |
|---|---|---|---|
| Async runtime (daemon, MCP, rpc) | goroutines | `tokio` | GUI uses GPUI's executor; the GUI-side link runs a small tokio runtime on a background thread and forwards into GPUI with `AsyncApp::update`. |
| JSON | `encoding/json` | `serde`, `serde_json` | Match field names via `#[serde(rename…)]`; `omitempty` → `skip_serializing_if`. Golden-file tests guard the shapes. |
| SQLite | `modernc.org/sqlite` + sqlc | `rusqlite` (`bundled`) | Same file format. Hand-written typed queries per repo module (the sqlc layer maps 1:1). Run DB work on a dedicated thread / `spawn_blocking`. `sqlx` offline mode is an alternative if compile-time checking is wanted. |
| Data-folder lock, migrate lock | `golang.org/x/sys` | `fs4` | |
| Unix socket | `net.Listen("unix")` (works on Windows) | `tokio::net::UnixListener` on unix; `uds_windows` on Windows | Rust std/tokio have no AF_UNIX on Windows. Spike early (§6). TCP+token endpoint is unchanged and remains the fallback. |
| PTY | `creack/pty`, hand-written ConPTY | `portable-pty` (wezterm) | Supports ConPTY and resize. Keep raw-bytes/base64 `LogEvent`s. |
| Handlebars templates | `aymerick/raymond` | `handlebars` crate | Values were `SafeString` (no HTML escaping): register `no_escape`. Golden tests over existing templates to catch dialect differences (helpers, missing keys). |
| Process tree kill | `taskkill /T /F`, signals | same commands first; later `windows` job objects / `nix` | Port behavior as-is. |
| Ports | `netstat -ano` / `lsof` parsing | same parsing | Port as-is (keep the tests). |
| Notifications | per-OS files | `notify-rust` (Linux/macOS), `winrt-notification` / `tauri-winrt-notification` (Windows) | Keys stay in sync with the settings keys. |
| YAML | `yaml.v3` | `serde_yaml_ng` | |
| Errors | `api.KindOf` | `thiserror` enum with `kind()` | Wire `error.kind` strings unchanged. |
| Logging | std log | `tracing` | |
| GUI | Wails + React | `gpui` + `gpui-component` | See §4. |
| Terminal emulation | xterm.js | `alacritty_terminal` (Apache-2.0) + custom GPUI element | See §4.3. |
| File dialogs | Wails dialogs | `cx.prompt_for_paths` / `prompt_for_new_path` (GPUI), `rfd` fallback | |
| Markdown notes | react-markdown | `pulldown-cmark` → GPUI elements (or `gpui-component` markdown view) | |
| Diff view | `@git-diff-view/react` | parse `git diff` output, render with `gpui-component` list/highlight | |
| Syntax highlighting (template editor) | prismjs | `gpui-component` code editor (tree-sitter) | No tree-sitter Handlebars grammar ships by default; fall back to the target file's language or plain text. |

### Licensing

Licensing is not a constraint: Zed's GPL crates (`terminal`, `terminal_view`,
`ui`, `editor`) may be used or adapted where that is faster than writing our own.

### GPUI sourcing

GPUI is pre-1.0 and changes often. Pin it (crates.io release or a Zed git rev)
and pin `gpui-component` to the version built against it. Upgrade deliberately,
in its own commits. Windows support (DirectX 11 renderer) is required, since
Windows is the primary platform here; verify on the first spike.

## 3. Migration strategy: strangler by process

Keep the Go build working on the branch until the very end. Replace one
process at a time, each verified against the other side's existing
implementation.

```
Phase 0  scaffolding + contract       (wm-api, wm-rpc)        Go everything still ships
Phase 1  Rust daemon                  Go GUI + Go MCP  →  Rust daemon (WM_DAEMON)
Phase 2  Rust MCP                     Rust MCP → Rust daemon
Phase 3  Rust GUI shell (GPUI)        Rust GUI → Rust daemon, feature by feature
Phase 4  Feature parity in GPUI
Phase 5  Cutover: delete Go + frontend, packaging
```

`WM_DAEMON` already lets clients start an alternative daemon executable, and
`WM_DATA_DIR` isolates data folders, so phases 1–2 need no new switches.

### Phase 0 — Scaffolding and contract (wm-api, wm-rpc)

1. Cargo workspace, CI job (`cargo fmt --check`, `clippy -D warnings`,
   `cargo test`) alongside the Go jobs.
2. `wm-api`: port `methods.go` (one table: name, agent flag), `events.go`,
   `types.go` (data folder resolution, socket path, version, error kinds) and
   all of `shared/api/types` as serde structs. Port `shared/api/lib` (gitglob,
   parseenv, packagescripts, import, fs, worktreelinks) with their tests.
3. **Golden contract fixtures**: add a small Go test helper that serializes a
   representative value of every payload type and event to
   `testdata/contract/*.json`. Rust tests deserialize and re-serialize each and
   compare (semantic JSON equality). This is the main guard against drift.
4. `wm-rpc`: line framing, concurrent request handling per connection, pushed
   events, `hello` gating (refuse everything before `hello`; missing kind ⇒
   agent), TCP endpoint with token, `wmd.endpoint` written 0600, client-side
   dial → hello → auto-start (`daemon` arg, detached) → resubscribe.

Exit: Rust client can `hello` and call `workspaces.list` on the **Go** daemon,
over both the unix socket and TCP.

### Phase 1 — Rust daemon (wm-db, wm-native, wm-daemon)

Order inside the phase, each with its Go tests ported first:

1. `wm-db`: embed `schema.sql` unchanged; port `schema.go` upgrades
   (including the named-run migration and its `backups/run-configs-before-named-*.json`),
   migration file lock, seed, logos, every repo module. Test: open databases
   produced by the current Go build (commit fixture DBs from a few historical
   schema versions) and compare query results with the Go daemon.
2. `wm-daemon` lifecycle: data-folder lock, socket + TCP listeners, idle exit
   (10 minutes, no clients, nothing running), `server.stop`, startup check that
   every method has exactly one handler.
3. `ops` + `handlers`, domain by domain: workspaces (order, pins, logos) → apps
   → config sets / env vars (options, `EnvStore` rules) → shared config
   (`mirrorSharedSet`, live read-only rows, rename collisions) → templates →
   run configs → ready-URL patterns → notes → env providers → workspace
   import/export (bundle v1–v4) → settings. Keep every `dataChanged`
   announcement (entity + app/workspace ids) and every agent rule
   (`hideEnvVar`, `hideSharedVar`, private template/env restrictions, export
   redaction).
4. `services`: terminal buffer (plain-text copy), runner (PTY sessions,
   sequential/parallel commands, worktree runs via `runner.startIn`, one
   session per app guarding template apply/restore), ready-URL + idle
   detection, diagnostics, templates apply/restore, env provider + cache,
   notifier, blueprints runner (placeholders `{{app_name}}`, `{{folder_name}}`,
   `{{app_dir}}`).
5. `wm-native` pieces as the services need them (PTY first).

Verification:

- Port all `daemon/**/_test.go` to Rust (`cargo test`).
- Run the **existing Go e2e suites against the Rust daemon**: `mcp/e2e_test.go`,
  `daemon/daemon_test.go`-style tests and `gui/link_test.go` with
  `WM_DAEMON=<rust binary>`. Add a test flag if a suite starts the daemon in
  process today.
- Manual: run the Go/Wails GUI against the Rust daemon for a week of daily use.

Exit: Go GUI and Go MCP work unchanged against the Rust daemon; Go e2e suites
pass against it; existing data folders open without loss.

### Phase 2 — Rust MCP (wm-mcp)

Port the hand-rolled stdio server (`initialize`, `tools/list`, `tools/call`,
`ping`, empty `resources/list`/`prompts/list`) and all 16 tools (`wm_app`,
`wm_blueprint`, `wm_call`, `wm_config`, `wm_diagnostics`, `wm_env`,
`wm_env_script`, `wm_file`, `wm_notes`, `wm_overview`, `wm_ports`, `wm_run`,
`wm_shared`, `wm_template`, `wm_wait`). `wm_call`'s allowlist comes from
`wm_api::agent_methods()`. Keep tool names, JSON schemas and result text
identical; snapshot `tools/list` from Go and diff it in a test.

Exit: `tools/list` snapshot identical; MCP e2e suite ported and green against
both daemons.

### Phase 3 — GPUI shell (wm-gui)

1. **Spike first (1–2 weeks, before committing to the phase):** a window with
   sidebar + one list + a working terminal pane on Windows, macOS and Linux.
   Measure: startup time, terminal throughput (`cat` a large file), IME/text
   input, HiDPI, dark/light theme. Go/no-go here.
2. `Link`: background tokio task owning the `wm-rpc` client; exposes
   `call<T>()` futures to GPUI and a channel of daemon events; reconnects,
   resubscribes and triggers a full reload after reconnect (as today).
3. State as GPUI entities: `WorkspaceStore`, `AppStore`, `RunnerStore`,
   `SettingsStore`. A single event pump maps `dataChanged`/`runnerEvent`/
   `blueprintEvent` to entity updates and `cx.notify()`. Reload rules match
   `App.tsx` (`APP_DATA_ENTITIES`, `sharedSet`, selected-app filtering).
4. App frame: sidebar (workspaces, pinned first, saved order; collapse state
   persisted locally), routing (`lib/routes.ts` → an enum `Route` in a root
   view), theme (light/dark/system; port the token set from the CSS),
   keyboard shortcuts as GPUI actions + keymap (port `lib/shortcuts.ts`),
   command palette, toasts.

### Phase 4 — Feature parity

Port panel by panel; each is a vertical slice that can be shipped behind the
Rust GUI while the Go GUI remains the default.

| Order | React source | GPUI view | Notes |
|---|---|---|---|
| 1 | `app-sidebar.tsx`, `workspace-*`, `app-dialogs.tsx` | Sidebar, workspace detail, create/edit dialogs | Drag reorder via GPUI `on_drag`/`on_drop` (replaces dnd-kit); logo upload via file prompt; color picker. |
| 2 | `app-detail.tsx`, `app-run-controls.tsx`, `workspace-run-controls.tsx`, `script-run-buttons.tsx`, `run-configurations-panel.tsx`, `command-config-panel.tsx` | App page, run controls, run-config editor | |
| 3 | `terminal.tsx`, `logs-panel.tsx` | `TerminalView` (§4.3) | Catch-up via `runner.output`, resize → `runner.resize`. |
| 4 | `env-vars-panel.tsx`, `env-vars/*`, `env-var-options-dialog.tsx`, `secret-input.tsx`, `env-provider-editor.tsx` | Env var table, options dialog | Keep unsaved row edits across reloads (row-local state entities). |
| 5 | `config-set-*`, `config-sets/*`, `link-shared-dialog.tsx`, `shared-config-dialog.tsx` | Config set switcher, compare, copy-from, shared config | |
| 6 | `templates-panel.tsx`, `template-editor.tsx` | Template list + code editor + preview (`templates.render`) | |
| 7 | `ready-url-patterns-panel.tsx`, `ports-panel.tsx` | Tables | |
| 8 | `git-panel.tsx`, `git/*` + `gui/git` → `wm-git` | Worktrees, branches, links, conflicts, bulk delete, date filter, diff view | `wm-git` shells out to `git` like today; port `git_test.go`, `worktreelinks_test.go`. |
| 9 | `blueprints-panel.tsx`, `new-app-from-blueprint-dialog.tsx` | Blueprint list, runner dialog with live terminal + placeholder preview | |
| 10 | `notes-panel.tsx` | Notes list, markdown view, editor, images (`notes.image`) | |
| 11 | `workspace-transfer-dialogs.tsx` | Export/import | |
| 12 | `settings-dialog.tsx`, `notifications-panel.tsx`, `keyboard-shortcuts-panel.tsx` | Settings | Notification keys must match `wm-daemon`'s notifier. |

#### 4.1 Components

Use `gpui-component` for buttons, inputs, selects, checkbox/switch, tabs,
dialogs/sheets, popovers, tooltips, tables/virtual lists, date picker,
notifications and the code editor. Wrap it in a thin `wm-gui::ui` module so a
later swap (or GPUI upgrade) touches one place. Build what it lacks
(accordion, empty states, kbd, sortable list) there.

#### 4.2 Things the web stack gave for free

Plan explicit work for: text selection and copy in read-only views,
accessibility (GPUI's a11y is limited — accept this as a known regression or
track it), scroll restoration, focus management in dialogs, clipboard image
paste for notes, link opening (`cx.open_url`), and per-device local state
(persist a small JSON file in the OS config dir instead of localStorage;
migrate pins/collapse state once, see `lib/pins-migration.ts`).

#### 4.3 Terminal view

- Parse bytes with `alacritty_terminal::Term` (one per open session, fed from
  `runnerEvent` base64 chunks and the `runner.output` catch-up).
- Custom GPUI `Element` that paints the grid: batch runs of cells with the same
  style into shaped text lines, draw cursor/selection quads, handle wide chars
  (unicode11 equivalent), true color, bold/italic.
- Input: key → escape sequence mapping (blueprint runs send input via
  `blueprints.sendInput`), bracketed paste, mouse selection, copy, search
  (replaces `addon-search`), clickable URLs (replaces `addon-web-links`),
  fit-to-size → resize RPC.
- Adapt Zed's `terminal` / `terminal_view` element code where practical
  (licensing is not a constraint), otherwise write it against `alacritty_terminal`.

### Phase 5 — Cutover

1. Make the Rust binary the default build; produce `workspace-manager.exe`
   with all three modes. Windows: `winresource` for icon/manifest/version info
   (replaces `wails3 generate syso`), `#![windows_subsystem = "windows"]` for
   the GUI with console re-attach for `mcp`/`daemon` (or the existing detach
   logic). macOS: app bundle (`cargo-bundle` or a script), reuse `build/darwin`.
   Installer: reuse `build/windows` assets with the new binary.
2. Stale daemon handling: the new GUI calls `server.stop` on a daemon with a
   different version on connect (as documented today).
3. Delete `*.go`, `go.mod`, `go.sum`, `sqlc.yaml`, `Taskfile.yml`, `frontend/`,
   Wails assets; replace `build.ps1`.
4. Rewrite `AGENTS.md`, `README.md`, `docs/architecture.md` and
   `mcp/README.md` for the Rust layout and commands (`cargo build`,
   `cargo test`, `cargo clippy`). Keep the contract rules (method registry,
   agent flags, `dataChanged` ids, shared-config invariants) — they are
   language-independent.

## 4. Rules that must survive the port

Checklist for review of every Rust PR (from `AGENTS.md`):

- Method registry is the single source; the daemon refuses to start on a
  method/handler mismatch. Agent-only restrictions enforced in handlers.
- Missing client kind ⇒ agent. TCP needs the token in `hello`.
- Private env vars/templates/shared vars and option values blanked for agents;
  value/content-only edits and deletion allowed, no rename or un-private.
- Every write goes through ops and announces `dataChanged` with app ids
  (workspace ids for a workspace); shared writes announce `sharedSet`.
- Shared rows (`shared_var_id`) are never written through `envVars.*`, env
  import, `copyFrom` or the AI patch.
- `env_vars.value` always equals the selected option's value.
- Apps and workspaces ordered by `sort_order`; never re-sorted by name.
- Logos stored as files in `logos/`; `workspaces.icon` holds the file name.
- Main worktree and the app's own worktree can never be removed.
- Quitting the GUI does not stop runs; daemon exits after 10 idle minutes.
- One daemon per data folder; `WM_DATA_DIR` and `WM_DAEMON` honored.

## 5. Testing strategy

1. **Port tests before code** in each module (the Go suites are the spec).
2. **Contract fixtures** (Phase 0) for every payload and event.
3. **Cross-implementation e2e**: Go suites against the Rust daemon (Phase 1),
   Rust suites against the Go daemon where useful, until cutover.
4. **Database fixtures** from older schema versions, upgraded by the Rust
   daemon and compared with the Go daemon's result.
5. **GUI**: GPUI's `TestAppContext` for store/event-pump logic and view
   state; manual checklist per panel (derived from the React components'
   behaviors) for visuals.
6. Port `app-run-controls.test.mjs` logic as unit tests on the run-controls
   state functions.

## 6. Risks and spikes

| Risk | Mitigation |
|---|---|
| GPUI churn and sparse docs | Pin versions; isolate behind `wm-gui::ui`; budget upgrade time. |
| GPUI on Windows (renderer, IME, HiDPI, file dialogs) | Phase 3 spike on Windows first; go/no-go gate. |
| Terminal view quality vs xterm.js | Biggest single UI item; spike it in Phase 3; benchmark throughput. |
| AF_UNIX on Windows from Rust | Spike `uds_windows` in Phase 0. If unsuitable: Rust clients use TCP+token on Windows, and the Rust daemon keeps serving AF_UNIX for old Go clients only until cutover. Named pipes would break existing Node/editor clients, so avoid changing the transport. |
| Handlebars dialect differences (raymond vs `handlebars`) | Golden render tests over every template feature used; document differences. |
| ConPTY behaviors (exit codes, close order) | Port `pty_test.go`; compare with Go on the same commands. |
| JSON shape drift (`omitempty`, null vs `[]`, numeric types) | Contract fixtures; Go e2e suites against the Rust daemon. |
| Feature gaps vs. web components (markdown, diff, date picker, a11y) | `gpui-component` first, build in `wm-gui::ui` otherwise; accept a11y gap explicitly. |
| Long-lived branch drift from `master` | Land phases 0–2 on `master` early (Rust crates coexist with Go and change nothing for users); keep only the GPUI GUI work on the long branch, rebased regularly. |

## 7. Rough effort

For one experienced engineer familiar with the codebase:

| Phase | Estimate |
|---|---|
| 0 Scaffolding + contract | 1–2 weeks |
| 1 Daemon | 5–7 weeks |
| 2 MCP | 1–2 weeks |
| 3 GPUI spike + shell | 3–4 weeks |
| 4 Feature parity (incl. terminal, git) | 8–12 weeks |
| 5 Cutover + packaging | 1–2 weeks |
| **Total** | **~4.5–7 months** |

Phases 1–2 can run in parallel with the Phase 3 spike once Phase 0 lands.

## 8. Open questions

1. Keep the wire protocol frozen after cutover (recommended, for editor/Node
   clients), or allow a v2 once Go clients are gone?
2. GPUI from crates.io or a pinned Zed git revision?
3. Accept `gpui-component` as a dependency, or build an in-house component set?
4. Platforms required at cutover: Windows only, or Windows + macOS + Linux?
5. Ship the Rust daemon/MCP to users before the GPUI GUI is ready (lower risk,
   earlier feedback), or switch everything at once?

## Outcome

Status: completed. The Go module, the Wails host and the React frontend were
removed; the Rust workspace in `crates/` is the only implementation and
`workspace-manager.exe` keeps the three modes, the data folder, the database
file and the wire protocol. Feature-by-feature UI status is in
[`crates/wm-gui/PARITY.md`](../crates/wm-gui/PARITY.md).

Deviations from the plan:

- Packaging: `embed-resource` (an `rc.exe` script generated by
  `crates/workspace-manager/build.rs` from `build/windows`) replaces the Wails
  syso. Release builds on Windows use the GUI subsystem; `mcp`/`daemon` use the
  parent's pipes or attach to its console (`src/console.rs`).
- The stale-daemon check is new behavior (the Go GUI only documented it): the GUI
  stops a daemon whose version differs once and reconnects.
- Go-only test tooling was dropped (contract fixture generator, fixture DB
  generator, raymond golden generation, cross-implementation e2e switches). Their
  recorded results stay as static fixtures: `wm-api/tests/fixtures/contract`,
  `wm-db/tests/fixtures/go-current.*`, `wm-mcp/tests/fixtures/tools_list.json` and
  the golden table in `wm-services/src/templates_golden.rs`.
- Template rendering uses the `handlebars` crate; known differences from raymond
  are pinned in `wm-services` tests.
- `queries.sql`/sqlc and the generated `bind.go` surface do not exist any more;
  `wm-db/src/repo` and `wm-gui/src/api.rs` are handwritten.
- macOS/Linux: assets in `build/darwin` are kept, but there is no bundling script
  and those platforms were not verified here.
- The NSIS installer is kept (without the WebView2 step); it was not built here
  (`makensis` is not installed).
