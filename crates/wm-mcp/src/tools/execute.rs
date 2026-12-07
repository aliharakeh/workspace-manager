//! `wm_execute`: every change and every run, as one JSON document of ordered
//! steps. All steps are checked first (names, labels, private and shared
//! rules): when one fails nothing is written. Near misses are proposed to
//! the user and need a confirmation token. Steps then run in order and stop
//! at the first error, reporting what already ran.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use wm_api::{Error, errf, methods as m};

use super::runplan::{self, Check, RunPlan, Snapshot, StartAllPlan};
use super::shared::resolve_shared_set;
use super::{
    Output, Tool, app, blueprint, config, env, envscript, notes, ports, pretty, run, shared,
    template, workspace,
};
use crate::daemon::*;

const APP: u8 = 1;
const SET: u8 = 2;
const WS: u8 = 4;
const SHARED: u8 = 8;

/// One `op` of `wm_execute`.
pub(crate) struct Op {
    pub name: &'static str,
    /// Its fields, for the tool description.
    pub help: &'static str,
    pub required: &'static [&'static str],
    /// The daemon methods it calls (the coverage test reads them).
    pub methods: &'static [&'static str],
    /// The references the check resolves.
    refs: u8,
}

const fn op(
    name: &'static str,
    help: &'static str,
    required: &'static [&'static str],
    methods: &'static [&'static str],
    refs: u8,
) -> Op {
    Op {
        name,
        help,
        required,
        methods,
        refs,
    }
}

