# Workspace Manager MCP server

An MCP server over stdio that lets any coding agent drive workspace-manager
with two tools:

| Tool | What it does |
|---|---|
| `wm_get` | Every read, chosen with `query`. Marked read-only, so clients can auto-approve it. |
| `wm_execute` | Every change and every run, as one JSON document of ordered `steps` plus an optional `run`. |

Everything the GUI does over the daemon is reachable through these two tools; a
test (`tests/protocol.rs`, `every_agent_method_is_covered`) fails when a daemon
method open to agents has no `wm_get` query or `wm_execute` op. Git, worktrees,
settings and terminal resizing are GUI-only and not exposed.

Run `workspace-manager mcp`. It talks to the background daemon through the
daemon client (`wm-rpc`) and starts the daemon on demand, so there is nothing to
run by hand. It identifies as an `agent` client: values marked `private` stay
private, as for any external agent.

Apps, workspaces, config sets and shared sets accept an id or a name; omit the
app or workspace when there is only one. Ambiguity is reported instead of
guessed.

## Reading: `wm_get`

```json
{"query": "effective", "app": "api", "set": "staging"}
```

| Query | Returns |
|---|---|
| `overview` | Workspaces, their apps and what runs. Start here. |
| `workspaces`, `apps`, `app` | Lists, or one app with its config sets, active set detail and status |
| `effective` | What a run starts from: the set's variables (own and linked shared, with `source`, option labels and the current `selected`), its run configurations and whether env scripts are set |
| `sets`, `set`, `compare` (`set`, `with`) | Config sets |
| `vars`, `shared` (`shared?`), `envScript` | Variables, shared sets, dynamic env scripts |
| `runConfigs` (`kind?`), `scripts`, `templates` | Run configurations, package.json scripts, file templates |
| `notes`, `noteImage` (`id`), `logo` | Notes and images |
| `status`, `workspaceStatus`, `logs` (`commandId?`, `tail?`) | Runner state and recent output |
| `diagnostics`, `wait` | See below |
| `ports`, `file` (`path`), `blueprints`, `readyUrls`, `editors` | The rest |

## Changing and running: `wm_execute`

```json
{
  "app": "api",
  "steps": [
    {"op": "env.set", "key": "LOG_LEVEL", "value": "debug"},
    {"op": "runConfig.save", "kind": "test", "name": "Tests", "mode": "sequential",
     "commands": [{"script": "lint"}, {"script": "test"}]}
  ],
  "run": {
    "base": "staging",
    "env": {"DB_MODE": "local", "PORT": {"value": "3001"}, "DB_URL": "docker"},
    "wait": {"for": "ready", "timeoutSeconds": 60}
  }
}
```

`workspace`, `app` and `set` at the top apply to every step that omits them. The
full list of ops and their fields is in the tool description; in short:

