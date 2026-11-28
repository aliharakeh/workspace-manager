//! The panel on GPUI's `TestAppContext` with a scripted daemon and a real
//! temporary git repository.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{Entity, TestAppContext};
use serde_json::{Value, json};

use super::GitPanel;
use crate::link::Link;
use crate::local::LocalStore;
use crate::panels::PanelCtx;
use crate::route::AppTab;
use crate::state::{AppStoreEvent, Stores};

fn git_available() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn init_repo(dir: &std::path::Path) {
    for args in [
        &["init", "-b", "main"][..],
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ][..],
    ] {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
    }
}

struct Fixture {
    /// Held while the test runs: the panel installs the one global announcer.
    _serial: std::sync::MutexGuard<'static, ()>,
    stores: Stores,
    panel: Entity<GitPanel>,
    events: Arc<Mutex<Vec<AppStoreEvent>>>,
    _dir: tempfile::TempDir,
    _cfg: tempfile::TempDir,
}

fn fixture(cx: &mut TestAppContext) -> Fixture {
    let serial = crate::api::ANNOUNCER_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    init_repo(dir.path());
    let project = dir.path().to_string_lossy().into_owned();
    let cfg = tempfile::tempdir().unwrap();
    let link = Link::fake(move |method, _| {
        Ok(match method {
            "workspaces.list" => json!([{"id": 1, "name": "W", "logo_path": ""}]),
            "apps.list" => json!([{
                "id": 4, "workspace_id": 1, "name": "app", "project_path": project,
                "active_config_set_id": 9
            }]),
            "apps.get" => json!({
                "id": 4, "workspace_id": 1, "name": "app", "project_path": project,
                "active_config_set_id": 9
            }),
            "configSets.list" => json!([{"id": 9, "app_id": 4, "name": "default"}]),
            "worktreeLinks.get" => json!(["node_modules"]),
            "runner.status" => json!({"app_id": 4}),
            "runner.workspaceStatus" => json!([]),
            "runConfig.list" => json!([]),
            "settings.get" => json!({}),
            _ => Value::Null,
        })
    });
    let local = LocalStore::load(cfg.path());
    let events = Arc::new(Mutex::new(Vec::new()));
    let stores = cx.update(|cx| {
        gpui_component::init(cx);
        let stores = Stores::new(link, local, cx);
        stores.bootstrap(cx);
        let ev = events.clone();
        cx.subscribe(&stores.apps, move |_, e: &AppStoreEvent, _| {
            ev.lock().unwrap().push(e.clone())
        })
        .detach();
        stores
    });
    cx.run_until_parked();
    cx.update(|cx| stores.go_app(1, 4, AppTab::Git, cx));
    let ctx = PanelCtx {
        stores: stores.clone(),
        workspace_id: Some(1),
        app_id: Some(4),
    };
    let window = cx.add_window(|window, cx| GitPanel::new(ctx, window, cx));
    let panel = window.root(cx).unwrap();
    Fixture {
        _serial: serial,
        stores,
        panel,
        events,
        _dir: dir,
        _cfg: cfg,
    }
}
/// Git runs on helper threads: wait for the condition, pumping the UI.
fn wait_for(cx: &mut TestAppContext, what: &str, cond: impl Fn(&mut TestAppContext) -> bool) {
    cx.executor().allow_parking();
    for _ in 0..600 {
        cx.run_until_parked();
        if cond(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

#[gpui::test]
async fn loads_the_git_state_of_the_app(cx: &mut TestAppContext) {
    if !git_available() {
        return;
    }
    let f = fixture(cx);
    let panel = f.panel.clone();
    wait_for(cx, "the git state", |cx| {
        panel.read_with(cx, |p, _| p.info.is_some())
    });
    panel.read_with(cx, |p, _| {
        let info = p.info.as_ref().unwrap();
        assert!(info.is_repo);
        assert_eq!(info.worktrees.len(), 1);
        assert!(info.worktrees[0].main && info.worktrees[0].current);
        assert_eq!(info.local_branches.len(), 1);
        assert_eq!(info.local_branches[0].name, "main");
        assert_eq!(p.links, vec!["node_modules".to_string()]);
        assert_eq!(p.set_name(Some(9)).as_deref(), Some("default"));
        assert_eq!(p.set_name(Some(1)), None);
    });
}

#[gpui::test]
async fn a_git_write_is_announced_as_app_data(cx: &mut TestAppContext) {
    if !git_available() {
        return;
    }
    let f = fixture(cx);
    let panel = f.panel.clone();
    wait_for(cx, "the git state", |cx| {
        panel.read_with(cx, |p, _| p.info.is_some())
    });
    panel.update(cx, |p, cx| p.handle_prune(cx));
    wait_for(cx, "the prune output", |cx| {
        panel.read_with(cx, |p, _| p.output.is_some())
    });
    panel.read_with(cx, |p, _| {
        assert_eq!(p.output.as_deref(), Some("Nothing to prune."))
    });
    // The announcement reached the stores like any other writer's event.
    wait_for(cx, "the dataChanged event", |_| {
        f.events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, AppStoreEvent::AppDataChanged { entity } if entity == "git"))
    });
    let _ = &f.stores;
}

#[gpui::test]
async fn selections_of_vanished_rows_are_dropped_on_reload(cx: &mut TestAppContext) {
    if !git_available() {
        return;
    }
    let f = fixture(cx);
    let panel = f.panel.clone();
    wait_for(cx, "the git state", |cx| {
        panel.read_with(cx, |p, _| p.info.is_some())
    });
    panel.update(cx, |p, cx| {
        p.sel_branches = vec!["main".into(), "gone".into()];
        p.sel_worktrees = vec!["/nowhere".into()];
        p.reload(true, cx);
    });
    wait_for(cx, "the reload", |cx| {
        panel.read_with(cx, |p, _| !p.loading)
    });
    panel.read_with(cx, |p, _| {
        assert_eq!(p.sel_branches, vec!["main".to_string()]);
        assert!(p.sel_worktrees.is_empty());
    });
}