pub(crate) const OPS: &[Op] = &[
    op(
        "workspace.create",
        "name, color?, logo? (image file) or logoData? (base64)",
        &["name"],
        &[m::WORKSPACES_CREATE],
        0,
    ),
    op(
        "workspace.update",
        "workspace, name?, color? (\"\" clears), logo?/logoData? (\"\" removes)",
        &[],
        &[m::WORKSPACES_UPDATE],
        WS,
    ),
    op(
        "workspace.delete",
        "workspace",
        &[],
        &[m::WORKSPACES_DELETE],
        WS,
    ),
    op(
        "workspace.reorder",
        "ids (workspace names or ids, in order)",
        &["ids"],
        &[m::WORKSPACES_REORDER],
        0,
    ),
    op(
        "workspace.pin",
        "workspace, pinned? (default true)",
        &[],
        &[m::WORKSPACES_SET_PINNED],
        WS,
    ),
    op(
        "workspace.export",
        "workspace, file (bundle to write), secrets? (exclude|placeholder)",
        &["file"],
        &[m::WORKSPACES_EXPORT],
        WS,
    ),
    op(
        "workspace.import",
        "file (bundle), name?, baseFolder?, folders? ({appKey: folder}), preview?",
        &["file"],
        &[m::WORKSPACES_IMPORT],
        0,
    ),
    op(
        "app.create",
        "name, path, workspace?",
        &["name", "path"],
        &[m::APPS_CREATE],
        WS,
    ),
    op(
        "app.update",
        "app, name?, path?, excludeFromStartAll?",
        &[],
        &[m::APPS_UPDATE],
        APP,
    ),
    op("app.delete", "app", &[], &[m::APPS_DELETE], APP),
    op(
        "app.reorder",
        "ids (app names or ids, in order), workspace?",
        &["ids"],
        &[m::APPS_REORDER],
        WS,
    ),
    op("app.openFolder", "app", &[], &[m::APPS_OPEN_FOLDER], APP),
    op(
        "app.openInEditor",
        "app, editor (id from wm_get editors)",
        &["editor"],
        &[m::APPS_OPEN_IN_EDITOR],
        APP,
    ),
    op(
        "set.create",
        "app, name, from? (copy from this set), parts? (\"env,templates,run_configs\" or {env, templates, run_configs: true|false|[keys]}), noActivate?",
        &["name"],
        &[m::CONFIG_SETS_CREATE],
        APP,
    ),
    op(
        "set.rename",
        "app, set, name",
        &["set", "name"],
        &[m::CONFIG_SETS_UPDATE],
        APP | SET,
    ),
    op(
        "set.activate",
        "app, set",
        &["set"],
        &[m::CONFIG_SETS_ACTIVATE],
        APP | SET,
    ),
    op(
        "set.copy",
        "app, set (target), from, parts?",
        &["set", "from"],
        &[m::CONFIG_SETS_COPY_FROM],
        APP | SET,
    ),
    op(
        "set.delete",
        "app, set",
        &["set"],
        &[m::CONFIG_SETS_DELETE],
        APP | SET,
    ),
    op(
        "runConfig.save",
        "app, set?, kind (stable key), name?, mode? (sequential|parallel), detect_ready?, commands? ([{command|script, label?}]; script = a package.json script)",
        &["kind"],
        &[m::RUN_CONFIG_SAVE, m::PACKAGE_SCRIPTS_LIST],
        APP | SET,
    ),
    op(
        "runConfig.delete",
        "app, set?, kind",
        &["kind"],
        &[m::RUN_CONFIG_DELETE],
        APP | SET,
    ),
    op(
        "env.set",
        "app, set?, key, value?, options? ([{label, value}]; [] = plain), selected?, private?",
        &["key"],
        &[m::ENV_VARS_LIST, m::ENV_VARS_CREATE, m::ENV_VARS_UPDATE],
        APP | SET,
    ),
    op(
        "env.select",
        "app, set?, values ({KEY: option label}); saves the selection of choice variables",
        &["values"],
        &[m::ENV_VARS_UPDATE],
        APP | SET,
    ),
    op(
        "env.delete",
        "app, set?, key",
        &["key"],
        &[m::ENV_VARS_DELETE],
        APP | SET,
    ),
    op(
        "env.import",
        "app, set?, file (.env or YAML)",
        &["file"],
        &[m::ENV_VARS_IMPORT],
        APP | SET,
    ),
    op(
        "shared.createSet",
        "workspace?, name",
        &["name"],
        &[m::SHARED_SETS_CREATE],
        WS,
    ),
    op(
        "shared.renameSet",
        "shared, name",
        &["shared", "name"],
        &[m::SHARED_SETS_RENAME],
        SHARED,
    ),
    op(
        "shared.deleteSet",
        "shared",
        &["shared"],
        &[m::SHARED_SETS_DELETE],
        SHARED,
    ),
    op(
        "shared.set",
        "shared, key, value?, options?, selected?, private? (changes every linked app)",
        &["shared", "key"],
        &[
            m::SHARED_SETS_GET,
            m::SHARED_VARS_CREATE,
            m::SHARED_VARS_UPDATE,
        ],
        SHARED,
    ),
    op(
        "shared.select",
        "shared, values ({KEY: option label}) (changes every linked app)",
        &["shared", "values"],
        &[m::SHARED_VARS_UPDATE],
        SHARED,
    ),
    op(
        "shared.delete",
        "shared, key",
        &["shared", "key"],
        &[m::SHARED_VARS_DELETE],
        SHARED,
    ),
    op(
        "shared.link",
        "app, set?, shared, replace?",
        &["shared"],
        &[m::CONFIG_SETS_LINK_SHARED],
        APP | SET | SHARED,
    ),
    op(
        "shared.unlink",
        "app, set?, keep?",
        &[],
        &[m::CONFIG_SETS_UNLINK_SHARED],
        APP | SET,
    ),
    op(
        "shared.refresh",
        "(re-checks every link)",
        &[],
        &[m::SHARED_LINKS_REFRESH],
        0,
    ),
    op(
        "envScript.set",
        "app + set?, or shared (+ workspace?); command?, directory?, timeout?",
        &[],
        &[m::ENV_PROVIDER_GET, m::ENV_PROVIDER_SAVE],
        0,
    ),
    op(
        "envScript.clear",
        "app + set?, or shared",
        &[],
        &[m::ENV_PROVIDER_SAVE],
        0,
    ),
    op(
        "envScript.run",
        "app + set?, or shared (run the shared script first)",
        &[],
        &[m::ENV_PROVIDER_RUN],
        0,
    ),
    op(
        "envScript.stop",
        "(stops the running script)",
        &[],
        &[m::ENV_PROVIDER_STOP],
        0,
    ),
    op(
        "template.set",
        "app, set?, file, content?, private? (adds or edits)",
        &["file"],
        &[m::TEMPLATES_LIST, m::TEMPLATES_CREATE, m::TEMPLATES_UPDATE],
        APP | SET,
    ),
    op(
        "template.delete",
        "app, set?, file",
        &["file"],
        &[m::TEMPLATES_DELETE],
        APP | SET,
    ),
    op(
        "note.save",
        "app, id? (omit to create), title, content?, items? ([{text, done}]), image_data?",
        &["title"],
        &[m::NOTES_SAVE],
        APP,
    ),
    op("note.delete", "app, id", &["id"], &[m::NOTES_DELETE], APP),
    op(
        "readyUrl.create",
        "label, pattern (regex), flags?",
        &["label", "pattern"],
        &[m::READY_URL_PATTERNS_CREATE],
        0,
    ),
    op(
        "readyUrl.update",
        "id, label?, pattern?, flags?",
        &["id"],
        &[m::READY_URL_PATTERNS_UPDATE],
        0,
    ),
    op(
        "readyUrl.delete",
        "id",
        &["id"],
        &[m::READY_URL_PATTERNS_DELETE],
        0,
    ),
    op(
        "blueprint.create",
        "name, description?, sampleName?, createFolder?, commands",
        &["name"],
        &[m::BLUEPRINTS_CREATE],
        0,
    ),
    op(
        "blueprint.update",
        "blueprint, name?, description?, sampleName?, createFolder?, commands?",
        &["blueprint"],
        &[m::BLUEPRINTS_UPDATE],
        0,
    ),
    op(
        "blueprint.delete",
        "blueprint",
        &["blueprint"],
        &[m::BLUEPRINTS_DELETE],
        0,
    ),
    op(
        "blueprint.createApp",
        "blueprint, name, parent, folder?, workspace?",
        &["blueprint", "name", "parent"],
        &[m::BLUEPRINTS_CREATE_APP],
        WS,
    ),
    op(
        "blueprint.sendInput",
        "runID, data",
        &["runID", "data"],
        &[m::BLUEPRINTS_SEND_INPUT],
        0,
    ),
    op(
        "blueprint.resolve",
        "runID, decision (skip|abort)",
        &["runID", "decision"],
        &[m::BLUEPRINTS_RESOLVE],
        0,
    ),
    op(
        "blueprint.cancel",
        "runID",
        &["runID"],
        &[m::BLUEPRINTS_CANCEL],
        0,
    ),
    op("port.kill", "pid", &["pid"], &[m::PORTS_KILL], 0),
    op(
        "run.start",
        "see run",
        &[],
        &[
            m::RUNNER_START,
            m::RUNNER_STOP,
            m::RUN_CONFIG_LIST,
            m::CONFIG_SETS_LIST,
            m::ENV_VARS_LIST,
            m::ENV_VARS_UPDATE,
            m::ENV_VARS_CREATE,
            m::CONFIG_SETS_CREATE,
            m::CONFIG_SETS_LINK_SHARED,
            m::SHARED_VARS_UPDATE,
            m::PACKAGE_SCRIPTS_LIST,
            m::SUBSCRIBE,
            m::RUNNER_STATUS,
        ],
        APP,
    ),
    op("run.stop", "app", &[], &[m::RUNNER_STOP], APP),
    op(
        "run.reload",
        "app (keeps the set and temporary changes)",
        &[],
        &[m::RUNNER_RELOAD],
        APP,
    ),
    op(
        "run.startAll",
        "workspace?, exclude? ([apps]), sequential?, env? ({app: {KEY: change}}, temporary, on each active set)",
        &[],
        &[m::RUNNER_START_WORKSPACE],
        WS,
    ),
    op(
        "run.stopAll",
        "workspace?, exclude?",
        &[],
        &[m::RUNNER_STOP_WORKSPACE],
        WS,
    ),
];

