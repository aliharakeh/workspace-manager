//! Port of `daemon/ops/workspacerun_test.go`.

use std::collections::HashMap;
use std::time::Duration;

use wm_api::types as t;

use super::testutil::setup;

struct Cleanup(std::sync::Arc<crate::ops::Ops>, i64);

impl Drop for Cleanup {
    fn drop(&mut self) {
        for a in self.0.apps_list(self.1).unwrap_or_default() {
            let _ = self.0.runner_stop(a.id);
        }
        // Let the processes release their folders.
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn start_and_stop_workspace() {
    let f = setup();
    let o = f.o.clone();
    let first = o.apps_get(f.app_id).unwrap();
    let long = if cfg!(windows) {
        "ping -n 30 127.0.0.1"
    } else {
        "sleep 30"
    };
    // Killed process trees can hold their folder for a moment on Windows, so
    // the apps run in folders the test does not have to remove.
    let scratch = || {
        tempfile::Builder::new()
            .prefix("wm-startall")
            .tempdir()
            .unwrap()
            .keep()
    };
    let save = |app: i64| {
        o.run_config_save(
            app,
            0,
            t::KIND_DEV,
            t::RunConfigSaveInput {
                mode: Some("parallel".into()),
                commands: Some(vec![t::RunCommandInput {
                    label: None,
                    command: long.into(),
                }]),
                ..Default::default()
            },
        )
        .unwrap();
    };
    let first_dir = scratch();
    o.apps_update(
        f.app_id,
        t::AppUpdateInput {
            project_path: Some(first_dir.to_string_lossy().into_owned()),
            ..Default::default()
        },
    )
    .unwrap();
    let mk = |name: &str, with_command: bool| {
        let app = o
            .apps_create(
                first.workspace_id,
                t::AppCreateInput {
                    name: name.into(),
                    project_path: scratch().to_string_lossy().into_owned(),
                },
            )
            .unwrap();
        if with_command {
            save(app.id);
        }
        app.id
    };
    save(f.app_id);
    let flagged = mk("flagged", true);
    let picked = mk("picked", true);
    let _cleanup = Cleanup(o.clone(), first.workspace_id);

    // The flag persists, is announced, and is read back with the app.
    f.rec.clear();
    o.apps_update(
        flagged,
        t::AppUpdateInput {
            exclude_from_start_all: Some(true),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(
        !f.rec.entities().is_empty(),
        "setting the exclusion was not announced"
    );
    assert!(
        o.apps_get(flagged).unwrap().exclude_from_start_all,
        "exclusion was not stored"
    );

    let statuses = |res: &t::WorkspaceRunResult| -> HashMap<i64, String> {
        res.results
            .iter()
            .map(|r| (r.app_id, r.status.clone()))
            .collect()
    };
    let check = |res: &t::WorkspaceRunResult, want: &[(i64, &str)]| {
        let got = statuses(res);
        for (id, status) in want {
            assert_eq!(
                got.get(id).map(String::as_str),
                Some(*status),
                "app {id} (all: {:?})",
                res.results
            );
        }
    };

    for sequential in [false, true] {
        // "picked" is excluded for this start only; "flagged" by its flag.
        let res = o
            .runner_start_workspace(first.workspace_id, &[picked], sequential)
            .unwrap();
        check(
            &res,
            &[
                (f.app_id, "started"),
                (flagged, "excluded"),
                (picked, "excluded"),
            ],
        );

        // A second start skips what already runs and reports it as such.
        let res = o
            .runner_start_workspace(first.workspace_id, &[picked], sequential)
            .unwrap();
        check(
            &res,
            &[
                (f.app_id, "skipped"),
                (flagged, "excluded"),
                (picked, "excluded"),
            ],
        );

        // Stop all stops what runs, skips the rest, and honours the exclude list.
        o.runner_run(picked).unwrap();
        let res = o
            .runner_stop_workspace(first.workspace_id, &[picked])
            .unwrap();
        check(
            &res,
            &[
                (f.app_id, "stopped"),
                (flagged, "skipped"),
                (picked, "excluded"),
            ],
        );
        o.runner_stop(picked).unwrap();
    }

    // An app that cannot start is an error entry; the others still start.
    let broken = mk("broken", false);
    let res = o
        .runner_start_workspace(first.workspace_id, &[], false)
        .unwrap();
    check(
        &res,
        &[
            (f.app_id, "started"),
            (picked, "started"),
            (flagged, "excluded"),
        ],
    );
    let got = statuses(&res).remove(&broken).unwrap_or_default();
    assert!(
        got == "started" || got == "error",
        "broken app: unexpected status {got:?}"
    );

    assert!(
        o.runner_start_workspace(99999, &[], false).is_err(),
        "an unknown workspace must fail"
    );
}