- `workspace.create|update|delete|reorder|pin|export|import`
- `app.create|update|delete|reorder|openFolder|openInEditor` (`update` takes `excludeFromStartAll`)
- `set.create|rename|activate|copy|delete` (`parts` is a comma list or `{env, templates, run_configs: true|false|[keys]}`)
- `runConfig.save|delete` (a command is `{command}` or `{script}`, a package.json script run with the project's package manager)
- `env.set|select|delete|import` (`select` takes `values: {KEY: option label}`)
- `shared.createSet|renameSet|deleteSet|set|select|delete|link|unlink|refresh`
- `envScript.set|clear|run|stop` (an app config set, or a shared set with `shared`)
- `template.set|delete`, `note.save|delete`, `readyUrl.create|update|delete`
- `blueprint.create|update|delete|createApp|sendInput|resolve|cancel`, `port.kill`
- `run.start` (the `run` block), `run.stop`, `run.reload`, `run.startAll`, `run.stopAll`

### How a call runs

1. **Check.** Every step is checked first: ops and required fields, references
   (app, set, workspace, shared set), labels and keys, private and shared rules.
   When anything fails, nothing is written and the error names the step. A name
   created or renamed by an earlier step of the same call is resolved when its
   step runs.
2. **Confirm near misses.** A name or label that does not match exactly but is
   close (a typo, a prefix, `-` vs `_`, a different case in a variable name, an
   option's value given instead of its label) is not guessed: the result is
   `status: "needs_confirmation"` with `suggestions` (`requested`, `proposed`, the
   available `options`) and a `token`. Ask the user, then call again with the same
   arguments plus `confirm: token`, or with corrected names. A token is bound to
   those exact arguments, is used once and expires after 10 minutes. Several
   equally close candidates come back as `candidates`, without a token: the user
   chooses. A case-only difference in an option label is fixed and reported in
   `notes`. Nothing close at all is an error that lists what exists.
3. **Run.** Steps run in order and stop at the first error. The error result lists
   the steps that ran, the failing one and how many were skipped; earlier steps are
   not rolled back.

`dryRun: true` stops after the check and returns the plan, including each run's
changes with their current (`from`) and new (`to`) values. Private values show as
`(private)`.

### Runs are temporary unless saved

`run` (or a step `{"op": "run.start", ...}`):

1. Starts from the base set: `base` (or `set`), else the app's active set.
2. Takes a copy of its variables: the app's own and the linked shared ones.
3. Applies `env` to the copy, for this run only. Each entry is a string (the
   option label of a choice variable, else the value), `{"value": ...}`,
   `{"selected": label}`, or `{"value": ..., "add": true}` for a variable the set
   does not have. Linked shared variables can be changed for the run too; other
   apps are not affected.
4. Starts. `kind` picks the run configuration (a key or a name; default: `dev`
   with commands, else one with readiness detection, else the first with
   commands). `commands` (`[{command|script, label}]`) and `mode` replace the
   configuration's commands for this run.

Nothing is written: the daemon layers the changes over the set's variables and
env script output, before the templates are filled (`runner.start`'s `overrides`).
The run's status reports `temporary: true` and the changed keys (never values);
the GUI shows the run as temporary. Reload keeps the changes.

Saving is explicit:

- `"persist": "update"` writes the changes to the base set's own variables.
- `"persist": {"newSet": "name", "activate": true}` creates a set copied from
  the base (linked to the same shared set), writes the changes there and runs it.
- Linked shared variables are never written by `persist`; they are listed under
  `notSaved`. `"persistShared": true` writes them to the shared set, which
  changes every app linked to it.
- `"start": false` saves without running. Temporary `commands` are never saved;
  use `runConfig.save`.

A private choice can be selected for a run, but its saved selection cannot be
changed by an agent.

`run.startAll` takes `env: {app: {KEY: change}}`: temporary changes per app, on
each app's active set. Apps flagged "exclude from Start all" stay out.

## Private values and shared config

Private values are never returned (lists, results, dry runs). They can be
replaced or deleted without reading them, but not renamed or made public. Omit
`private` when updating to keep the flag. New variables are public unless
`private: true`.

A workspace owns shared config sets. `shared.link` links an app config set to
one (all its variables, also ones added later; `replace: true` lets a shared
variable overwrite an own one of the same name); `shared.unlink` stops
(`keep: true` keeps the variables as the app's own). Linked variables are
read-only through `env.*` (use `shared.set`/`shared.select`, which change every
linked app at once, or `run.env` for one run).

The dynamic environment script of an app config set or a shared set prints one
JSON object of strings that is merged into the runtime environment. It never runs
on start or reload: run the shared script first (`envScript.run` with `shared`),
then the app script. Results stay in the daemon's memory and are never returned.

## Waiting for a run

`run.wait` (`true` or `{for, timeoutSeconds, readiness, commandIds}`) waits right
after the start. For a run started earlier, use `wm_get`:

```json
{"query": "wait", "app": "my-app", "sessionId": "<from the run's status>", "until": "ready", "timeoutSeconds": 30}
```

The default `until: "ready"` waits until every selected command has a live URL or
has exited successfully, with at least one live URL, so parallel
frontend/backend commands are handled. For a worker that never prints a URL,
select the web commands with `commandIds`, or use `readiness: "any"`.
`until: "exit"` waits for the selected commands to finish.

`reason` is `ready`, `completed`, `failed`, `stopped` or `timeout`. A selected
process failure takes priority over readiness. Each URL has a `commandId`,
`label` and `url`. Readiness is log-detected (ready-URL patterns), not an HTTP
probe. An omitted `sessionId` binds to the current run; a replaced run is
refused. The wait is capped at 60 seconds per call; a timeout leaves every
process running, so call again with the same session id.

## Diagnostics

Use `wm_get` with `query: "diagnostics"` before reading raw logs. The default
page has at most 10 problem summaries (`limit` up to 20). `commandId` and
`severity` filter items. For context and stack traces pass an item's `id` and the
returned `sessionId`; for the next page or new problems pass `cursor: nextCursor`
and the same `sessionId`. An old session id is refused after a new run starts.

Collection runs in the daemon as output arrives, independently of the terminal's
1 MiB buffer. Compiler locations, JSON log levels, common error/warning patterns,
Python tracebacks and Go/JavaScript stacks are recognized; runner failures are
recorded directly and an intentional stop is not an error. Detection is
heuristic: an empty list does not establish health. Only the latest run per app
is kept (in SQLite, across daemon restarts), capped at 512 problem groups, 1 KiB
per message and 8 KiB of context per group.

## App notes

`note.save` takes a required `title`, `content`, and `items` (`[{text, done}]`;
`done: true` is crossed out). Omit `id` to create. Omit `image_data` to keep the
image, `""` removes it, base64 PNG/JPEG/GIF replaces it (5 MB maximum). Notes
belong to the app, across its config sets.

## Build and tests

`src/tools/get.rs` and `src/tools/execute.rs` hold the two tools (the query and
op catalogs, with the daemon methods each one calls); `runplan.rs` the runs,
`matcher.rs` the near-miss matching; the other modules are the handlers they
dispatch to. `tests/fixtures/tools_list.json` pins the `tools/list` reply;
regenerate it with `WM_UPDATE_FIXTURES=1 cargo test -p wm-mcp --test protocol`.
See the [architecture map](../../docs/architecture.md).

From the repo root:

```bash
.\build.ps1   # release exe -> build/bin-rust/workspace-manager.exe
```

## Configure a client

```json
{
  "mcpServers": {
    "workspace-manager": { "command": "C:/path/to/workspace-manager.exe", "args": ["mcp"] }
  }
}
```

Claude Code: `claude mcp add workspace-manager -- C:/path/to/workspace-manager.exe mcp`

The environment is inherited, so the server uses your normal data folder. Set
`WM_DATA_DIR` to isolate it, or `WM_SOCKET` to point at a specific daemon socket.
