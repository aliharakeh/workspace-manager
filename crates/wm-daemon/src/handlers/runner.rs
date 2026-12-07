//! Runner, workspace run, blueprint runs, env provider run/stop and
//! `templates.render` (port of `handlers/runner.go`, `workspacerun.go`, the
//! blueprint half of `system.go` and the run half of `envprovider.go`).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(AppArgs {
    app_id: i64 = "appID"
});
args!(StartArgs {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    kind: String = "kind",
    overrides: Option<t::RunOverrides> = "overrides"
});
args!(RunArgs {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID"
});
args!(WsArgs {
    workspace_id: i64 = "workspaceID"
});
args!(OutputArgs {
    app_id: i64 = "appID",
    command_id: i64 = "commandID"
});
args!(ResizeArgs {
    app_id: i64 = "appID",
    command_id: i64 = "commandID",
    cols: i32 = "cols",
    rows: i32 = "rows"
});
args!(StartInArgs {
    app_id: i64 = "appID",
    kind: String = "kind",
    dir: String = "dir",
    worktree: String = "worktree",
    config_set_id: i64 = "configSetID"
});
args!(ProviderArgs {
    shared: bool = "shared",
    id: i64 = "id"
});
args!(IdArgs { id: i64 = "id" });
args!(UpdateBpArgs {
    id: i64 = "id",
    body: t::BlueprintInput = "body"
});
args!(ResolveArgs {
    run_id: String = "runID",
    action: String = "action"
});
args!(InputArgs {
    run_id: String = "runID",
    data: String = "data"
});
args!(BpResizeArgs {
    run_id: String = "runID",
    cols: i32 = "cols",
    rows: i32 = "rows"
});
args!(RunIdArgs {
    run_id: String = "runID"
});

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct StartWorkspaceArgs {
    #[serde(rename = "workspaceID")]
    workspace_id: i64,
    #[serde(rename = "excludeAppIds", deserialize_with = "wm_api::null_vec")]
    exclude_app_ids: Vec<i64>,
    sequential: bool,
    /// Temporary changes per app id (JSON object keys are the ids).
    overrides: Option<std::collections::HashMap<i64, t::RunOverrides>>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct StopWorkspaceArgs {
    #[serde(rename = "workspaceID")]
    workspace_id: i64,
    #[serde(rename = "excludeAppIds", deserialize_with = "wm_api::null_vec")]
    exclude_app_ids: Vec<i64>,
}

impl Registry<'_> {
    pub(crate) fn runner(&self) {
        self.sync(m::RUNNER_START, |o, _, a: StartArgs| {
            o.runner_start_with(a.app_id, &a.kind, a.config_set_id, a.overrides)
        });
        self.sync(m::RUNNER_DIAGNOSTICS, |o, _, q: t::DiagnosticsQuery| {
            o.runner_diagnostics(q)
        });
        self.sync(m::RUNNER_STATUS, |o, _, a: AppArgs| {
            Ok(o.runner_status(a.app_id))
        });
        self.sync(m::RUNNER_WORKSPACE_STATUS, |o, _, a: WsArgs| {
            o.runner_workspace_status(a.workspace_id)
        });
        self.sync(m::RUNNER_OUTPUT, |o, _, a: OutputArgs| {
            Ok(o.runner_output(a.app_id, a.command_id))
        });
        self.sync(m::RUNNER_RESIZE, |o, _, a: ResizeArgs| {
            Ok(o.runner_resize(a.app_id, a.command_id, a.cols, a.rows))
        });
        for (method, kind) in [
            (m::RUNNER_RUN, t::KIND_DEV),
            (m::RUNNER_BUILD, t::KIND_BUILD),
            (m::RUNNER_DEV, t::KIND_DEV),
            (m::RUNNER_PROD, t::KIND_PROD),
            (m::RUNNER_SETUP, t::KIND_SETUP),
        ] {
            self.sync(method, move |o, _, a: RunArgs| {
                o.runner_start(a.app_id, kind, a.config_set_id)
            });
        }
        self.sync(m::RUNNER_STOP, |o, _, a: AppArgs| o.runner_stop(a.app_id));
        self.sync(m::RUNNER_RELOAD, |o, ctx, a: AppArgs| {
            if ctx.is_gui() {
                o.runner_reload_active(a.app_id)
            } else {
                o.runner_reload(a.app_id)
            }
        });
        self.sync(m::RUNNER_START_IN, |o, _, a: StartInArgs| {
            o.runner_start_in(a.app_id, &a.kind, &a.dir, &a.worktree, a.config_set_id)
        });

        self.sync(m::RUNNER_START_WORKSPACE, |o, _, a: StartWorkspaceArgs| {
            o.runner_start_workspace_with(
                a.workspace_id,
                &a.exclude_app_ids,
                a.sequential,
                &a.overrides.unwrap_or_default(),
            )
        });
        self.sync(m::RUNNER_STOP_WORKSPACE, |o, _, a: StopWorkspaceArgs| {
            o.runner_stop_workspace(a.workspace_id, &a.exclude_app_ids)
        });

        self.sync(m::TEMPLATES_RENDER, |o, _, a: t::TemplateRenderInput| {
            o.templates_render(a.config_set_id, &a.content)
        });
        self.sync(m::ENV_PROVIDER_RUN, |o, _, a: ProviderArgs| {
            o.env_provider_run(a.shared, a.id)
        });
        self.sync(m::ENV_PROVIDER_STOP, |o, _, _: serde_json::Value| {
            o.env_provider_stop()
        });
    }

    pub(crate) fn blueprints(&self) {
        self.sync(m::BLUEPRINTS_LIST, |o, _, _: serde_json::Value| {
            o.blueprints_list()
        });
        self.sync(m::BLUEPRINTS_CREATE, |o, _, a: t::BlueprintInput| {
            o.blueprints_create(a)
        });
        self.sync(m::BLUEPRINTS_UPDATE, |o, _, a: UpdateBpArgs| {
            o.blueprints_update(a.id, a.body)
        });
        self.sync(m::BLUEPRINTS_DELETE, |o, _, a: IdArgs| {
            o.blueprints_delete(a.id)
        });
        self.sync(m::BLUEPRINTS_CREATE_APP, |o, _, a: t::BlueprintRunInput| {
            o.blueprints_create_app(a)
        });
        self.sync(m::BLUEPRINTS_RESOLVE, |o, _, a: ResolveArgs| {
            Ok(o.blueprints_resolve(&a.run_id, &a.action))
        });
        self.sync(m::BLUEPRINTS_SEND_INPUT, |o, _, a: InputArgs| {
            o.blueprints_send_input(&a.run_id, &a.data)
        });
        self.sync(m::BLUEPRINTS_RESIZE, |o, _, a: BpResizeArgs| {
            Ok(o.blueprints_resize(&a.run_id, a.cols, a.rows))
        });
        self.sync(m::BLUEPRINTS_CANCEL, |o, _, a: RunIdArgs| {
            Ok(o.blueprints_cancel(&a.run_id))
        });
    }
}
