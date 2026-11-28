# Porting a panel to the GPUI app

A panel is one self-contained piece of the UI (the Env tab, the Ports tab of
the settings dialog, ...). Porting one only adds files under
`crates/wm-gui/src/panels/<name>/` and keeps its name in the list in
`panels/mod.rs`. Nothing else needs to change.

All the panels of the Phase 4 table already exist as placeholders showing
"not yet ported" and naming the React files to port. `run` and `terminal` are
working panels; read them as examples.

## 1. Where the files go

```
crates/wm-gui/src/panels/<name>/
  mod.rs        PANEL (the registration) + the view
  *.rs          anything else the panel needs (rows, dialogs, helpers)
```

Pure logic (parsing, formatting, diffing) goes in its own file with unit tests;
keep views thin.

| Folder | Placement | React source |
|---|---|---|
| `env_vars` | app tab `Env` | `env-vars-panel.tsx`, `env-vars/*`, ... |
| `templates` | app tab `Templates` | `templates-panel.tsx`, `template-editor.tsx` |
| `run` | app tab `Run` (working) | `run-configurations-panel.tsx`, `command-config-panel.tsx` |
| `notes` | app tab `Notes` | `notes-panel.tsx` |
| `git` | app tab `Git` | `git-panel.tsx`, `git/*` |
| `terminal` | app tab `Logs` (working) | `logs-panel.tsx`, `terminal.tsx` |
| `config_sets` | strip under the app name | `config-set-*`, `config-sets/*`, shared config |
| `ports`, `ready_urls`, `blueprints`, `shortcuts`, `notifications` | settings dialog tabs | `*-panel.tsx` |

The workspace and app dialogs (create, edit, delete) are in
`shell/forms.rs`. Export, import, "from blueprint" and "shared config" are
requests the shell answers with a "not yet ported" toast
(`state::DialogKind`); to build one, handle its `DialogKind` in
`shell::forms::open`.

## 2. The registration

`mod.rs` of the panel exports a `static PANEL`:

```rust
use gpui::{AnyView, App, AppContext as _, Window};
use super::{PanelCtx, PanelDef, Placement};
use crate::route::AppTab;
use crate::ui::IconName;

pub static PANEL: PanelDef = PanelDef {
    id: "notes",                                  // the folder name
    title: "Notes",                               // tab / section title
    icon: IconName::Notebook,
    placement: Placement::AppTab(AppTab::Notes),  // AppTab | AppHeader | Settings(SettingsTab)
    build,
};

fn build(ctx: &PanelCtx, window: &mut Window, cx: &mut App) -> AnyView {
    let ctx = ctx.clone();
    cx.new(|cx| NotesPanel::new(ctx, window, cx)).into()
}
```

and its name stays in the single list in `panels/mod.rs`:

```rust
panels!(run, terminal, env_vars, config_sets, templates, ready_urls, ports,
        git, notes, blueprints, notifications, shortcuts,);
```

A new panel (one that has no placeholder yet) adds its name to that list and
picks a `Placement`. `panels::tests` checks that every tab and settings section
has exactly one panel and that ids are unique.

Lifecycle: the shell builds the view the first time it is shown and keeps it
while the app (or the settings dialog) is open, so scroll position and unsaved
edits survive switching tabs. App panels are rebuilt when the app's active
config set changes (React keys them on it) and when another app is opened.

`PanelCtx` gives `stores` (all state and the API), `app_id()` /
`workspace_id`, `app(cx)` (the current app row) and `workspace(cx)`.

## 3. Calling the daemon

`stores.api` is the typed API (`crate::api`), one namespace per `host.ts`
group, with the JSON keys of `gui/bind.go`:

```rust
let api = self.ctx.stores.api.clone();
let app_id = self.ctx.app_id();
cx.spawn(async move |this, cx| {
    let notes = api.notes().list(app_id).await;          // Result<Vec<Note>, ApiError>
    this.update(cx, |this, cx| {
        match notes {
            Ok(n) => this.notes = n,
            Err(e) => this.error = Some(e.message),
        }
        cx.notify();
    }).ok();
}).detach();
```

* Errors are `ApiError { kind, message }`; show `message`, or toast it:
  `stores.toast_error(&e.message, "Failed to save note", cx)`.
* `api.git()` is a set of `unavailable` stubs until `wm-git` exists (the Go
  GUI ran git in its own process). `api.fs()` has the file pickers (GPUI's
  `prompt_for_paths`), `fs.validate_path` and `read_app_file`;
  `api::open_external`, `export_workspace_to_file`, `open_bundle_file` and
  `pick_logo` cover the other GUI-side helpers.
* A call you need that has no wrapper: `api.call::<R, _>(method::NAME, json!({..}))`;
  add the wrapper to `api.rs` and a test in its `tests` module.
* Never write a shared row (`shared_var_id`) through `envVars.*`; the rules in
  `AGENTS.md` and `docs/rust-migration-plan.md` section 4 apply to the GUI too.

## 4. State and events

Stores are GPUI entities in `crate::state` (`stores.workspaces`, `.apps`,
`.runner`, `.settings`, `.nav`, `.notices`, `.local`, `.blueprints`):

