//! Tests of `workspaceio.go` and `workspacelogo_test.go`.

use super::*;
use crate::ops::testutil::{Recorder, open_ops};
use std::fs;
use std::path::Path;
use std::sync::Arc;

/// A 1x1 PNG as a data URL.
const TEST_LOGO: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

struct Seed {
    o: Arc<Ops>,
    rec: Arc<Recorder>,
    ws: t::Workspace,
    root: tempfile::TempDir,
    dir: tempfile::TempDir,
}

/// Builds a workspace with two apps under one root, each with a visible and a
/// hidden env var, two templates, commands, a second config set and a worktree
/// link.
fn seed_workspace() -> Seed {
    let dir = tempfile::tempdir().unwrap();
    let (o, rec) = open_ops(dir.path());
    let root = tempfile::tempdir().unwrap();
    let ws = o
        .workspaces_create(t::WorkspaceCreateInput {
            name: "Shop".into(),
            logo_data: Some(TEST_LOGO.into()),
            ..Default::default()
        })
        .unwrap();
    for name in ["api", "web"] {
        let d = root.path().join(name);
        fs::create_dir_all(&d).unwrap();
        let app = o
            .apps_create(
                ws.id,
                t::AppCreateInput {
                    name: name.into(),
                    project_path: d.to_string_lossy().into_owned(),
                },
            )
            .unwrap();
        let var = |k: &str, v: &str, p: bool| t::EnvVarCreateInput {
            key: k.into(),
            value: Some(v.into()),
            private: Some(p),
            ..Default::default()
        };
        o.env_vars_create(app.id, 0, var("URL", "http://localhost", false))
            .unwrap();
        o.env_vars_create(app.id, 0, var("TOKEN", "hunter2", true))
            .unwrap();
        let tpl = |p: &str, c: &str, private: bool| t::TemplateCreateInput {
            file_path: p.into(),
            content: Some(c.into()),
            private: Some(private),
        };
        o.templates_create(app.id, 0, tpl("a.txt", "plain", false))
            .unwrap();
        o.templates_create(app.id, 0, tpl(".env", "password=hunter2", true))
            .unwrap();
        let set = o.db.with(|q| q.resolve_active(app.id)).unwrap();
        o.db.with(|q| {
            q.upsert_run_config(
                set.id,
                t::KIND_DEV,
                None,
                Some(&[t::RunCommandInput {
                    label: Some("serve".into()),
                    command: "npm run dev".into(),
                }]),
            )?;
            q.upsert_run_config(
                set.id,
                t::KIND_SETUP,
                None,
                Some(&[t::RunCommandInput {
                    label: None,
                    command: "npm i".into(),
                }]),
            )
        })
        .unwrap();
        let cmd = |c: &str| t::RunCommandInput {
            label: None,
            command: c.into(),
        };
        o.run_config_save(
            app.id,
            set.id,
            "custom-checks",
            t::RunConfigSaveInput {
                name: Some("Quality checks".into()),
                detect_ready: Some(false),
                mode: Some("sequential".into()),
                commands: Some(vec![cmd("echo lint"), cmd("echo tests")]),
            },
        )
        .unwrap();
        o.config_sets_create(
            app.id,
            t::ConfigSetCreateInput {
                name: "staging".into(),
                activate: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        o.worktree_links_save(app.id, &["node_modules".to_string()])
            .unwrap();
    }
    Seed {
        o,
        rec,
        ws,
        root,
        dir,
    }
}

fn include() -> t::WorkspaceExportOptions {
    t::WorkspaceExportOptions {
        secrets: t::SECRETS_INCLUDE.into(),
    }
}

fn exclude() -> t::WorkspaceExportOptions {
    t::WorkspaceExportOptions {
        secrets: t::SECRETS_EXCLUDE.into(),
    }
}

#[test]
fn export_import_round_trip() {
    let s = seed_workspace();
    let o = &s.o;
    let seeded = o.apps_list(s.ws.id).unwrap();
    o.db.with(|q| q.set_app_exclude_from_start_all_t(seeded[1].id, true))
        .unwrap();
    let bundle = o.workspaces_export(s.ws.id, include(), true).unwrap();
    assert_eq!(bundle.format, t::WORKSPACE_BUNDLE_FORMAT);
    assert_eq!(bundle.version, 4);
    assert_eq!(bundle.secrets, t::SECRETS_INCLUDE);
    assert!(bundle.apps.len() == 2 && bundle.apps[0].path == "api" && !bundle.apps[0].absolute);

    // Import under a new base folder, with a different name.
    let new_base = tempfile::tempdir().unwrap();
    fs::create_dir_all(new_base.path().join("api")).unwrap();
    s.rec.clear();
    let res = o
        .workspaces_import(
            bundle,
            t::WorkspaceImportOptions {
                name: "Shop copy".into(),
                base_folder: new_base.path().to_string_lossy().into_owned(),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(res.workspace_id != 0 && res.app_ids.len() == 2 && res.name == "Shop copy");
    assert!(!res.apps[0].folder_missing && res.apps[1].folder_missing);
    assert_eq!(s.rec.entities().join(","), "workspace,app");

    let apps = o.apps_list(res.workspace_id).unwrap();
    assert!(apps.len() == 2 && apps[0].name == "api" && apps[1].name == "web");
    assert!(!apps[0].exclude_from_start_all && apps[1].exclude_from_start_all);
    assert_eq!(
        PathBuf::from(&apps[0].project_path),
        new_base.path().join("api")
    );
    assert_eq!(apps[0].active_config_set_name.as_deref(), Some("staging"));
    // The imported workspace is a copy: the original is untouched.
    let orig = o.apps_list(s.ws.id).unwrap();
    assert_eq!(
        PathBuf::from(&orig[0].project_path),
        s.root.path().join("api")
    );

    let sets = o.config_sets_list(apps[0].id).unwrap();
    assert_eq!(sets.len(), 2);
    for set in sets.iter().filter(|x| x.name == "Default") {
        let d = o.config_sets_get_detail(set.id).unwrap();
        let vals: HashMap<_, _> = d.env_vars.iter().map(|v| (v.key.clone(), v)).collect();
        assert!(vals["URL"].value == "http://localhost" && !vals["URL"].private);
        assert!(vals["TOKEN"].value == "hunter2" && vals["TOKEN"].private);
        assert_eq!(d.templates.len(), 2);
        let dev = d.dev_config.as_ref().unwrap();
        assert!(dev.commands.len() == 1 && dev.commands[0].command == "npm run dev");
        assert_eq!(dev.commands[0].label.as_deref(), Some("serve"));
        let setup = d.setup_config.as_ref().unwrap();
        assert!(setup.mode == "sequential" && setup.commands.len() == 1);
        let cfg = d
            .run_configs
            .iter()
            .find(|c| c.kind == "custom-checks")
            .expect("custom configuration missing from import");
        assert!(
            cfg.name == "Quality checks"
                && !cfg.detect_ready
                && cfg.mode == "sequential"
                && cfg.commands.len() == 2
                && cfg.commands[1].command == "echo tests"
        );
        assert!(d.build_config.is_none() && d.prod_config.is_none());
    }
    let links = o.worktree_links_get(apps[0].id).unwrap();
    assert_eq!(links, vec!["node_modules".to_string()]);
}

fn bundle_leaks(b: &t::WorkspaceBundle) -> bool {
    b.apps.iter().any(|a| {
        a.config_sets.iter().any(|cs| {
            cs.env_vars.iter().any(|v| v.value.contains("hunter2"))
                || cs.templates.iter().any(|t| t.content.contains("hunter2"))
        })
    })
}

fn default_set(b: &t::WorkspaceBundle) -> t::BundleConfigSet {
    b.apps[0]
        .config_sets
        .iter()
        .find(|c| c.name == "Default")
        .cloned()
        .expect("no Default config set")
}

#[test]
fn export_secret_modes() {
    let s = seed_workspace();
    let o = &s.o;
    // Placeholder is the default: keys and paths stay, secret values do not.
    let b = o
        .workspaces_export(s.ws.id, Default::default(), true)
        .unwrap();
    assert!(b.secrets == t::SECRETS_PLACEHOLDER && !bundle_leaks(&b));
    let cs = default_set(&b);
    let vars: HashMap<_, _> = cs.env_vars.iter().map(|v| (v.key.clone(), v)).collect();
    assert!(
        vars.len() == 2 && vars["TOKEN"].redacted && vars["TOKEN"].value == t::SECRET_PLACEHOLDER
    );
    assert!(vars["URL"].value == "http://localhost" && !vars["URL"].redacted);
    let tpls: HashMap<_, _> = cs
        .templates
        .iter()
        .map(|t| (t.file_path.clone(), t))
        .collect();
    assert!(
        tpls.len() == 2
            && tpls[".env"].redacted
            && !tpls["a.txt"].redacted
            && tpls["a.txt"].content == "plain"
    );

    // Exclude drops the secret items.
    let b = o.workspaces_export(s.ws.id, exclude(), true).unwrap();
    let cs = default_set(&b);
    assert!(
        !bundle_leaks(&b)
            && cs.env_vars.len() == 1
            && cs.templates.len() == 1
            && cs.templates[0].file_path == "a.txt"
    );

    // An untrusted (agent) caller asking for include gets placeholder.
    let b = o.workspaces_export(s.ws.id, include(), false).unwrap();
    assert!(b.secrets == t::SECRETS_PLACEHOLDER && !bundle_leaks(&b));
    assert!(
        o.workspaces_export(
            s.ws.id,
            t::WorkspaceExportOptions {
                secrets: "everything".into()
            },
            true
        )
        .is_err()
    );
}

#[test]
fn import_blanks_redacted_values() {
    let s = seed_workspace();
    let o = &s.o;
    let b = o
        .workspaces_export(s.ws.id, Default::default(), true)
        .unwrap();
    let dry = o
        .workspaces_import(
            b.clone(),
            t::WorkspaceImportOptions {
                dry_run: true,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        dry.workspace_id == 0
            && dry.apps[0].empty_env_vars == 1
            && dry.apps[0].empty_templates == 1,
        "dry run: {dry:?}"
    );
    assert_eq!(
        o.workspaces_list().unwrap().len(),
        1,
        "a dry run must not write"
    );

    let res = o.workspaces_import(b, Default::default()).unwrap();
    let apps = o.apps_list(res.workspace_id).unwrap();
    let sets = o.config_sets_list(apps[0].id).unwrap();
    let mut seen = 0;
    for set in sets {
        let det = o.config_sets_get_detail(set.id).unwrap();
        for v in det.env_vars.iter().filter(|v| v.key == "TOKEN") {
            seen += 1;
            assert!(v.value.is_empty() && v.private, "TOKEN: {v:?}");
        }
        for tpl in det.templates.iter().filter(|t| t.file_path == ".env") {
            assert!(tpl.content.is_empty() && tpl.private, ".env: {tpl:?}");
        }
    }
    assert!(seen > 0, "TOKEN key should survive the round trip");
}

#[test]
fn import_folder_remap_and_atomicity() {
    let s = seed_workspace();
    let o = &s.o;
    let b = o.workspaces_export(s.ws.id, exclude(), true).unwrap();
    let custom = tempfile::tempdir().unwrap();
    let custom_s = custom.path().to_string_lossy().into_owned();
    let res = o
        .workspaces_import(
            b.clone(),
            t::WorkspaceImportOptions {
                folders: [("web".to_string(), custom_s)].into(),
                ..Default::default()
            },
        )
        .unwrap();
    let apps = o.apps_list(res.workspace_id).unwrap();
    assert!(
        Path::new(&apps[1].project_path) == custom.path() && !res.apps[1].folder_missing,
        "override ignored: {:?}",
        apps[1]
    );

    // A bad second app refuses the whole import.
    let before = o.workspaces_list().unwrap().len();
    let mut bad = b.clone();
    bad.apps[1].config_sets[0].templates = vec![t::BundleTemplate {
        file_path: "../../etc/passwd".into(),
        ..Default::default()
    }];
    assert!(
        o.workspaces_import(bad, Default::default()).is_err(),
        "a template path escaping the app folder should be refused"
    );
    assert_eq!(o.workspaces_list().unwrap().len(), before);

    // Duplicate config set names are refused too.
    let mut dup = b;
    let first = dup.apps[0].config_sets[0].clone();
    dup.apps[0].config_sets.push(first);
    assert!(o.workspaces_import(dup, Default::default()).is_err());
    assert_eq!(o.workspaces_list().unwrap().len(), before);
}

#[test]
fn import_rejects_foreign_bundles() {
    let s = seed_workspace();
    let cases = [
        (
            "format",
            t::WorkspaceBundle {
                format: "other".into(),
                version: 1,
                ..Default::default()
            },
        ),
        (
            "version",
            t::WorkspaceBundle {
                format: t::WORKSPACE_BUNDLE_FORMAT.into(),
                version: 99,
                workspace: t::BundleWorkspace {
                    name: "x".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        ),
        (
            "name",
            t::WorkspaceBundle {
                format: t::WORKSPACE_BUNDLE_FORMAT.into(),
                version: 1,
                ..Default::default()
            },
        ),
    ];
    for (name, b) in cases {
        assert!(
            s.o.workspaces_import(b, Default::default()).is_err(),
            "{name}: should be refused"
        );
    }
}

// ---- workspacelogo_test.go ------------------------------------------------

fn logo_files(s: &Seed) -> Vec<String> {
    match fs::read_dir(wm_db::logos::logo_dir(s.dir.path())) {
        Ok(rd) => rd
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn workspace_logo_file() {
    let s = seed_workspace();
    let o = &s.o;
    let ws = &s.ws;
    let logos_dir = wm_db::logos::logo_dir(s.dir.path());
    assert!(
        !ws.logo_path.is_empty() && Path::new(&ws.logo_path).parent() == Some(logos_dir.as_path()),
        "create should store the logo in the logos folder: {:?}",
        ws.logo_path
    );
    assert!(Path::new(&ws.logo_path).exists());
    let got = o.workspaces_logo(ws.id).unwrap();
    assert!(got.starts_with("data:image/png;base64,"));

    let big = format!(
        "data:image/png;base64,{}",
        "A".repeat(2 * wm_db::logos::MAX_LOGO)
    );
    for bad in [
        "rocket".to_string(),
        "data:image/svg+xml;base64,PHN2Zz4=".to_string(),
        "data:image/png;base64,aGVsbG8=".to_string(), // not an image
        big,
    ] {
        let r = o.workspaces_update(
            ws.id,
            t::WorkspaceUpdateInput {
                logo_data: Some(bad.clone()),
                ..Default::default()
            },
        );
        assert!(r.is_err(), "logo {:.40} should be refused", bad);
    }
    assert_eq!(
        logo_files(&s).len(),
        1,
        "refused logos should leave no files"
    );

    // A name-only update keeps the logo; a new one replaces the old file.
    let same = o
        .workspaces_update(
            ws.id,
            t::WorkspaceUpdateInput {
                name: Some("Shop 2".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(same.logo_path, ws.logo_path);
    let upd = |data: &str| t::WorkspaceUpdateInput {
        logo_data: Some(data.into()),
        ..Default::default()
    };
    let replaced = o.workspaces_update(ws.id, upd(TEST_LOGO)).unwrap();
    assert_ne!(replaced.logo_path, ws.logo_path);
    assert!(
        !Path::new(&ws.logo_path).exists(),
        "old logo should be removed"
    );

    let cleared = o.workspaces_update(ws.id, upd("")).unwrap();
    assert!(cleared.logo_path.is_empty() && logo_files(&s).is_empty());

    let again = o.workspaces_update(ws.id, upd(TEST_LOGO)).unwrap();
    o.workspaces_delete(again.id).unwrap();
    assert!(logo_files(&s).is_empty(), "deleting should remove the logo");
}

fn find_workspace(o: &Ops, id: i64) -> t::Workspace {
    o.workspaces_list()
        .unwrap()
        .into_iter()
        .find(|w| w.id == id)
        .expect("workspace not found")
}

#[test]
fn import_keeps_valid_logo_and_drops_bad_one() {
    let s = seed_workspace();
    let o = &s.o;
    let mut b = o
        .workspaces_export(s.ws.id, Default::default(), true)
        .unwrap();
    assert!(
        b.workspace
            .icon
            .as_deref()
            .is_some_and(|i| i.starts_with("data:image/png;base64,")),
        "export should carry the logo image"
    );
    let base = tempfile::tempdir().unwrap();
    let base_s = base.path().to_string_lossy().into_owned();
    let res = o
        .workspaces_import(
            b.clone(),
            t::WorkspaceImportOptions {
                name: "Copy".into(),
                base_folder: base_s.clone(),
                ..Default::default()
            },
        )
        .unwrap();
    let imported = find_workspace(o, res.workspace_id);
    assert!(!imported.logo_path.is_empty() && imported.logo_path != s.ws.logo_path);

    b.workspace.icon = Some("rocket".into());
    let res = o
        .workspaces_import(
            b,
            t::WorkspaceImportOptions {
                name: "Copy 2".into(),
                base_folder: base_s,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(find_workspace(o, res.workspace_id).logo_path, "");
}

#[test]
fn helpers() {
    assert_eq!(slug("My App 2!"), "my-app-2");
    assert_eq!(slug("!!!"), "app");
    let mut used = HashSet::new();
    assert_eq!(unique_key("a", &mut used), "a");
    assert_eq!(unique_key("a", &mut used), "a-2");
    assert_eq!(posix_clean("a/./b/../c"), "a/c");
    assert_eq!(posix_clean("../x"), "../x");
}
