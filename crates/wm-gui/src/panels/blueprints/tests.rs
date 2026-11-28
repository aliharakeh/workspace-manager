//! The blueprint panel and the run dialog against a scripted daemon.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use gpui::{TestAppContext, WindowHandle};
use serde_json::{Value, json};
use wm_api::types::{BlueprintLogEvent, Workspace};

use super::run_dialog::{Phase, RunDialog};
use super::*;
use crate::link::Link;
use crate::local::LocalStore;
use crate::route::AppTab;

struct Fx {
    stores: Stores,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    _dir: tempfile::TempDir,
}

impl Fx {
    fn calls(&self, method: &str) -> Vec<Value> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == method)
            .map(|(_, p)| p.clone())
            .collect()
    }
}

fn fixture(cx: &mut TestAppContext, create_fails: bool) -> Fx {
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Default::default();
    let log = calls.clone();
    let link = Link::fake(move |method, params| {
        log.lock()
            .unwrap()
            .push((method.to_string(), params.clone()));
        Ok(match method {
            "blueprints.list" => json!([
                {"id": 2, "name": "Zed", "create_folder": false, "sample_name": "",
                 "commands": [{"label": null, "command": "echo zed"}]},
                {"id": 1, "name": "Vite", "description": "Frontend", "create_folder": true,
                 "sample_name": "My Vite App",
                 "commands": [{"label": "Install", "command": "bun create vite {{folder_name}}"},
                              {"command": "cd {{app_dir}}"}]}
            ]),
            "blueprints.create" | "blueprints.update" => {
                let b = if method == "blueprints.create" {
                    &params
                } else {
                    &params["body"]
                };
                json!({"id": 9, "name": b["name"], "description": b["description"],
                       "sample_name": b["sample_name"], "create_folder": b["create_folder"],
                       "commands": b["commands"]})
            }
            "blueprints.createApp" if create_fails => anyhow::bail!("folder already exists"),
            "blueprints.createApp" => json!({
                "app": {"id": 50, "workspace_id": 1, "name": "My Vite App", "active_config_set_id": 5},
                "warning": ""
            }),
            "workspaces.list" => json!([{"id": 1, "name": "Alpha"}]),
            "apps.list" => json!([]),
            "settings.get" => json!({}),
            "runner.workspaceStatus" => json!([]),
            _ => json!({"ok": true}),
        })
    });
    let dir = tempfile::tempdir().unwrap();
    let local = LocalStore::load(dir.path());
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        Stores::new(link, local, cx)
    });
    Fx {
        stores,
        calls,
        _dir: dir,
    }
}

fn workspace() -> Workspace {
    Workspace {
        id: 1,
        name: "Alpha".into(),
        ..Default::default()
    }
}

/// The dialog inside a `Root`, as in the app (closing a dialog needs it).
struct Dlg {
    window: WindowHandle<gpui_component::Root>,
    view: gpui::Entity<RunDialog>,
}

impl Dlg {
    fn update<R>(
        &self,
        cx: &mut TestAppContext,
        f: impl FnOnce(&mut RunDialog, &mut gpui::Window, &mut gpui::Context<RunDialog>) -> R,
    ) -> Result<R, ()> {
        let view = self.view.clone();
        self.window
            .update(cx, |_, window, cx| {
                view.update(cx, |d, cx| f(d, window, cx))
            })
            .map_err(|_| ())
    }
}

fn dialog(cx: &mut TestAppContext, fx: &Fx) -> Dlg {
    cx.update(|cx| fx.stores.bootstrap(cx));
    cx.run_until_parked();
    let stores = fx.stores.clone();
    let slot: Arc<Mutex<Option<gpui::Entity<RunDialog>>>> = Default::default();
    let out = slot.clone();
    let window = cx.add_window(move |window, cx| {
        let view = cx.new(|cx| RunDialog::new(stores, workspace(), window, cx));
        *out.lock().unwrap() = Some(view.clone());
        gpui_component::Root::new(view, window, cx)
    });
    cx.run_until_parked();
    let view = slot.lock().unwrap().clone().unwrap();
    Dlg { window, view }
}

fn log(run_id: &str, stream: &str, text: &str, data: &[u8]) -> BlueprintLogEvent {
    BlueprintLogEvent {
        run_id: run_id.into(),
        stream: stream.into(),
        text: text.into(),
        data: base64::engine::general_purpose::STANDARD.encode(data),
        ts: 0,
    }
}

#[gpui::test]
async fn the_dialog_starts_with_the_first_blueprint_and_its_sample_name(cx: &mut TestAppContext) {
    let fx = fixture(cx, false);
    let w = dialog(cx, &fx);
    w.update(cx, |d, _, cx| {
        // Loaded in the daemon's order: the first blueprint is chosen.
        assert_eq!(d.blueprint_id(), Some(2));
        assert!(!d.create_folder());
        assert_eq!(d.name(cx), "");
    })
    .unwrap();
    // Picking the one with a sample name fills the name and the folder.
    w.update(cx, |d, window, cx| d.pick(1, window, cx)).unwrap();
    w.update(cx, |d, _, cx| {
        assert!(d.create_folder());
        assert_eq!(d.name(cx), "My Vite App");
        assert_eq!(d.folder(cx), "my-vite-app");
    })
    .unwrap();
}

#[gpui::test]
async fn the_preview_renders_the_placeholders(cx: &mut TestAppContext) {
    let fx = fixture(cx, false);
    let w = dialog(cx, &fx);
    w.update(cx, |d, window, cx| {
        d.pick(1, window, cx);
        d.set_parent("C:\\Projects", window, cx);
        let plan = d.plan_for_test(cx);
        assert_eq!(plan.app_dir, "C:\\Projects\\my-vite-app");
        assert_eq!(
            plan.commands,
            vec![
                "bun create vite my-vite-app".to_string(),
                "cd C:\\Projects\\my-vite-app".to_string()
            ]
        );
    })
    .unwrap();
}

