//! `wm_get`: every read, by `query`. Nothing here writes.

use serde_json::{Map, Value, json};
use wm_api::{Error, errf, methods as m};

use super::{
    Output, Tool, app, blueprint, config, diagnostics, env, envscript, file, notes, out, overview,
    ports, run, runplan, shared, template, wait,
};
use crate::daemon::*;

/// One `query` of `wm_get`.
pub(crate) struct Query {
    pub name: &'static str,
    pub help: &'static str,
    /// The daemon methods it calls (the coverage test reads them).
    pub methods: &'static [&'static str],
}

const fn q(name: &'static str, help: &'static str, methods: &'static [&'static str]) -> Query {
    Query {
        name,
        help,
        methods,
    }
}

pub(crate) const QUERIES: &[Query] = &[
    q(
        "overview",
        "workspaces, their apps and what runs (workspace?); start here",
        &[m::WORKSPACES_LIST, m::APPS_LIST, m::RUNNER_WORKSPACE_STATUS],
    ),
    q("workspaces", "all workspaces", &[m::WORKSPACES_LIST]),
    q("apps", "apps (workspace?)", &[m::APPS_LIST]),
    q(
        "app",
        "an app with its config sets, active set detail and status (app)",
        &[
            m::APPS_GET,
            m::CONFIG_SETS_LIST,
            m::CONFIG_SETS_DETAIL,
            m::RUNNER_STATUS,
        ],
    ),
    q(
        "effective",
        "what a run starts from: a set's variables (own and linked shared, with option labels and the selection), run configurations and env scripts (app, set?)",
        &[
            m::CONFIG_SETS_LIST,
            m::ENV_VARS_LIST,
            m::RUN_CONFIG_LIST,
            m::ENV_PROVIDER_GET,
        ],
    ),
    q(
        "sets",
        "the app's config sets (app)",
        &[m::CONFIG_SETS_LIST],
    ),
    q(
        "set",
        "a config set in detail (app, set?)",
        &[m::CONFIG_SETS_DETAIL],
    ),
    q(
        "compare",
        "differences between two config sets (app, set (default active), with)",
        &[m::CONFIG_SETS_COMPARE],
    ),
    q("vars", "a set's variables (app, set?)", &[m::ENV_VARS_LIST]),
    q(
        "shared",
        "the workspace's shared sets, or one with its variables and links (workspace?, shared?)",
        &[m::SHARED_SETS_LIST, m::SHARED_SETS_GET],
    ),
    q(
        "envScript",
        "a dynamic environment script (app + set?, or shared)",
        &[m::ENV_PROVIDER_GET],
    ),
    q(
        "runConfigs",
        "run configurations, or one (app, set?, kind?)",
        &[m::RUN_CONFIG_LIST, m::RUN_CONFIG_GET],
    ),
    q(
        "scripts",
        "package.json scripts and the package manager (app)",
        &[m::PACKAGE_SCRIPTS_LIST],
    ),
    q(
        "templates",
        "file templates (app, set?)",
        &[m::TEMPLATES_LIST],
    ),
    q("notes", "app notes (app)", &[m::NOTES_LIST]),
    q("noteImage", "a note's image (app, id)", &[m::NOTES_IMAGE]),
    q(
        "logo",
        "a workspace logo (workspace)",
        &[m::WORKSPACES_LOGO],
    ),
    q("status", "runner status (app)", &[m::RUNNER_STATUS]),
    q(
        "workspaceStatus",
        "runner status of every app (workspace?)",
        &[m::RUNNER_WORKSPACE_STATUS],
    ),
    q(
        "logs",
        "recent terminal output (app, commandId?, tail? bytes)",
        &[m::RUNNER_STATUS, m::RUNNER_OUTPUT],
    ),
    q(
        "diagnostics",
        "detected errors and warnings of the latest run (app, sessionId?, commandId?, severity?, cursor?, limit?, id?)",
        &[m::RUNNER_DIAGNOSTICS],
    ),
    q(
        "wait",
        "wait for ready URLs or exit (app, sessionId?, until? ready|exit, readiness? all|any, commandIds?, timeoutSeconds? max 60)",
        &[m::SUBSCRIBE, m::RUNNER_STATUS],
    ),
    q("ports", "listening ports (port?)", &[m::PORTS_LIST]),
    q(
        "file",
        "a file inside the app's folder (app, path)",
        &[m::FS_READ_APP_FILE],
    ),
    q(
        "blueprints",
        "blueprints, or one (blueprint?)",
        &[m::BLUEPRINTS_LIST],
    ),
    q(
        "readyUrls",
        "ready-URL patterns",
        &[m::READY_URL_PATTERNS_LIST],
    ),
    q(
        "editors",
        "editors an app can be opened in",
        &[m::APPS_EDITORS],
    ),
];

