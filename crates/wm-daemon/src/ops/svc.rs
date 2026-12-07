//! Bridge to the services (runner, blueprints, providers) and the operations
//! that drive them (port of `runner.go`, `workspacerun.go`,
//! `templaterender.go`, the run half of `envprovider.go` and the blueprint
//! runs of `misc.go`). The services are blocking, so these are synchronous
//! like every other operation.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use wm_api::types as t;
use wm_api::{Error, Result};
use wm_db::Db;

use super::runconfig::check_config_kind;
use super::{Ops, Publisher, ok};

/// Builds the operations with the publisher and the runner's event sink.
pub(crate) fn build(
    db: Arc<Db>,
    publisher: Arc<dyn Publisher>,
    broker: wm_services::Broadcast,
) -> Ops {
    let notify: wm_services::NotifyFn = Arc::new(wm_native::notify);
    let o = Ops::with_services(db, Some(broker), Some(notify));
    o.set_publisher(publisher);
    o
}

/// Go `services.ValidateReadyURLPattern`.
pub(crate) fn validate_ready_url_pattern(source: &str, flags: &str) -> Result<(), String> {
    wm_services::validate_ready_url_pattern(source, flags)
}

/// Go `services.InvalidateReadyURLPatternsCache`.
pub(crate) fn invalidate_ready_url_patterns_cache() {
    wm_services::invalidate_ready_url_patterns_cache();
}

impl Ops {
    /// Go `o.Runner.StopAll` (on shutdown).
    pub fn runner_stop_all(&self) {
        self.runner.stop_all();
    }

    /// Go `o.Runner.GetStatus(appID)`.
    pub fn runner_status(&self, app_id: i64) -> t::StatusEvent {
        self.runner.get_status(app_id)
    }

    pub fn runner_workspace_status(&self, workspace_id: i64) -> Result<Vec<t::StatusEvent>> {
        let apps = self.db.with(|q| q.list_apps_by_workspace_t(workspace_id))?;
        Ok(apps.iter().map(|a| self.runner.get_status(a.id)).collect())
    }

    /// The recent terminal output of one command of the app's current run, so a
    /// terminal opened late can catch up before live events.
    pub fn runner_output(&self, app_id: i64, command_id: i64) -> t::RunnerOutput {
        self.runner.get_output(app_id, command_id)
    }

    pub fn runner_diagnostics(&self, q: t::DiagnosticsQuery) -> Result<t::DiagnosticsResult> {
        self.runner.diagnostics(&q)
    }

    /// Sets the terminal size of a running command.
    pub fn runner_resize(&self, app_id: i64, command_id: i64, cols: i32, rows: i32) -> t::OkResult {
        self.runner.resize(app_id, command_id, cols, rows);
        ok()
    }

    pub fn runner_run(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner_start(app_id, t::KIND_DEV, 0)
    }

    pub fn runner_prod(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner_start(app_id, t::KIND_PROD, 0)
    }

    pub fn runner_build(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner_start(app_id, t::KIND_BUILD, 0)
    }

    pub fn runner_setup(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner_start(app_id, t::KIND_SETUP, 0)
    }

    /// Selects a config set for this run without changing the app's active
    /// set. A zero `config_set_id` keeps the GUI and older clients' default.
    pub fn runner_start(
        &self,
        app_id: i64,
        kind: &str,
        config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        self.runner_start_with(app_id, kind, config_set_id, None)
    }

    /// [`runner_start`](Self::runner_start) with temporary changes layered
    /// over the config set for this run only (never stored).
    pub fn runner_start_with(
        &self,
        app_id: i64,
        kind: &str,
        config_set_id: i64,
        overrides: Option<t::RunOverrides>,
    ) -> Result<t::StatusEvent> {
        check_config_kind(kind)?;
        self.runner
            .start_with(app_id, kind, "", "", config_set_id, overrides)
    }

    pub fn runner_stop(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner.stop(app_id)
    }

    pub fn runner_reload(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.db.with(|q| q.get_app_t(app_id))?;
        self.runner.reload(app_id)
    }

    /// The GUI's reload: re-runs the session's own configuration.
    pub fn runner_reload_active(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.runner.reload_active(app_id)
    }