fn find_op(name: &str) -> Option<&'static Op> {
    OPS.iter().find(|o| o.name == name)
}

pub fn tool() -> Tool {
    let ops: Vec<String> = OPS
        .iter()
        .filter(|o| o.name != "run.start")
        .map(|o| format!("{}: {}", o.name, o.help))
        .collect();
    let description = format!(
        concat!(
            "Change anything and run apps, as one JSON document. ",
            "`run` (or a step {{\"op\": \"run.start\", ...}}) runs an app from a base config set (`base`, else the active set) with temporary changes that are never stored: ",
            "`env` maps a variable to a string (a choice's option label, else the value), {{\"value\"}} or {{\"selected\"}}, with add: true for a variable the set lacks; linked shared variables can be changed for the run too. ",
            "`commands` ([{{command|script, label}}]) and `mode` replace the configuration's commands for this run. `kind` picks the run configuration (default: dev, else the first with commands). ",
            "`persist`: \"update\" saves the changes into the base set, {{\"newSet\": name, \"activate\": bool}} into a new set copied from it; linked shared variables are saved only with persistShared: true (that changes every linked app). start: false only saves. ",
            "`wait`: true or {{for: ready|exit, timeoutSeconds (max 60)}}. ",
            "Every step is checked before anything is written. When a name or label does not match exactly, the result is status \"needs_confirmation\" with suggestions and a token: ask the user, then call again with the same arguments plus confirm: token (or with the corrected names). ",
            "No match at all is an error listing what exists. Steps then run in order and stop at the first error. dryRun: true only checks and shows the plan. ",
            "workspace, app and set at the top apply to every step that omits them. Read first with wm_get (query: effective). ",
            "Private values are never returned; they can be replaced, not renamed or made public. Other ops — {}"
        ),
        ops.join("; ")
    );
    Tool {
        name: "wm_execute",
        description,
        schema: json!({
            "type": "object",
            "description": "Ordered changes and runs",
            "properties": {
                "workspace": {"type": "string", "description": "default workspace id or name for the steps"},
                "app": {"type": "string", "description": "default app id or name for the steps"},
                "set": {"type": "string", "description": "default config set id or name for the steps (the run's base)"},
                "steps": {
                    "type": "array",
                    "description": "changes, in order",
                    "items": {
                        "type": "object",
                        "properties": {"op": {"type": "string", "enum": OPS.iter().map(|o| o.name).collect::<Vec<_>>()}},
                        "required": ["op"],
                    },
                },
                "run": {
                    "type": "object",
                    "description": "run an app after the steps",
                    "properties": {
                        "app": {"type": "string"},
                        "base": {"type": "string", "description": "config set id or name to start from; omit for the active set"},
                        "kind": {"type": "string", "description": "run configuration key or name"},
                        "env": {"type": "object", "description": "{KEY: \"label or value\" | {value} | {selected} | {value, add: true}}"},
                        "commands": {"type": "array", "items": {"type": "object", "properties": {"command": {"type": "string"}, "script": {"type": "string"}, "label": {"type": "string"}}}},
                        "mode": {"type": "string", "enum": ["sequential", "parallel"]},
                        "persist": {"description": "\"update\" or {\"newSet\": name, \"activate\": bool}"},
                        "persistShared": {"type": "boolean"},
                        "start": {"type": "boolean", "description": "false: only save (needs persist)"},
                        "wait": {"description": "true or {for: ready|exit, timeoutSeconds, readiness: all|any, commandIds}"},
                    },
                },
                "dryRun": {"type": "boolean", "description": "check and show the plan; write nothing"},
                "confirm": {"type": "string", "description": "the token of a needs_confirmation result, with the same arguments"},
            },
        }),
        handler: |link, args| Box::pin(handle(link, args)),
        structured: false,
        annotations: Some(json!({"readOnlyHint": false, "destructiveHint": true})),
    }
}