pub fn tool() -> Tool {
    let queries: Vec<String> = QUERIES
        .iter()
        .map(|q| format!("{}: {}", q.name, q.help))
        .collect();
    Tool {
        name: "wm_get",
        description: format!(
            "Read anything from workspace-manager; never changes anything. Apps, workspaces and sets accept an id or a name (omit app or workspace when there is only one). Private values are blank. Queries — {}",
            queries.join("; ")
        ),
        schema: json!({
            "type": "object",
            "description": "A read",
            "properties": {
                "query": {"type": "string", "enum": QUERIES.iter().map(|q| q.name).collect::<Vec<_>>()},
                "workspace": {"type": "string"},
                "app": {"type": "string"},
                "set": {"type": "string", "description": "config set id or name; omit for the active one"},
                "with": {"type": "string", "description": "the other config set (compare)"},
                "shared": {"type": "string", "description": "shared set id or name"},
                "kind": {"type": "string", "description": "run configuration key (runConfigs)"},
                "blueprint": {"type": "string"},
                "path": {"type": "string", "description": "file relative to the app folder (file)"},
                "id": {"type": "number"},
                "port": {"type": "number"},
                "commandId": {"type": "number"},
                "tail": {"type": "number"},
                "sessionId": {"type": "string"},
            },
            "required": ["query"],
        }),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
        annotations: Some(json!({"readOnlyHint": true})),
    }
}

fn with_action(mut a: Args, action: &str) -> Args {
    a.insert("action".into(), json!(action));
    a
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let l = link.clone();
    let a = args.clone();
    match arg_str(&args, "query") {
        "overview" => overview::handle(l, a).await,
        "workspaces" => out(Value::Array(all_workspaces(&link).await?)),
        "apps" => app::handle(l, with_action(a, "list")).await,
        "app" => app::handle(l, with_action(a, "get")).await,
        "effective" => out(runplan::effective(&link, &args).await?),
        "sets" => config::handle(l, with_action(a, "list")).await,
        "set" => config::handle(l, with_action(a, "detail")).await,
        "compare" => {
            let app = resolve_app(&link, arg_str(&args, "app")).await?;
            let left = resolve_config_set(&link, &app, arg_str(&args, "set")).await?;
            let right =
                resolve_config_set(&link, &app, need(&args, "with", "the other config set")?)
                    .await?;
            out(link
                .call(
                    m::CONFIG_SETS_COMPARE,
                    json!({"leftID": left.id, "rightID": right.id}),
                )
                .await?)
        }
        "vars" => env::handle(l, with_action(a, "list")).await,
        "shared" => {
            let action = if arg_str(&args, "shared").is_empty() {
                "list"
            } else {
                "get"
            };
            shared::handle(l, with_action(a, action)).await
        }
        "envScript" => envscript::handle(l, with_action(a, "get")).await,
        "runConfigs" => {
            let action = if arg_str(&args, "kind").is_empty() {
                "list_commands"
            } else {
                "get_commands"
            };
            config::handle(l, with_action(a, action)).await
        }
        "scripts" => config::handle(l, with_action(a, "scripts")).await,
        "templates" => template::handle(l, with_action(a, "list")).await,
        "notes" => notes::handle(l, with_action(a, "list")).await,
        "noteImage" => notes::handle(l, with_action(a, "image")).await,
        "logo" => {
            let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
            out(link.call(m::WORKSPACES_LOGO, json!({"id": ws.id})).await?)
        }
        "status" => run::handle(l, with_action(a, "status")).await,
        "workspaceStatus" => {
            let ws = resolve_workspace(&link, arg_str(&args, "workspace")).await?;
            out(link
                .call(m::RUNNER_WORKSPACE_STATUS, json!({"workspaceID": ws.id}))
                .await?)
        }
        "logs" => run::handle(l, with_action(a, "logs")).await,
        "diagnostics" => {
            let mut a = a;
            a.remove("query");
            diagnostics::handle(l, a).await
        }
        "wait" => {
            let mut a: Map<String, Value> = a;
            a.remove("query");
            wait::handle(l, a).await
        }
        "ports" => ports::handle(l, with_action(a, "list")).await,
        "file" => file::handle(l, a).await,
        "blueprints" => {
            let action = if arg_str(&args, "blueprint").is_empty() {
                "list"
            } else {
                "show"
            };
            blueprint::handle(l, with_action(a, action)).await
        }
        "readyUrls" => out(link.call(m::READY_URL_PATTERNS_LIST, Value::Null).await?),
        "editors" => out(link.call(m::APPS_EDITORS, json!({})).await?),
        "" => Err(Error::failed("pass \"query\"")),
        other => Err(errf!(
            Invalid,
            "unknown query {other:?}; queries: {}",
            QUERIES
                .iter()
                .map(|q| q.name)
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}