#[gpui::test]
async fn a_run_streams_output_pauses_on_failure_and_creates_the_app(cx: &mut TestAppContext) {
    let fx = fixture(cx, false);
    let w = dialog(cx, &fx);
    w.update(cx, |d, window, cx| {
        d.pick(1, window, cx);
        d.set_parent("C:\\Projects", window, cx);
        d.run(window, cx);
        assert_eq!(d.phase(), Phase::Running);
        assert!(d.is_locked());
        let id = d.run_id().to_string();
        // Events of another run are ignored.
        fx.stores
            .blueprints
            .update(cx, |_, cx| cx.emit(log("other", "data", "", b"nope")));
        fx.stores
            .blueprints
            .update(cx, |_, cx| cx.emit(log(&id, "data", "", b"hello\r\n")));
        fx.stores.blueprints.update(cx, |_, cx| {
            cx.emit(log(&id, "failed", "bun install failed", b""))
        });
    })
    .unwrap();
    // Events reach the dialog once the update that emitted them is done.
    w.update(cx, |d, _, cx| {
        assert_eq!(d.terminal_row(0, cx), "hello");
        assert_eq!(d.failure(), "bun install failed");
        d.resolve("skip", cx);
        assert_eq!(d.failure(), "");
    })
    .unwrap();
    cx.run_until_parked();
    let create = fx.calls("blueprints.createApp");
    assert_eq!(create.len(), 1);
    assert_eq!(create[0]["blueprint_id"], 1);
    assert_eq!(create[0]["workspace_id"], 1);
    assert_eq!(create[0]["parent_path"], "C:\\Projects");
    assert_eq!(create[0]["folder_name"], "my-vite-app");
    assert_eq!(create[0]["ask_on_error"], true);
    let resolve = fx.calls("blueprints.resolve");
    assert_eq!(resolve[0]["action"], "skip");
    assert_eq!(resolve[0]["runID"], create[0]["run_id"]);
    // The app is shown and the folder remembered.
    cx.update(|cx| {
        let route = fx.stores.route(cx);
        assert_eq!(route.app_id, Some(50));
        assert_eq!(route.tab_or_default(), AppTab::Env);
        assert_eq!(
            fx.stores.local.read(cx).state.blueprint_parent,
            "C:\\Projects"
        );
    });
}

#[gpui::test]
async fn a_failed_run_offers_back_and_add_anyway(cx: &mut TestAppContext) {
    let fx = fixture(cx, true);
    let w = dialog(cx, &fx);
    w.update(cx, |d, window, cx| {
        d.pick(1, window, cx);
        d.set_parent("/p", window, cx);
        d.run(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    w.update(cx, |d, window, cx| {
        assert_eq!(d.phase(), Phase::Failed);
        assert_eq!(d.error(), "folder already exists");
        assert!(!d.is_locked());
        d.add_anyway(window, cx);
    })
    .unwrap();
    cx.run_until_parked();
    let created = fx.calls("apps.create");
    assert_eq!(created.len(), 1);
    assert_eq!(created[0]["body"]["project_path"], "/p/my-vite-app");
}

#[gpui::test]
async fn keystrokes_reach_the_run_only_while_it_runs(cx: &mut TestAppContext) {
    let fx = fixture(cx, true);
    let w = dialog(cx, &fx);
    w.update(cx, |d, window, cx| {
        d.pick(1, window, cx);
        d.set_parent("/p", window, cx);
        d.run(window, cx);
        d.type_into_terminal("ls\r", cx);
    })
    .unwrap();
    cx.run_until_parked();
    let sent = fx.calls("blueprints.sendInput");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["data"], "ls\r");
    // After the failure the phase is Failed: input is dropped.
    w.update(cx, |d, _, cx| d.type_into_terminal("x", cx))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(fx.calls("blueprints.sendInput").len(), 1);
}

#[gpui::test]
async fn the_list_is_sorted_and_saving_adds_a_blueprint(cx: &mut TestAppContext) {
    let fx = fixture(cx, false);
    let stores = fx.stores.clone();
    let w = cx.add_window(move |_, cx| BlueprintsPanel::new(stores, cx));
    cx.run_until_parked();
    w.update(cx, |p, window, cx| {
        assert!(p.loaded);
        assert_eq!(p.blueprints.len(), 2);
        p.start_edit(None, window, cx);
        p.set_name_for_test("Alpha", window, cx);
        p.save(cx);
    })
    .unwrap();
    cx.run_until_parked();
    w.update(cx, |p, _, _| {
        assert!(p.draft.is_none());
        let names: Vec<_> = p.blueprints.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "Vite", "Zed"]);
    })
    .unwrap();
    let created = fx.calls("blueprints.create");
    assert_eq!(created[0]["name"], "Alpha");
    assert_eq!(created[0]["commands"].as_array().unwrap().len(), 1);
}

#[gpui::test]
async fn saving_without_a_name_is_refused_before_any_call(cx: &mut TestAppContext) {
    let fx = fixture(cx, false);
    let stores = fx.stores.clone();
    let w = cx.add_window(move |_, cx| BlueprintsPanel::new(stores, cx));
    cx.run_until_parked();
    w.update(cx, |p, window, cx| {
        p.start_edit(None, window, cx);
        p.save(cx);
        assert!(p.draft.is_some());
    })
    .unwrap();
    cx.run_until_parked();
    assert!(fx.calls("blueprints.create").is_empty());
}