// ---- confirmation tokens ---------------------------------------------------

const TOKEN_TTL: Duration = Duration::from_secs(600);

static TOKENS: Mutex<Option<HashMap<String, (u64, Instant)>>> = Mutex::new(None);

/// The request a token confirms: every argument but `confirm` and `dryRun`.
fn fingerprint(args: &Args) -> u64 {
    let mut a = args.clone();
    a.remove("confirm");
    a.remove("dryRun");
    let text = sorted(Value::Object(a)).to_string();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn issue_token(fp: u64) -> String {
    let token = format!(
        "{:016x}",
        std::collections::hash_map::RandomState::new().hash_one(fp)
    );
    let mut g = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    map.retain(|_, (_, at)| at.elapsed() < TOKEN_TTL);
    map.insert(token.clone(), (fp, Instant::now()));
    token
}

fn check_token(token: &str, fp: u64) -> Res<()> {
    let g = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    match g.as_ref().and_then(|m| m.get(token)) {
        Some((f, at)) if *f == fp && at.elapsed() < TOKEN_TTL => Ok(()),
        Some((f, _)) if *f != fp => Err(errf!(
            Invalid,
            "this confirmation token was issued for different arguments: call again without confirm"
        )),
        _ => Err(errf!(
            Invalid,
            "unknown or expired confirmation token: call again without confirm"
        )),
    }
}

fn consume_token(token: &str) {
    let mut g = TOKENS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(m) = g.as_mut() {
        m.remove(token);
    }
}

// ---- checking --------------------------------------------------------------

/// Names created by earlier steps of the same call: references to them are
/// resolved when the step runs instead.
#[derive(Default)]
struct Created {
    workspaces: Vec<String>,
    apps: Vec<String>,
    sets: Vec<String>,
    shared: Vec<String>,
}

fn has(list: &[String], name: &str) -> bool {
    !name.is_empty() && list.iter().any(|n| equal_fold(n, name))
}

enum Prepared {
    Plain(&'static Op, Args),
    Run(Box<RunPlan>),
    StartAll(StartAllPlan),
    /// A step on something created earlier in the call: checked when it runs.
    Deferred(&'static Op, Args),
}

fn set_ref(step: &Args) -> &str {
    ["set", "configSet", "base"]
        .iter()
        .map(|k| arg_str(step, k))
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

/// Checks one step without writing anything.
async fn prepare(
    link: &DaemonLink,
    op: &'static Op,
    mut step: Args,
    created: &Created,
    check: &mut Check,
) -> Res<Prepared> {
    for field in op.required {
        let present = match step.get(*field) {
            None | Some(Value::Null) => false,
            Some(Value::String(s)) => !s.trim().is_empty(),
            Some(_) => true,
        };
        if !present {
            return Err(errf!(Invalid, "missing {field:?} ({})", op.help));
        }
    }
    let refs = match op.name {
        n if n.starts_with("envScript.") && n != "envScript.stop" => {
            if arg_str(&step, "shared").is_empty() {
                APP | SET
            } else {
                SHARED
            }
        }
        _ => op.refs,
    };
    // Something created earlier in this call is resolved when it runs.
    let deferred = (refs & WS != 0 && has(&created.workspaces, arg_str(&step, "workspace")))
        || (refs & (APP | SET | SHARED) != 0 && has(&created.apps, arg_str(&step, "app")))
        || (refs & SET != 0 && has(&created.sets, set_ref(&step)))
        || (refs & SHARED != 0 && has(&created.shared, arg_str(&step, "shared")));
    if deferred {
        return Ok(Prepared::Deferred(op, step));
    }
    let mut app = None;
    if refs & (APP | SET) != 0 || (refs & SHARED != 0 && !arg_str(&step, "app").is_empty()) {
        app = Some(resolve_app(link, arg_str(&step, "app")).await?);
    }
    if refs & SET != 0
        && let Some(app) = &app
        && !set_ref(&step).is_empty()
    {
        resolve_config_set(link, app, set_ref(&step)).await?;
    }
    if refs & WS != 0 && !arg_str(&step, "workspace").is_empty() {
        resolve_workspace(link, arg_str(&step, "workspace")).await?;
    }
    if refs & SHARED != 0 {
        let ws = workspace_id_or_only(link, app.as_ref(), &step).await?;
        resolve_shared_set(link, ws, arg_str(&step, "shared")).await?;
    }
    match op.name {
        "run.start" => Ok(Prepared::Run(Box::new(
            runplan::check_run(link, &step, check).await?,
        ))),
        "run.startAll" => Ok(Prepared::StartAll(
            runplan::check_start_all(link, &step, check).await?,
        )),
        "env.select" => {
            let app = app.unwrap_or(Value::Null);
            let snap = runplan::snapshot(link, &app, set_ref(&step)).await?;
            let values = select_values(&step)?;
            let changes = runplan::match_env(&snap, &values, check)?;
            if let Some(c) = changes.iter().find(|c| {
                c.var
                    .as_ref()
                    .is_some_and(|v| int_of(v, "shared_var_id") != 0)
            }) {
                return Err(errf!(
                    Invalid,
                    "{} is a linked shared variable: select it with shared.select (changes every linked app) or for one run with run.env",
                    c.key
                ));
            }
            step.insert("values".into(), settled_values(&changes));
            Ok(Prepared::Plain(op, step))
        }
        "shared.select" => {
            let ws = workspace_id_or_only(link, app.as_ref(), &step).await?;
            let set = resolve_shared_set(link, ws, arg_str(&step, "shared")).await?;
            let detail = link.call(m::SHARED_SETS_GET, json!({"id": set.id})).await?;
            let snap = Snapshot {
                app: Value::Null,
                set: json!({"id": set.id, "name": set.name}),
                vars: detail.get("vars").map(as_maps).unwrap_or_default(),
            };
            let values = select_values(&step)?;
            let changes = runplan::match_env(&snap, &values, check)?;
            step.insert("values".into(), settled_values(&changes));
            Ok(Prepared::Plain(op, step))
        }
        "runConfig.save" => {
            if let Some(Value::Array(items)) = step.get("commands").cloned() {
                let app = app.unwrap_or(Value::Null);
                let cmds = runplan::expand_commands(link, app_id_of(&app), &items, check).await?;
                step.insert("commands".into(), json!(cmds));
            }
            Ok(Prepared::Plain(op, step))
        }
        _ => Ok(Prepared::Plain(op, step)),
    }
}

/// `values` of a select step, each as a selection.
fn select_values(step: &Args) -> Res<Map<String, Value>> {
    let Some(Value::Object(values)) = step.get("values") else {
        return Err(errf!(
            Invalid,
            "values must be an object: {{KEY: option label}}"
        ));
    };
    let mut out = Map::new();
    for (k, v) in values {
        let label = match v {
            Value::String(s) => s.clone(),
            Value::Object(o) => str_of(&Value::Object(o.clone()), "selected").to_string(),
            other => other.to_string(),
        };
        out.insert(k.clone(), json!({"selected": label}));
    }
    Ok(out)
}

fn settled_values(changes: &[runplan::Change]) -> Value {
    Value::Object(
        changes
            .iter()
            .filter_map(|c| c.selected.as_ref().map(|s| (c.key.clone(), json!(s))))
            .collect(),
    )
}

fn record_created(op: &Op, step: &Args, created: &mut Created) {
    // A new name (created or renamed) only exists once the step ran.
    let name = arg_str(step, "name").to_string();
    if name.is_empty() {
        return;
    }
    match op.name {
        "workspace.create" | "workspace.update" => created.workspaces.push(name),
        "app.create" | "app.update" => created.apps.push(name),
        "set.create" | "set.rename" => created.sets.push(name),
        "shared.createSet" | "shared.renameSet" => created.shared.push(name),
        _ => {}
    }
}

// ---- running ---------------------------------------------------------------

fn with_action(mut a: Args, action: &str) -> Args {
    a.insert("action".into(), json!(action));
    a
}

async fn value_of(f: impl std::future::Future<Output = Res<Output>>) -> Res<Value> {
    f.await.map(|o| o.value)
}

/// Runs one checked step.
async fn dispatch(link: &DaemonLink, op: &Op, a: Args) -> Res<Value> {
    let l = link.clone();
    let (domain, action) = op.name.split_once('.').unwrap_or((op.name, ""));
    match (domain, action) {
        ("workspace", action) => workspace::handle(link, action, &a).await,
        ("readyUrl", action) => workspace::ready_url(link, action, &a).await,
        ("app", "openFolder") | ("app", "openInEditor") => {
            let app = resolve_app(link, arg_str(&a, "app")).await?;
            if action == "openFolder" {
                link.call(m::APPS_OPEN_FOLDER, json!({"id": app_id_of(&app)}))
                    .await
            } else {
                link.call(
                    m::APPS_OPEN_IN_EDITOR,
                    json!({"id": app_id_of(&app), "editor": arg_str(&a, "editor")}),
                )
                .await
            }
        }
        ("app", action) => value_of(app::handle(l, with_action(a, action))).await,
        ("set", "rename") => value_of(config::handle(l, with_action(a, "rename"))).await,
        ("set", action) => value_of(config::handle(l, with_action(a, action))).await,
        ("runConfig", "save") => value_of(config::handle(l, with_action(a, "save_commands"))).await,
        ("runConfig", _) => value_of(config::handle(l, with_action(a, "delete_commands"))).await,
        ("env", "select") | ("shared", "select") => {
            let values = a
                .get("values")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut results = Vec::new();
            for (key, label) in values {
                let mut one = a.clone();
                one.remove("values");
                one.insert("key".into(), json!(key));
                one.insert("selected".into(), label);
                let r = if domain == "env" {
                    value_of(env::handle(l.clone(), with_action(one, "set"))).await?
                } else {
                    value_of(shared::handle(l.clone(), with_action(one, "set"))).await?
                };
                results.push(r);
            }
            Ok(Value::Array(results))
        }
        ("env", action) => value_of(env::handle(l, with_action(a, action))).await,
        ("shared", "refresh") => link.call(m::SHARED_LINKS_REFRESH, json!({})).await,
        ("shared", action) => {
            let action = match action {
                "createSet" => "create_set",
                "renameSet" => "rename_set",
                "deleteSet" => "delete_set",
                other => other,
            };
            value_of(shared::handle(l, with_action(a, action))).await
        }
        ("envScript", action) => value_of(envscript::handle(l, with_action(a, action))).await,
        ("template", "set") => {
            let listed =
                value_of(template::handle(l.clone(), with_action(a.clone(), "list"))).await?;
            let exists = as_maps(&listed)
                .iter()
                .any(|t| equal_fold(str_of(t, "file_path"), arg_str(&a, "file")));
            let action = if exists { "edit" } else { "add" };
            value_of(template::handle(l, with_action(a, action))).await
        }
        ("template", _) => value_of(template::handle(l, with_action(a, "delete"))).await,
        ("note", action) => value_of(notes::handle(l, with_action(a, action))).await,
        ("blueprint", "sendInput") => {
            link.call(
                m::BLUEPRINTS_SEND_INPUT,
                json!({"runID": arg_str(&a, "runID"), "data": arg_str(&a, "data")}),
            )
            .await
        }
        ("blueprint", action) => {
            let action = if action == "createApp" {
                "create_app"
            } else {
                action
            };
            value_of(blueprint::handle(l, with_action(a, action))).await
        }
        ("port", _) => value_of(ports::handle(l, with_action(a, "kill"))).await,
        ("run", "stop") | ("run", "reload") | ("run", "stopAll") => {
            value_of(run::handle(l, with_action(a, action))).await
        }
        _ => Err(Error::failed(format!("unknown op {:?}", op.name))),
    }
}

async fn run_prepared(link: &DaemonLink, p: Prepared) -> Res<Value> {
    match p {
        Prepared::Plain(op, a) => dispatch(link, op, a).await,
        Prepared::Run(plan) => plan.execute(link).await,
        Prepared::StartAll(plan) => plan.execute(link).await,
        Prepared::Deferred(op, a) => {
            let mut check = Check::new(false);
            let p = Box::pin(prepare(link, op, a, &Created::default(), &mut check)).await?;
            if !check.suggestions.is_empty() {
                return Err(errf!(
                    Invalid,
                    "names must match exactly on something created in the same call: {}",
                    Value::Array(check.suggestions)
                ));
            }
            Box::pin(run_prepared(link, p)).await
        }
    }
}

fn describe(p: &Prepared) -> Value {
    match p {
        Prepared::Plain(_, a) | Prepared::Deferred(_, a) => {
            let mut a = a.clone();
            a.remove("op");
            Value::Object(a)
        }
        Prepared::Run(plan) => plan.describe(),
        Prepared::StartAll(plan) => plan.describe(),
    }
}

pub(super) async fn handle(link: DaemonLink, args: Args) -> Res<Output> {
    let mut steps: Vec<Args> = Vec::new();
    match args.get("steps") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::Object(s) => steps.push(s.clone()),
                    _ => return Err(errf!(Invalid, "step {i} is not an object")),
                }
            }
        }
        Some(_) => return Err(errf!(Invalid, "steps must be a list")),
    }
    match args.get("run") {
        None | Some(Value::Null) => {}
        Some(Value::Object(r)) => {
            let mut r = r.clone();
            r.insert("op".into(), json!("run.start"));
            steps.push(r);
        }
        Some(_) => return Err(errf!(Invalid, "run must be an object")),
    }
    if steps.is_empty() {
        return Err(errf!(Invalid, "nothing to do: pass steps and/or run"));
    }
    for s in &mut steps {
        for key in ["workspace", "app", "set"] {
            if !s.contains_key(key)
                && let Some(v) = args.get(key)
            {
                s.insert(key.into(), v.clone());
            }
        }
    }

    let fp = fingerprint(&args);
    let token = arg_opt(&args, "confirm").map(str::to_string);
    if let Some(t) = &token {
        check_token(t, fp)?;
    }
    let mut check = Check::new(token.is_some());
    let mut created = Created::default();
    let mut prepared = Vec::new();
    for (i, step) in steps.into_iter().enumerate() {
        let name = arg_str(&step, "op").to_string();
        let Some(op) = find_op(&name) else {
            return Err(errf!(
                Invalid,
                "step {i}: unknown op {name:?}; ops: {}",
                OPS.iter().map(|o| o.name).collect::<Vec<_>>().join(", ")
            ));
        };
        let p = prepare(&link, op, step.clone(), &created, &mut check)
            .await
            .map_err(|e| {
                Error::new(
                    e.kind,
                    format!("step {i} ({name}): {}; nothing was changed", e.message),
                )
            })?;
        record_created(op, &step, &mut created);
        prepared.push((name, p));
    }

    if !check.suggestions.is_empty() {
        let choices = check
            .suggestions
            .iter()
            .any(|s| s.get("candidates").is_some());
        let mut result = json!({
            "status": "needs_confirmation",
            "suggestions": check.suggestions,
            "message": if choices {
                "Some names match several entries: ask the user which one, then call again with the corrected names. Nothing was changed."
            } else {
                "Some names do not match exactly. Ask the user to confirm the proposed replacements, then call again with the same arguments plus confirm (or with corrected names). Nothing was changed."
            },
        });
        if !choices {
            result["token"] = json!(issue_token(fp));
        }
        if !check.notes.is_empty() {
            result["notes"] = json!(check.notes);
        }
        return Ok(Output::from(result));
    }

    if arg_bool(&args, "dryRun", false) {
        let plan: Vec<Value> = prepared
            .iter()
            .enumerate()
            .map(|(i, (name, p))| json!({"index": i, "op": name, "plan": describe(p)}))
            .collect();
        let mut result = json!({"status": "dry_run", "steps": plan});
        if !check.notes.is_empty() {
            result["notes"] = json!(check.notes);
        }
        return Ok(Output::from(result));
    }

    if let Some(t) = &token {
        consume_token(t);
    }
    let total = prepared.len();
    let mut done = Vec::new();
    for (i, (name, p)) in prepared.into_iter().enumerate() {
        match run_prepared(&link, p).await {
            Ok(result) => done.push(json!({"index": i, "op": name, "ok": true, "result": result})),
            Err(e) => {
                done.push(json!({"index": i, "op": name, "ok": false, "error": e.message}));
                let report = json!({
                    "status": "failed",
                    "failedStep": i,
                    "error": e.message,
                    "steps": done,
                    "skipped": total - i - 1,
                    "message": "Steps before the failed one were applied; later ones did not run.",
                });
                return Err(Error::new(e.kind, pretty(&report)));
            }
        }
    }
    let mut result = json!({"status": "done", "steps": done});
    if !check.notes.is_empty() {
        result["notes"] = json!(check.notes);
    }
    Ok(Output::from(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_bind_to_the_arguments() {
        let a: Args =
            serde_json::from_value(json!({"app": "api", "run": {"env": {"X": "locl"}}})).unwrap();
        let mut b = a.clone();
        b.insert("confirm".into(), json!("t"));
        b.insert("dryRun".into(), json!(true));
        assert_eq!(fingerprint(&a), fingerprint(&b));
        let token = issue_token(fingerprint(&a));
        check_token(&token, fingerprint(&b)).unwrap();
        let mut c = a.clone();
        c.insert("app".into(), json!("web"));
        assert!(check_token(&token, fingerprint(&c)).is_err());
        consume_token(&token);
        assert!(check_token(&token, fingerprint(&a)).is_err());
    }

    #[test]
    fn ops_are_unique_and_named() {
        let mut names: Vec<&str> = OPS.iter().map(|o| o.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), OPS.len());
        assert!(
            OPS.iter()
                .all(|o| o.name.contains('.') && !o.methods.is_empty())
        );
    }
}