* Re-render when a store changes: `cx.observe(&stores.runner, |_, _, cx| cx.notify())`
  and keep the returned `Subscription` in the view (`_subs: Vec<Subscription>`).
* Refetch your data when another client writes it (what React did with
  `dataEpoch`): subscribe to the app store and filter on the entity you read.

  ```rust
  cx.subscribe(&stores.apps, |this, _, ev: &AppStoreEvent, cx| {
      if let AppStoreEvent::AppDataChanged { entity } = ev {
          if entity == "note" { this.reload(cx); }
      }
  })
  ```

  The pump has already applied the rules of `App.tsx`: the event reaches you
  only for the open app, only for the entities in `APP_DATA_ENTITIES`, and with
  an empty id list meaning "spans rows". `SharedChanged { ids }` is the shared
  config signal (workspace ids). Keep unsaved row edits in row-local state
  rather than rebuilding rows from the refetch.
* Run status, terminals and run configurations: `stores.runner`
  (`status_of(app)`, `is_running`, `run_action`, `terminals`,
  `selected_run_config`). Blueprint logs: subscribe to `stores.blueprints`
  (`BlueprintLogEvent`).
* Settings: `stores.settings.read(cx).get("key")`, `.set(key, value, cx)`;
  notification keys are `NOTIFY_*` in `crate::state`.
* Per-device view state (collapsed rows, remembered choices): add a field to
  `local::LocalState` and a setter on `LocalStore`; it is saved as JSON in the
  OS config folder.
* Navigation: `stores.go_app(ws, app, AppTab::Notes, cx)`, `go_tab`,
  `go_workspace`, `go_home`. After saving an app or workspace, `upsert` the
  returned row into its store so the UI updates before the daemon's
  `dataChanged` arrives.
* Things that need a window go through the shell:
  `stores.request(ShellRequest::Settings(Some(SettingsTab::Ports)), cx)`.

## 5. Widgets

Import from `crate::ui` only, never from `gpui_component`:

```rust
use crate::ui::prelude::*;
```

gives `Button`/`ButtonVariants`, `Input`/`InputState`/`text_input`/`input_value`,
`Select`, `Checkbox`, `Switch`, `Icon`/`IconName` (the whole Lucide set),
`h_flex`/`v_flex`, `pill`, `status_dot`, `kbd`, `empty_state`, `tab_strip`,
`tooltip_text`, `confirm`, `open_view_dialog`. More are in `crate::ui`:
`Table*`, `v_virtual_list`, `Popover`, `Tooltip`, `DropdownMenu`/`PopupMenuItem`,
`Tab`/`TabBar`, `WindowExt` (dialogs, notifications). If a widget is missing,
add a wrapper to `ui/` (and re-export it) rather than importing the library in
a panel.

Colors come from the theme (`cx.theme().muted_foreground`, `.border`, `.danger`,
...), which carries the CSS tokens of `frontend/index.css`; do not hard-code
colors. `ui::Tone` (success, warning, danger, neutral) covers the emerald,
amber and red treatments.

Dialogs: build a view, then
`ui::dialogs::open_view_dialog(window, cx, Some("Title".into()), px(448.), view, focus)`;
close it with `ui::dialogs::close(window, cx)`. See `shell/forms.rs` for a
complete form (inputs, save in flight, toasts, closing on success).

## 6. Tests

* Pure logic: plain `#[test]`s next to the code.
* Anything with stores or API calls: GPUI's `TestAppContext` with a scripted
  daemon. `Link::fake(|method, params| Ok(json!(..)))` answers every call
  synchronously; build the stores with `Stores::new(link, LocalStore::load(tmp), cx)`
  after `gpui_component::init(cx)`. `state/tests.rs` has the full fixture
  (`fixture`, `Fixture::data_changed`, recorded calls); copy its approach:

  ```rust
  #[gpui::test]
  async fn saving_a_note_updates_the_list(cx: &mut TestAppContext) {
      let f = fixture(cx);          // copy or extract the helper
      f.boot(cx);
      // ... drive the panel's model, cx.run_until_parked(), assert on f.daemon calls
  }
  ```
* Keep the view's decisions (what to show, what to send) in a model struct the
  test can drive without rendering, as `RunnerStore` and `Palette`'s
  `filter_items` do.
* Visual check: run the app against a temp data folder, never your real one:

  ```text
  set WM_DATA_DIR=%TEMP%\wm-test        :: isolated database and socket
  set WM_GUI_CONFIG_DIR=%TEMP%\wm-cfg   :: isolated per-device state
  set WM_DAEMON=<path to target\debug\workspace-manager.exe>
  cargo run -p wm-gui --example seed    :: demo workspaces and apps
  cargo run -p workspace-manager        :: the app
  ```

  Development hooks: `WM_GUI_ROUTE=/w/demo-1/a/colors-1/logs` starts on a
  route; `WM_GUI_OPEN=palette` or `settings:ports` opens a dialog after start.
  Stop the daemon with `cargo run -p wm-gui --example seed -- stop`
  (`server.stop`) before rebuilding, since it runs from the same executable.

Before handing over: `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace`.