    /// Starts the app's commands inside a git worktree: `app_dir` is the app's
    /// folder in the worktree whose root is `worktree`, and `config_set_id` one
    /// of the app's sets (0: its active set). The daemon only checks that the
    /// folder exists.
    pub fn runner_start_in(
        &self,
        app_id: i64,
        kind: &str,
        app_dir: &str,
        worktree: &str,
        config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        check_config_kind(kind)?;
        self.db.with(|q| q.get_app_t(app_id))?;
        if !std::fs::metadata(app_dir)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            return Err(Error::failed(format!("folder not found: {app_dir}")));
        }
        self.runner
            .start_in(app_id, kind, app_dir, worktree, config_set_id)
    }

    // ---- workspace-wide start and stop (workspacerun.go) -------------------

    fn workspace_apps(&self, workspace_id: i64) -> Result<Vec<t::App>> {
        self.db
            .with(|q| {
                q.get_workspace_t(workspace_id)?;
                q.list_apps_by_workspace_t(workspace_id)
            })
            .map_err(Into::into)
    }

    /// Starts the dev run of every app of a workspace. It only fans out to the
    /// per-app sessions: an app that already has a session going is skipped,
    /// one in `exclude_app_ids` or marked "exclude from Start all" is reported
    /// as excluded, and a failing app is reported without stopping the others.
    /// Sequential starts the apps one after another; otherwise concurrently.
    pub fn runner_start_workspace(
        &self,
        workspace_id: i64,
        exclude_app_ids: &[i64],
        sequential: bool,
    ) -> Result<t::WorkspaceRunResult> {
        self.runner_start_workspace_with(workspace_id, exclude_app_ids, sequential, &HashMap::new())
    }

    /// [`runner_start_workspace`](Self::runner_start_workspace) where some
    /// apps run with temporary changes (by app id).
    pub fn runner_start_workspace_with(
        &self,
        workspace_id: i64,
        exclude_app_ids: &[i64],
        sequential: bool,
        overrides: &HashMap<i64, t::RunOverrides>,
    ) -> Result<t::WorkspaceRunResult> {
        let apps = self.workspace_apps(workspace_id)?;
        let skip: HashSet<i64> = exclude_app_ids.iter().copied().collect();
        let mut results: Vec<t::WorkspaceRunAppResult> = apps
            .iter()
            .map(|a| t::WorkspaceRunAppResult {
                app_id: a.id,
                name: a.name.clone(),
                ..Default::default()
            })
            .collect();
        let mut to_start: Vec<usize> = Vec::new();
        for (i, app) in apps.iter().enumerate() {
            if skip.contains(&app.id) {
                results[i].status = t::WORKSPACE_RUN_EXCLUDED.into();
                results[i].message = "Excluded for this start".into();
            } else if app.exclude_from_start_all {
                results[i].status = t::WORKSPACE_RUN_EXCLUDED.into();
                results[i].message = "Excluded from Start all".into();
            } else if self.runner.get_status(app.id).running {
                results[i].status = t::WORKSPACE_RUN_SKIPPED.into();
                results[i].message = "Already running".into();
            } else {
                to_start.push(i);
            }
        }
        let outcomes: Vec<(usize, Result<()>)> = if sequential {
            to_start
                .iter()
                .map(|&i| {
                    let id = apps[i].id;
                    (i, self.start_workspace_app(id, overrides.get(&id).cloned()))
                })
                .collect()
        } else {
            std::thread::scope(|s| {
                let handles: Vec<_> = to_start
                    .iter()
                    .map(|&i| {
                        let id = apps[i].id;
                        let o = overrides.get(&id).cloned();
                        (i, s.spawn(move || self.start_workspace_app(id, o)))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|(i, h)| {
                        (
                            i,
                            h.join()
                                .unwrap_or_else(|_| Err(Error::failed("start panicked"))),
                        )
                    })
                    .collect()
            })
        };
        for (i, r) in outcomes {
            match r {
                Ok(()) => results[i].status = t::WORKSPACE_RUN_STARTED.into(),
                Err(e) => {
                    results[i].status = t::WORKSPACE_RUN_ERROR.into();
                    results[i].message = e.message;
                }
            }
        }
        Ok(t::WorkspaceRunResult {
            workspace_id,
            results,
        })
    }

    /// Picks the configuration "Start all" runs for an app: a populated `dev`,
    /// then a readiness-enabled one, then the first with commands.
    fn start_workspace_app(&self, id: i64, overrides: Option<t::RunOverrides>) -> Result<()> {
        let configs = self.run_config_list(id, 0);
        let mut kind = String::new();
        if let Ok(configs) = &configs {
            for c in configs {
                if !c.commands.is_empty() && kind.is_empty() {
                    kind = c.kind.clone();
                }
            }
            for c in configs {
                if !c.commands.is_empty() && c.detect_ready {
                    kind = c.kind.clone();
                    break;
                }
            }
            for c in configs {
                if !c.commands.is_empty() && c.kind == t::KIND_DEV {
                    kind = c.kind.clone();
                    break;
                }
            }
        }
        configs?;
        if kind.is_empty() {
            return Err(Error::failed("No run configuration has commands"));
        }
        self.runner_start_with(id, &kind, 0, overrides)?;
        Ok(())
    }

    /// Stops every app of a workspace that has a session going. Apps without
    /// one are skipped; apps in `exclude_app_ids` are left as they are. The
    /// persisted "exclude from Start all" flag does not apply.
    pub fn runner_stop_workspace(
        &self,
        workspace_id: i64,
        exclude_app_ids: &[i64],
    ) -> Result<t::WorkspaceRunResult> {
        let apps = self.workspace_apps(workspace_id)?;
        let skip: HashSet<i64> = exclude_app_ids.iter().copied().collect();
        let mut results = Vec::with_capacity(apps.len());
        for app in &apps {
            let mut r = t::WorkspaceRunAppResult {
                app_id: app.id,
                name: app.name.clone(),
                ..Default::default()
            };
            if skip.contains(&app.id) {
                r.status = t::WORKSPACE_RUN_EXCLUDED.into();
                r.message = "Excluded for this stop".into();
            } else if !self.runner.get_status(app.id).running {
                r.status = t::WORKSPACE_RUN_SKIPPED.into();
                r.message = "Not running".into();
            } else {
                match self.runner_stop(app.id) {
                    Ok(_) => r.status = t::WORKSPACE_RUN_STOPPED.into(),
                    Err(e) => {
                        r.status = t::WORKSPACE_RUN_ERROR.into();
                        r.message = e.message;
                    }
                }
            }
            results.push(r);
        }
        Ok(t::WorkspaceRunResult {
            workspace_id,
            results,
        })
    }

    // ---- templates.render (templaterender.go) ------------------------------

    /// Renders content with the env vars of config set `set_id`, so an editor
    /// can preview what applying a template would write.
    pub fn templates_render(&self, set_id: i64, content: &str) -> Result<t::TemplateRenderResult> {
        let env = self.db.with(|q| {
            q.get_config_set_t(set_id)?;
            q.env_to_record(set_id)
        })?;
        let out = wm_services::render_template(content, &env)
            .map_err(|e| Error::failed(format!("failed to render template: {}", e.message)))?;
        Ok(t::TemplateRenderResult { content: out })
    }

    // ---- env provider run/stop (envprovider.go) ----------------------------

    /// Stops the dynamic script that is running, if any.
    pub fn env_provider_stop(&self) -> Result<t::OkResult> {
        Ok(t::OkResult {
            ok: self.runner.providers().stop(),
        })
    }

    pub fn env_provider_run(&self, shared: bool, id: i64) -> Result<t::OkResult> {
        self.env_provider_get(shared, id)?;
        self.runner.providers().run(shared, id)?;
        let values = self.runner.providers().values(shared, id);
        self.sync_provider_vars(shared, id, &values)?;
        Ok(ok())
    }

    // ---- blueprints (misc.go) ----------------------------------------------

    /// Runs a blueprint to completion (logs stream on `blueprintEvent`) and
    /// returns the created app.
    pub fn blueprints_create_app(
        &self,
        body: t::BlueprintRunInput,
    ) -> Result<t::BlueprintRunResult> {
        let res = self.blueprints.run(&body)?;
        self.changed("app", &[res.app.id]);
        Ok(res)
    }

    /// Answers a run that paused on a failed command: "skip" or "abort".
    pub fn blueprints_resolve(&self, run_id: &str, action: &str) -> t::OkResult {
        self.blueprints.resolve(run_id, action);
        ok()
    }

    pub fn blueprints_send_input(&self, run_id: &str, data: &str) -> Result<t::OkResult> {
        self.blueprints.write(run_id, data)?;
        Ok(ok())
    }

    pub fn blueprints_resize(&self, run_id: &str, cols: i32, rows: i32) -> t::OkResult {
        self.blueprints.resize(run_id, cols, rows);
        ok()
    }

    pub fn blueprints_cancel(&self, run_id: &str) -> t::OkResult {
        self.blueprints.cancel(run_id);
        ok()
    }
}
