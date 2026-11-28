//! Port of `daemon/ops/shared_test.go`.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::json;
use wm_api::Kind;
use wm_api::types as t;
use wm_db::queries::CreateWorkspaceEnvVarParams;

use crate::ops::Ops;
use crate::ops::testutil::{Fixture, setup};

fn sp(s: &str) -> Option<String> {
    Some(s.to_string())
}

/// A workspace with a "dev2" shared set holding DATABASE_URL and a hidden
/// DATABASE_PASSWORD, and one app with a config set to link.
struct SharedFixture {
    base: Fixture,
    o: Arc<Ops>,
    app_id: i64,
    set_id: i64, // the app's config set
    shared: t::SharedSet,
    url: t::SharedEnvVar,
    pwd: t::SharedEnvVar,
}

fn new_shared_fixture() -> SharedFixture {
    let base = setup();
    let o = base.o.clone();
    let app_id = base.app_id;
    let app = o.apps_get(app_id).unwrap();
    let shared = o.shared_sets_create(app.workspace_id, "dev2").unwrap();
    let url = o
        .shared_vars_create(
            shared.id,
            t::EnvVarCreateInput {
                key: "DATABASE_URL".into(),
                value: sp("postgres://dev2"),
                ..Default::default()
            },
        )
        .unwrap();
    let pwd = o
        .shared_vars_create(
            shared.id,
            t::EnvVarCreateInput {
                key: "DATABASE_PASSWORD".into(),
                value: sp("hunter2"),
                private: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    SharedFixture {
        set_id: app.active_config_set_id.unwrap(),
        base,
        o,
        app_id,
        shared,
        url,
        pwd,
    }
}

impl SharedFixture {
    fn link(&self) -> t::ConfigSet {
        self.o
            .config_sets_link_shared(
                self.set_id,
                t::SharedLinkInput {
                    shared_set_id: self.shared.id,
                    replace: false,
                },
            )
            .unwrap()
    }

    fn vars(&self) -> HashMap<String, t::EnvVar> {
        self.o
            .env_vars_list(self.app_id, self.set_id)
            .unwrap()
            .into_iter()
            .map(|v| (v.key.clone(), v))
            .collect()
    }

    fn env_create(&self, key: &str, value: &str) {
        self.o
            .env_vars_create(
                self.app_id,
                self.set_id,
                t::EnvVarCreateInput {
                    key: key.into(),
                    value: sp(value),
                    ..Default::default()
                },
            )
            .unwrap();
    }
}

fn update_value(v: &str) -> t::EnvVarUpdateInput {
    t::EnvVarUpdateInput {
        value: sp(v),
        ..Default::default()
    }
}

fn kind_of<T: std::fmt::Debug>(r: wm_api::Result<T>) -> Kind {
    r.unwrap_err().kind
}

#[test]
fn link_takes_every_variable_as_read_only_rows() {
    let f = new_shared_fixture();
    let cs = f.link();
    assert!(
        cs.shared_set_id == Some(f.shared.id) && cs.shared_set_name.as_deref() == Some("dev2"),
        "config set not linked: {cs:?}"
    );
    let vars = f.vars();
    assert!(
        vars.len() == 2
            && vars["DATABASE_URL"].value == "postgres://dev2"
            && vars["DATABASE_URL"].shared_var_id.is_some(),
        "unexpected rows: {vars:?}"
    );
    // The row is read-only in the app.
    let id = vars["DATABASE_URL"].id;
    let err = f.o.env_vars_update(id, update_value("x")).unwrap_err();
    assert_eq!(err.kind, Kind::Invalid, "shared row was editable");
    assert!(f.o.env_vars_delete(id).is_err(), "shared row was deletable");
    // The app can still add its own variables next to it.
    f.env_create("PORT", "3001");
}

#[test]
fn workspace_edits_reach_linked_rows_immediately() {
    let f = new_shared_fixture();
    f.link();

    f.o.shared_vars_update(f.url.id, update_value("postgres://new"))
        .unwrap();
    assert_eq!(f.vars()["DATABASE_URL"].value, "postgres://new");

    // Options and the selected choice travel with the value.
    let opts = vec![
        t::EnvVarOption {
            label: "a".into(),
            value: "A".into(),
        },
        t::EnvVarOption {
            label: "b".into(),
            value: "B".into(),
        },
    ];
    f.o.shared_vars_update(
        f.url.id,
        t::EnvVarUpdateInput {
            options: Some(opts),
            selected: sp("b"),
            ..Default::default()
        },
    )
    .unwrap();
    let v = f.vars()["DATABASE_URL"].clone();
    assert!(
        v.value == "B" && v.selected == "b" && v.options.len() == 2,
        "choice did not propagate: {v:?}"
    );

    // So does the hidden flag.
    assert!(
        f.vars()["DATABASE_PASSWORD"].private,
        "hidden flag lost on link"
    );
    f.o.shared_vars_update(
        f.pwd.id,
        t::EnvVarUpdateInput {
            private: Some(false),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        !f.vars()["DATABASE_PASSWORD"].private,
        "hidden flag did not propagate"
    );
}

#[test]
fn edits_reach_every_linked_config_set() {
    let f = new_shared_fixture();
    f.link();
    // A second app, also linked.
    let app = f.o.apps_get(f.app_id).unwrap();
    let project = tempfile::tempdir().unwrap();
    let other =
        f.o.apps_create(
            app.workspace_id,
            t::AppCreateInput {
                name: "other".into(),
                project_path: project.path().to_string_lossy().into_owned(),
            },
        )
        .unwrap();
    f.o.config_sets_link_shared(
        other.active_config_set_id.unwrap(),
        t::SharedLinkInput {
            shared_set_id: f.shared.id,
            replace: false,
        },
    )
    .unwrap();
    f.o.shared_vars_update(f.url.id, update_value("v2"))
        .unwrap();
    let other_vars = f.o.env_vars_list(other.id, 0).unwrap();
    assert!(
        other_vars.len() == 2 && f.vars()["DATABASE_URL"].value == "v2",
        "not every linked config set was updated"
    );
    let d = f.o.shared_sets_get(f.shared.id).unwrap();
    for v in d.vars {
        if v.id == f.url.id {
            assert_eq!(v.used_by.len(), 2, "usage not listed: {:?}", v.used_by);
        }
        if v.id == f.pwd.id {
            assert_eq!(
                v.used_by.len(),
                2,
                "private variable usage not listed: {:?}",
                v.used_by
            );
        }
    }
}

#[test]
fn rename_propagates_and_refuses_collisions() {
    let f = new_shared_fixture();
    f.link();
    f.o.shared_vars_update(
        f.url.id,
        t::EnvVarUpdateInput {
            key: sp("DB_URL"),
            ..Default::default()
        },
    )
    .unwrap();
    let vars = f.vars();
    assert!(
        !vars.contains_key("DATABASE_URL") && vars["DB_URL"].value == "postgres://dev2",
        "rename did not propagate: {vars:?}"
    );
    // An own variable with the target name blocks the rename and names where.
    f.env_create("TAKEN", "1");
    let err =
        f.o.shared_vars_update(
            f.url.id,
            t::EnvVarUpdateInput {
                key: sp("TAKEN"),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err.kind == Kind::Conflict && err.message.contains("app /"),
        "collision not refused with a location: {err:?}"
    );
    assert!(
        !f.vars()["DB_URL"].value.is_empty(),
        "refused rename left the rows changed"
    );
}

#[test]
fn deleting_a_variable_or_set_cleans_the_apps() {
    let f = new_shared_fixture();
    f.link();
    f.o.shared_vars_delete(f.pwd.id).unwrap();
    let vars = f.vars();
    assert!(
        vars.len() == 1 && vars["DATABASE_URL"].id != 0,
        "variable delete did not cascade: {vars:?}"
    );
    f.o.shared_sets_delete(f.shared.id).unwrap();
    let vars = f.vars();
    assert!(vars.is_empty(), "set delete left rows: {vars:?}");
    for s in f.o.config_sets_list(f.app_id).unwrap() {
        assert!(
            s.shared_set_id.is_none(),
            "config set still linked to a deleted set: {s:?}"
        );
    }
}

#[test]
fn link_conflict_with_own_variable() {
    let f = new_shared_fixture();
    f.env_create("DATABASE_URL", "mine");
    let r = f.o.config_sets_link_shared(
        f.set_id,
        t::SharedLinkInput {
            shared_set_id: f.shared.id,
            replace: false,
        },
    );
    assert_eq!(
        kind_of(r),
        Kind::Conflict,
        "clash not reported as a conflict"
    );
    let v = f.vars()["DATABASE_URL"].clone();
    assert!(
        v.value == "mine" && v.shared_var_id.is_none(),
        "refused link changed the own variable: {v:?}"
    );
    f.o.config_sets_link_shared(
        f.set_id,
        t::SharedLinkInput {
            shared_set_id: f.shared.id,
            replace: true,
        },
    )
    .unwrap();
    let v = f.vars()["DATABASE_URL"].clone();
    assert!(
        v.value == "postgres://dev2" && v.shared_var_id.is_some(),
        "replace did not take the shared value: {v:?}"
    );
}

#[test]
fn relink_changes_selection_and_source() {
    let f = new_shared_fixture();
    f.link();
    assert_eq!(f.vars().len(), 2, "link did not take every variable");
    // Link to a differently named set: the old rows are replaced.
    let app = f.o.apps_get(f.app_id).unwrap();
    let other = f.o.shared_sets_create(app.workspace_id, "prod").unwrap();
    f.o.shared_vars_create(
        other.id,
        t::EnvVarCreateInput {
            key: "API_KEY".into(),
            value: sp("k"),
            ..Default::default()
        },
    )
    .unwrap();
    let cs =
        f.o.config_sets_link_shared(
            f.set_id,
            t::SharedLinkInput {
                shared_set_id: other.id,
                replace: false,
            },
        )
        .unwrap();
    assert_eq!(
        cs.shared_set_name.as_deref(),
        Some("prod"),
        "source not switched"
    );
    let vars = f.vars();
    assert!(
        vars.len() == 1 && vars["API_KEY"].shared_var_id.is_some(),
        "old rows were not replaced: {vars:?}"
    );
    // A shared set of another workspace is refused.
    let ws2 =
        f.o.workspaces_create(t::WorkspaceCreateInput {
            name: "w2".into(),
            ..Default::default()
        })
        .unwrap();
    let foreign = f.o.shared_sets_create(ws2.id, "dev2").unwrap();
    assert!(
        f.o.config_sets_link_shared(
            f.set_id,
            t::SharedLinkInput {
                shared_set_id: foreign.id,
                replace: false,
            },
        )
        .is_err(),
        "linked to a shared set of another workspace"
    );
}

#[test]
fn new_shared_variables_reach_linked_sets() {
    let f = new_shared_fixture();
    f.link();
    f.o.shared_vars_create(
        f.shared.id,
        t::EnvVarCreateInput {
            key: "LATER".into(),
            value: sp("1"),
            ..Default::default()
        },
    )
    .unwrap();
    let vars = f.vars();
    let v = &vars["LATER"];
    assert!(
        v.shared_var_id.is_some() && v.value == "1",
        "new shared variable was not mirrored: {vars:?}"
    );
}

#[test]
fn refresh_adds_missing_mirrors_and_keeps_own_variables() {
    let f = new_shared_fixture();
    f.link();
    // Simulate a variable that appeared without being mirrored, plus an own clash.
    let mk = |key: &str, value: &str| {
        f.o.db
            .with(|q| {
                q.create_workspace_env_var(&CreateWorkspaceEnvVarParams {
                    workspace_config_set_id: f.shared.id,
                    key: key.into(),
                    value: value.into(),
                    ..Default::default()
                })
            })
            .unwrap()
    };
    let row = mk("ORPHAN", "o");
    mk("OWN", "shared");
    f.env_create("OWN", "mine");
    f.o.shared_links_refresh().unwrap();
    let vars = f.vars();
    assert_eq!(
        vars["ORPHAN"].shared_var_id,
        Some(row.id),
        "missing variable was not linked: {vars:?}"
    );
    let v = &vars["OWN"];
    assert!(
        v.shared_var_id.is_none() && v.value == "mine",
        "refresh overwrote an own variable: {v:?}"
    );
}

#[test]
fn unlink_keeps_or_deletes() {
    for keep in [true, false] {
        let f = new_shared_fixture();
        f.link();
        let cs = f.o.config_sets_unlink_shared(f.set_id, keep).unwrap();
        assert!(cs.shared_set_id.is_none(), "still linked: {cs:?}");
        let vars = f.vars();
        if keep {
            let v = vars["DATABASE_URL"].clone();
            assert!(
                v.shared_var_id.is_none() && v.value == "postgres://dev2",
                "kept row should become the app's own: {v:?}"
            );
            // The app's own now: editable, and no longer follows the workspace.
            f.o.env_vars_update(v.id, update_value("mine")).unwrap();
            f.o.shared_vars_update(f.url.id, update_value("later"))
                .unwrap();
            assert_eq!(
                f.vars()["DATABASE_URL"].value,
                "mine",
                "an unlinked row still followed the workspace"
            );
        } else {
            assert!(vars.is_empty(), "rows not deleted: {vars:?}");
        }
    }
}

#[test]
fn other_writes_leave_shared_rows_alone() {
    let f = new_shared_fixture();
    f.link();
    // The AI's reviewed patch cannot change or delete a shared row.
    f.o.config_sets_apply_changes(
        f.app_id,
        f.set_id,
        t::AppAIPatch {
            env: Some(t::AppAIEnvPatch {
                upsert: vec![t::AppAIEnvUpsert {
                    key: "DATABASE_URL".into(),
                    value: "ai".into(),
                }],
                delete: vec!["DATABASE_URL".into()],
            }),
            ..Default::default()
        },
    )
    .unwrap();
    let v = f.vars()["DATABASE_URL"].clone();
    assert!(
        v.value == "postgres://dev2" && v.shared_var_id.is_some(),
        "AI patch changed a shared row: {v:?}"
    );
    // Copying a config set into a linked one keeps the shared rows and skips
    // the keys they own.
    let src =
        f.o.config_sets_create(
            f.app_id,
            t::ConfigSetCreateInput {
                name: "src".into(),
                ..Default::default()
            },
        )
        .unwrap();
    for (k, val) in [("DATABASE_URL", "from-src"), ("EXTRA", "1")] {
        f.o.env_vars_create(
            f.app_id,
            src.id,
            t::EnvVarCreateInput {
                key: k.into(),
                value: sp(val),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let parts = t::CopyParts {
        env: Some(json!(true)),
        ..Default::default()
    };
    f.o.config_sets_copy_from(f.set_id, src.id, Some(&parts))
        .unwrap();
    let vars = f.vars();
    assert!(
        vars["DATABASE_URL"].value == "postgres://dev2"
            && vars["DATABASE_URL"].shared_var_id.is_some()
            && vars["EXTRA"].value == "1",
        "copy disturbed the shared rows: {vars:?}"
    );
}

#[test]
fn export_import_keeps_shared_links() {
    let f = new_shared_fixture();
    f.link();
    f.env_create("PORT", "3001");
    let app = f.o.apps_get(f.app_id).unwrap();

    // With secrets included, the shared rows are not repeated as app variables.
    let bundle =
        f.o.workspaces_export(
            app.workspace_id,
            t::WorkspaceExportOptions {
                secrets: t::SECRETS_INCLUDE.into(),
            },
            true,
        )
        .unwrap();
    assert!(
        bundle.version == 2 && bundle.workspace.shared_sets.len() == 1,
        "shared config missing from the bundle: v{} {:?}",
        bundle.version,
        bundle.workspace.shared_sets
    );
    let cs = &bundle.apps[0].config_sets[0];
    assert!(
        cs.shared_set == "dev2"
            && cs.shared_keys.len() == 2
            && cs.env_vars.len() == 1
            && cs.env_vars[0].key == "PORT",
        "link not recorded: {cs:?}"
    );

    let folder = tempfile::tempdir().unwrap();
    let mut folders = std::collections::BTreeMap::new();
    folders.insert(
        bundle.apps[0].key.clone(),
        folder.path().to_string_lossy().into_owned(),
    );
    let res =
        f.o.workspaces_import(
            bundle,
            t::WorkspaceImportOptions {
                name: "copy".into(),
                folders,
                ..Default::default()
            },
        )
        .unwrap();
    let got: HashMap<String, t::EnvVar> =
        f.o.env_vars_list(res.app_ids[0], 0)
            .unwrap()
            .into_iter()
            .map(|v| (v.key.clone(), v))
            .collect();
    assert!(
        got.len() == 3
            && got["DATABASE_URL"].shared_var_id.is_some()
            && got["DATABASE_PASSWORD"].value == "hunter2"
            && got["PORT"].shared_var_id.is_none(),
        "imported rows wrong: {got:?}"
    );
    // The import is live too: its shared set is its own, not the original's.
    let sets = f.o.shared_sets_list(res.workspace_id).unwrap();
    assert!(
        sets.len() == 1 && sets[0].workspace_id != app.workspace_id,
        "import did not create its own shared set: {sets:?}"
    );
    let d = f.o.shared_sets_get(sets[0].id).unwrap();
    for v in d.vars {
        if v.key == "DATABASE_URL" {
            f.o.shared_vars_update(v.id, update_value("imported-new"))
                .unwrap();
        }
    }
    for v in f.o.env_vars_list(res.app_ids[0], 0).unwrap() {
        if v.key == "DATABASE_URL" {
            assert_eq!(v.value, "imported-new", "imported link is not live");
        }
    }
    assert_eq!(
        f.vars()["DATABASE_URL"].value,
        "postgres://dev2",
        "editing the copy changed the original workspace"
    );
}

#[test]
fn export_without_shared_config_stays_version_one() {
    let f = setup();
    let app = f.o.apps_get(f.app_id).unwrap();
    let bundle =
        f.o.workspaces_export(app.workspace_id, t::WorkspaceExportOptions::default(), true)
            .unwrap();
    assert_eq!(
        bundle.version,
        t::WORKSPACE_BUNDLE_BASE_VERSION,
        "a bundle without shared config should stay readable by older builds"
    );
}

#[test]
fn import_rejects_broken_shared_links() {
    let f = new_shared_fixture();
    f.link();
    let app = f.o.apps_get(f.app_id).unwrap();
    let mut bundle =
        f.o.workspaces_export(
            app.workspace_id,
            t::WorkspaceExportOptions {
                secrets: t::SECRETS_INCLUDE.into(),
            },
            true,
        )
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut folders = std::collections::BTreeMap::new();
    folders.insert(
        bundle.apps[0].key.clone(),
        folder.path().to_string_lossy().into_owned(),
    );
    let opts = t::WorkspaceImportOptions {
        name: "x".into(),
        folders,
        ..Default::default()
    };
    bundle.apps[0].config_sets[0].shared_keys = vec!["NOPE".into()];
    assert!(
        f.o.workspaces_import(bundle.clone(), opts.clone()).is_err(),
        "imported a link to a key the shared set does not have"
    );
    bundle.apps[0].config_sets[0].shared_keys = vec!["DATABASE_URL".into()];
    bundle.apps[0].config_sets[0].shared_set = "ghost".into();
    assert!(
        f.o.workspaces_import(bundle, opts).is_err(),
        "imported a link to a missing shared set"
    );
    let _ = &f.base;
}

// ---- env providers (port of envprovider_test.go) ---------------------------

fn provider(command: &str, dir: &std::path::Path) -> t::EnvProvider {
    t::EnvProvider {
        command: command.into(),
        directory: dir.to_string_lossy().into_owned(),
        timeout: 30,
    }
}

#[test]
fn provider_bundle_without_declared_keys() {
    let f = new_shared_fixture();
    f.link();
    let dir = tempfile::tempdir().unwrap();
    let p = provider("echo private-command", dir.path());
    f.o.env_provider_save(true, f.shared.id, p.clone()).unwrap();
    // The script does not require existing local variable keys.
    f.o.env_provider_save(false, f.set_id, p.clone()).unwrap();
    let app = f.o.apps_get(f.app_id).unwrap();
    for trusted in [false, true] {
        let b =
            f.o.workspaces_export(
                app.workspace_id,
                t::WorkspaceExportOptions {
                    secrets: t::SECRETS_INCLUDE.into(),
                },
                trusted,
            )
            .unwrap();
        assert_eq!(
            b.workspace.shared_sets[0].env_provider.is_some(),
            trusted,
            "provider export privacy mismatch"
        );
        if trusted {
            assert_eq!(b.version, 3, "dynamic config requires bundle version 3");
            let base = tempfile::tempdir().unwrap();
            let result =
                f.o.workspaces_import(
                    b,
                    t::WorkspaceImportOptions {
                        name: "copy".into(),
                        base_folder: base.path().to_string_lossy().into_owned(),
                        ..Default::default()
                    },
                )
                .unwrap();
            let sets = f.o.shared_sets_list(result.workspace_id).unwrap();
            assert_eq!(sets.len(), 1);
            let got = f.o.env_provider_get(true, sets[0].id).unwrap();
            assert_eq!(got.command, p.command, "provider lost on import");
        }
    }
}

#[test]
fn provider_run_saves_linkable_variables() {
    let f = new_shared_fixture();
    let dir = tempfile::tempdir().unwrap();
    let p = provider(r#"echo {"GEN_TOKEN":"abc"}"#, dir.path());
    f.o.env_provider_save(true, f.shared.id, p).unwrap();
    f.o.env_provider_run(true, f.shared.id).unwrap();
    let detail = f.o.shared_sets_get(f.shared.id).unwrap();
    assert!(
        detail
            .vars
            .iter()
            .any(|v| v.key == "GEN_TOKEN" && v.value == "abc" && v.private),
        "script output was not saved as a shared variable"
    );
    f.link(); // the generated variable is linkable
}

#[test]
fn provider_output_overrides_manual_variables() {
    let f = new_shared_fixture();
    f.link();
    let manual =
        f.o.env_vars_create(
            f.app_id,
            f.set_id,
            t::EnvVarCreateInput {
                key: "MANUAL".into(),
                value: sp("old"),
                ..Default::default()
            },
        )
        .unwrap();
    let shared_manual =
        f.o.shared_vars_create(
            f.shared.id,
            t::EnvVarCreateInput {
                key: "SHARED_MANUAL".into(),
                value: sp("old"),
                ..Default::default()
            },
        )
        .unwrap();
    // Go ignores the result: the key already exists as a linked row.
    let _ = f.o.env_vars_create(
        f.app_id,
        f.set_id,
        t::EnvVarCreateInput {
            key: "SHARED_MANUAL".into(),
            value: sp("old"),
            ..Default::default()
        },
    );
    let dir = tempfile::tempdir().unwrap();
    f.o.env_provider_save(
        true,
        f.shared.id,
        provider(r#"echo {"SHARED_MANUAL":"new"}"#, dir.path()),
    )
    .unwrap();
    f.o.env_provider_run(true, f.shared.id).unwrap();
    assert_eq!(f.o.shared_vars_get(shared_manual.id).unwrap().value, "new");
    for v in f.o.env_vars_list(f.app_id, f.set_id).unwrap() {
        assert!(
            !(v.key == "SHARED_MANUAL" && v.value != "new"),
            "linked app variable not overridden: {:?}",
            v.value
        );
        assert!(
            !(v.id == manual.id && v.value != "old"),
            "unrelated variable changed"
        );
    }
}
