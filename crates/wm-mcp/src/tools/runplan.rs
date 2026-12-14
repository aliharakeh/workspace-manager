//! Running an app from `wm_execute` (`run.start`, `run.startAll`) and the
//! `effective` query of `wm_get`.
//!
//! A run starts from a base config set (the one named, else the active one),
//! takes a copy of its variables (the app's own and the linked shared ones),
//! changes that copy for this run only and starts with it: nothing is stored.
//! `persist` saves the changes to the base set (`"update"`) or to a new set
//! copied from it (`{"newSet": name}`); linked shared variables are only ever
//! written with `persistShared`. Names that do not match exactly are proposed
//! to the user (see [`Check`]) before anything runs.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value, json};
use wm_api::types::{RunCommandInput, RunCommandsOverride, RunOverrides, RunVarOverride};
use wm_api::{Error, errf, methods};

use super::config::copy_parts;
use super::matcher::{Match, best_match};
use super::wait::{ClientConn, WaitOptions, wait_for_run};
use crate::daemon::*;

/// What a check found that the user must settle: proposals to confirm (a
/// single `proposed` each) or choices to make (`candidates`).
#[derive(Default)]
pub(super) struct Check {
    pub suggestions: Vec<Value>,
    pub notes: Vec<String>,
    /// The user confirmed the proposals of this exact call.
    pub confirmed: bool,
}

impl Check {
    pub fn new(confirmed: bool) -> Self {
        Check {
            confirmed,
            ..Default::default()
        }
    }

    /// Settles a [`Match`]: the name to use, or `None` when it was recorded
    /// as a suggestion (or failed with `fail`).
    fn settle(
        &mut self,
        m: Match,
        wanted: &str,
        what: Value,
        fail: impl FnOnce() -> Error,
    ) -> Res<Option<String>> {
        match m {
            Match::Exact(name) => Ok(Some(name)),
            Match::Fixed(name) => {
                self.notes.push(format!(
                    "used {name:?} for {wanted:?} ({})",
                    describe(&what)
                ));
                Ok(Some(name))
            }
            Match::Close(c) if c.len() == 1 && self.confirmed => {
                self.notes.push(format!(
                    "used {:?} for {wanted:?} ({}, confirmed)",
                    c[0],
                    describe(&what)
                ));
                Ok(Some(c[0].clone()))
            }
            Match::Close(c) => {
                let mut s = match what {
                    Value::Object(m) => m,
                    _ => Map::new(),
                };
                s.insert("requested".into(), json!(wanted));
                if c.len() == 1 {
                    s.insert("proposed".into(), json!(c[0]));
                } else {
                    s.insert("candidates".into(), json!(c));
                }
                self.suggestions.push(Value::Object(s));
                // A single proposal is followed through, so later checks
                // (a label on the proposed variable) still run.
                Ok(if c.len() == 1 {
                    Some(c[0].clone())
                } else {
                    None
                })
            }
            Match::None => Err(fail()),
        }
    }
}

fn describe(what: &Value) -> String {
    let field = str_of(what, "field");
    match str_of(what, "key") {
        "" => field.to_string(),
        key => format!("{field} of {key}"),
    }
}

// ---- the copy of a config set ---------------------------------------------

/// A config set and its variables as an agent sees them (private values
/// blank, option labels always).
pub(super) struct Snapshot {
    pub app: Value,
    pub set: Value,
    pub vars: Vec<Value>,
}

impl Snapshot {
    pub fn app_id(&self) -> i64 {
        app_id_of(&self.app)
    }
    pub fn set_id(&self) -> i64 {
        int_of(&self.set, "id")
    }
    fn set_name(&self) -> &str {
        str_of(&self.set, "name")
    }
    fn shared_set_id(&self) -> Option<i64> {
        Some(int_of(&self.set, "shared_set_id")).filter(|id| *id != 0)
    }
    fn var(&self, key: &str) -> Option<&Value> {
        self.vars.iter().find(|v| str_of(v, "key") == key)
    }
    fn keys(&self) -> Vec<&str> {
        self.vars.iter().map(|v| str_of(v, "key")).collect()
    }
}

pub(super) async fn snapshot(link: &DaemonLink, app: &Value, set_ref: &str) -> Res<Snapshot> {
    let found = resolve_config_set(link, app, set_ref).await?;
    let sets = link
        .call(methods::CONFIG_SETS_LIST, json!({"appID": app_id_of(app)}))
        .await?;
    let set = as_maps(&sets)
        .into_iter()
        .find(|s| int_of(s, "id") == found.id)
        .unwrap_or_else(|| json!({"id": found.id, "name": found.name}));
    let vars = link
        .call(
            methods::ENV_VARS_LIST,
            json!({"appID": app_id_of(app), "configSetID": found.id}),
        )
        .await?;
    Ok(Snapshot {
        app: app.clone(),
        set,
        vars: as_maps(&vars),
    })
}

fn is_shared(v: &Value) -> bool {
    int_of(v, "shared_var_id") != 0
}

fn labels(v: &Value) -> Vec<&str> {
    v.get("options")
        .and_then(Value::as_array)
        .map(|o| o.iter().map(|o| str_of(o, "label")).collect())
        .unwrap_or_default()
}

/// The `effective` query: everything a run would start from.
pub(super) async fn effective(link: &DaemonLink, args: &Args) -> Res<Value> {
    let app = resolve_app(link, arg_str(args, "app")).await?;
    let snap = snapshot(link, &app, base_ref(args)).await?;
    let shared_name = str_of(&snap.set, "shared_set_name").to_string();
    let vars: Vec<Value> = snap
        .vars
        .iter()
        .map(|v| {
            let mut e = Map::new();
            e.insert("key".into(), json!(str_of(v, "key")));
            if is_shared(v) {
                e.insert("source".into(), json!("shared"));
                e.insert("sharedSet".into(), json!(shared_name));
            } else {
                e.insert("source".into(), json!("app"));
            }
            let private = v.get("private").and_then(Value::as_bool).unwrap_or(false);
            e.insert("private".into(), json!(private));
            let opts = labels(v);
            if opts.is_empty() {
                e.insert("value".into(), json!(str_of(v, "value")));
            } else {
                e.insert("options".into(), json!(opts));
                e.insert("selected".into(), json!(str_of(v, "selected")));
                if !private {
                    e.insert("value".into(), json!(str_of(v, "value")));
                }
            }
            Value::Object(e)
        })
        .collect();
    let script = |shared: bool, id: i64| async move {
        link.call(
            methods::ENV_PROVIDER_GET,
            json!({"shared": shared, "id": id}),
        )
        .await
        .map(|p| !str_of(&p, "command").is_empty())
        .unwrap_or(false)
    };
    let (configs, app_script, shared_script) = tokio::join!(
        link.call(
            methods::RUN_CONFIG_LIST,
            json!({"appID": snap.app_id(), "configSetID": snap.set_id()}),
        ),
        script(false, snap.set_id()),
        async {
            match snap.shared_set_id() {
                Some(id) => script(true, id).await,
                None => false,
            }
        },
    );
    let configs = configs?;
    let configs: Vec<Value> = as_maps(&configs)
        .iter()
        .map(|c| {
            json!({
                "kind": str_of(c, "kind"),
                "name": str_of(c, "name"),
                "mode": str_of(c, "mode"),
                "detect_ready": c.get("detect_ready").cloned().unwrap_or(json!(false)),
                "commands": c.get("commands").and_then(Value::as_array).map_or(0, Vec::len),
            })
        })
        .collect();
    Ok(json!({
        "app": {"id": snap.app_id(), "name": str_of(&snap.app, "name")},
        "set": {"id": snap.set_id(), "name": snap.set_name(), "sharedSet": snap.set.get("shared_set_name").cloned().unwrap_or(Value::Null)},
        "active": int_of(&snap.app, "active_config_set_id") == snap.set_id(),
        "vars": vars,
        "runConfigs": configs,
        "envScripts": {"app": app_script, "shared": shared_script},
    }))
}

/// The base set of a run: `base`, `set` or `configSet`.
fn base_ref(args: &Args) -> &str {
    ["base", "set", "configSet"]
        .iter()
        .map(|k| arg_str(args, k))
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

// ---- requested changes -----------------------------------------------------

/// One variable changed for the run.
#[derive(Debug, Clone)]
pub(super) struct Change {
    pub key: String,
    /// The variable's row (`None` for a new temporary variable).
    pub var: Option<Value>,
    pub value: Option<String>,
    pub selected: Option<String>,
}

impl Change {
    fn shared(&self) -> bool {
        self.var.as_ref().is_some_and(is_shared)
    }
    fn private(&self) -> bool {
        self.var
            .as_ref()
            .and_then(|v| v.get("private"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
    fn body(&self) -> Value {
        match (&self.selected, &self.value) {
            (Some(s), _) => json!({"selected": s}),
            (None, Some(v)) => json!({"value": v}),
            (None, None) => json!({}),
        }
    }
    fn to_override(&self) -> RunVarOverride {
        RunVarOverride {
            value: self.value.clone(),
            selected: self.selected.clone(),
            add: self.var.is_none(),
        }
    }
    /// For a dry run: what the variable holds and what the run uses.
    fn describe(&self) -> Value {
        let source = match &self.var {
            None => "new",
            Some(v) if is_shared(v) => "shared",
            Some(_) => "app",
        };
        let from = match &self.var {
            None => Value::Null,
            Some(v) if !labels(v).is_empty() => json!({"selected": str_of(v, "selected")}),
            Some(_) if self.private() => json!({"value": "(private)"}),
            Some(v) => json!({"value": str_of(v, "value")}),
        };
        json!({"key": self.key, "source": source, "from": from, "to": self.body()})
    }
}

/// Matches the `env` object of a run against the copy of the set. Each entry
/// is a string (the option label of a choice, else the value) or
/// `{value}` / `{selected}`, with `add: true` for a variable the set does
/// not have.
pub(super) fn match_env(
    snap: &Snapshot,
    env: &Map<String, Value>,
    check: &mut Check,
) -> Res<Vec<Change>> {
    let mut out = Vec::new();
    let keys = snap.keys();
    for (wanted_key, spec) in env {
        let (mut value, mut selected, add, mut loose) = match spec {
            Value::String(s) => (None, None, false, Some(s.clone())),
            Value::Number(_) | Value::Bool(_) => (None, None, false, Some(spec.to_string())),
            Value::Object(m) => (
                m.get("value").map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                }),
                m.get("selected")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                m.get("add").and_then(Value::as_bool).unwrap_or(false),
                None,
            ),
            _ => {
                return Err(errf!(
                    Invalid,
                    "env.{wanted_key}: give a string, {{\"value\": ...}} or {{\"selected\": ...}}"
                ));
            }
        };
        if value.is_some() && selected.is_some() {
            return Err(errf!(
                Invalid,
                "env.{wanted_key}: give either value or selected, not both"
            ));
        }
        if value.is_none() && selected.is_none() && loose.is_none() {
            return Err(errf!(
                Invalid,
                "env.{wanted_key}: give a value or a selected option"
            ));
        }
        // The variable.
        let key = if snap.var(wanted_key).is_some() {
            Some(wanted_key.clone())
        } else if add {
            None
        } else {
            let listed = list_names(&keys);
            let set_name = snap.set_name().to_string();
            let settled = check.settle(
                best_match(wanted_key, &keys, false),
                wanted_key,
                json!({"field": "key"}),
                || {
                    errf!(
                        NotFound,
                        "{wanted_key} is not a variable of config set {set_name:?} (pass add: true to use it for this run only); variables: {listed}"
                    )
                },
            )?;
            // Several candidates: the user chooses; nothing to check further.
            if settled.is_none() {
                continue;
            }
            settled
        };
        let var = key.as_deref().and_then(|k| snap.var(k)).cloned();
        let key = key.unwrap_or_else(|| wanted_key.clone());
        if let Some(var) = &var {
            let opts = labels(var);
            if let Some(l) = loose.take() {
                if opts.is_empty() {
                    value = Some(l);
                } else {
                    selected = Some(l);
                }
            }
            if let Some(wanted) = selected.take() {
                if opts.is_empty() {
                    return Err(errf!(
                        Invalid,
                        "{key} is not a choice variable: give a value instead of a selected option"
                    ));
                }
                let mut m = best_match(&wanted, &opts, true);
                if m == Match::None {
                    // An option's value given instead of its label (never
                    // for private values, which agents do not see).
                    if let Some(o) = var.get("options").and_then(Value::as_array).and_then(|o| {
                        o.iter()
                            .find(|o| !wanted.is_empty() && str_of(o, "value") == wanted)
                    }) {
                        m = Match::Close(vec![str_of(o, "label").to_string()]);
                    }
                }
                let listed = list_names(&opts);
                selected = check.settle(
                    m,
                    &wanted,
                    json!({"field": "selected", "key": key, "options": opts}),
                    || {
                        errf!(
                            Invalid,
                            "{key} has no option matching {wanted:?}; options: {listed}"
                        )
                    },
                )?;
                if selected.is_none() {
                    continue;
                }
            }
        } else {
            if selected.is_some() {
                return Err(errf!(
                    Invalid,
                    "{key} is a new variable: give it a value, not a selected option"
                ));
            }
            value = value.or(loose);
        }
        out.push(Change {
            key,
            var,
            value,
            selected,
        });
    }
    Ok(out)
}

fn list_names(names: &[&str]) -> String {
    const MAX: usize = 30;
    let mut s = names
        .iter()
        .take(MAX)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > MAX {
        s.push_str(&format!(", ... ({} more)", names.len() - MAX));
    }
    if s.is_empty() { "(none)".into() } else { s }
}

// ---- commands --------------------------------------------------------------

/// Turns `[{command|script, label}]` into command lines: a `script` is a
/// package.json script run with the project's package manager.
pub(super) async fn expand_commands(
    link: &DaemonLink,
    app_id: i64,
    items: &[Value],
    check: &mut Check,
) -> Res<Vec<RunCommandInput>> {
    let mut scripts: Option<Value> = None;
    let mut out = Vec::new();
    for item in items {
        let (command, label, script) = match item {
            Value::String(s) => (s.clone(), None, None),
            Value::Object(m) => (
                m.get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                m.get("label")
                    .and_then(Value::as_str)
                    .filter(|l| !l.is_empty())
                    .map(str::to_string),
                m.get("script")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            ),
            _ => {
                return Err(errf!(
                    Invalid,
                    "a command is a string or {{command|script, label}}"
                ));
            }
        };
        let command = match script {
            None => command,
            Some(wanted) => {
                if scripts.is_none() {
                    scripts = Some(
                        link.call(methods::PACKAGE_SCRIPTS_LIST, json!({"appID": app_id}))
                            .await?,
                    );
                }
                let info = scripts.as_ref().unwrap_or(&Value::Null);
                let names: Vec<&str> = info
                    .get("scripts")
                    .and_then(Value::as_array)
                    .map(|s| s.iter().map(|s| str_of(s, "name")).collect())
                    .unwrap_or_default();
                if names.is_empty() {
                    return Err(errf!(
                        NotFound,
                        "the app has no package.json scripts; give a command instead of script {wanted:?}"
                    ));
                }
                let listed = list_names(&names);
                let Some(name) = check.settle(
                    best_match(&wanted, &names, false),
                    &wanted,
                    json!({"field": "script"}),
                    || {
                        errf!(
                            NotFound,
                            "no package.json script matching {wanted:?}; scripts: {listed}"
                        )
                    },
                )?
                else {
                    continue;
                };
                let pm = match str_of(info, "package_manager") {
                    "" => "npm",
                    pm => pm,
                };
                format!("{pm} run {name}")
            }
        };
        if command.trim().is_empty() {
            continue;
        }
        out.push(RunCommandInput { label, command });
    }
    Ok(out)
}

// ---- the run plan ----------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Persist {
    None,
    Update,
    NewSet { name: String, activate: bool },
}

fn parse_persist(v: Option<&Value>) -> Res<Persist> {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(Persist::None),
        Some(Value::String(s)) if s == "update" => Ok(Persist::Update),
        Some(Value::Object(m)) => {
            let name = m
                .get("newSet")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| {
                    errf!(
                        Invalid,
                        "persist: give {{\"newSet\": \"name\"}} or \"update\""
                    )
                })?;
            Ok(Persist::NewSet {
                name: name.to_string(),
                activate: m.get("activate").and_then(Value::as_bool).unwrap_or(false),
            })
        }
        _ => Err(errf!(
            Invalid,
            "persist must be \"update\" or {{\"newSet\": \"name\", \"activate\": bool}}"
        )),
    }
}

/// A checked `run.start`.
pub(super) struct RunPlan {
    pub snap: Snapshot,
    pub kind: String,
    pub changes: Vec<Change>,
    pub commands: Option<RunCommandsOverride>,
    pub persist: Persist,
    pub persist_shared: bool,
    pub start: bool,
    pub wait: Option<WaitOptions>,
}

/// Checks a `run.start` step: resolves the app and base set, matches the
/// changes and the configuration, and refuses what cannot be saved, without
/// writing anything.
pub(super) async fn check_run(link: &DaemonLink, args: &Args, check: &mut Check) -> Res<RunPlan> {
    let app = resolve_app(link, arg_str(args, "app")).await?;
    let snap = snapshot(link, &app, base_ref(args)).await?;
    let changes = match args.get("env") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(env)) => match_env(&snap, env, check)?,
        Some(_) => return Err(errf!(Invalid, "env must be an object of variable changes")),
    };
    let commands = match args.get("commands") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => {
            let cmds = expand_commands(link, snap.app_id(), items, check).await?;
            if cmds.is_empty() && check.suggestions.is_empty() {
                return Err(errf!(Invalid, "commands is empty"));
            }
            let mode = arg_str(args, "mode").to_string();
            if !mode.is_empty() && mode != "parallel" && mode != "sequential" {
                return Err(errf!(Invalid, "mode must be parallel or sequential"));
            }
            Some(RunCommandsOverride {
                mode,
                commands: cmds,
            })
        }
        Some(_) => return Err(errf!(Invalid, "commands must be a list")),
    };
    let kind = pick_kind(
        link,
        &snap,
        arg_str(args, "kind"),
        commands.is_some(),
        check,
    )
    .await?;
    let persist = parse_persist(args.get("persist"))?;
    let persist_shared = arg_bool(args, "persistShared", false);
    let start = arg_bool(args, "start", true);
    if !start && persist == Persist::None && !persist_shared {
        return Err(errf!(
            Invalid,
            "start: false with nothing to save: pass persist (or persistShared)"
        ));
    }
    // What cannot be saved is refused before anything runs.
    for c in &changes {
        let saving = if c.shared() {
            persist_shared
        } else {
            persist != Persist::None
        };
        if saving && c.private() && c.selected.is_some() {
            return Err(errf!(
                Invalid,
                "{} is a private choice: agents cannot change its saved selection (it can still be selected for this run only, without persist; or change it in the GUI)",
                c.key
            ));
        }
    }
    if let Persist::NewSet { name, .. } = &persist {
        let sets = link
            .call(methods::CONFIG_SETS_LIST, json!({"appID": snap.app_id()}))
            .await?;
        if as_maps(&sets)
            .iter()
            .any(|s| equal_fold(str_of(s, "name"), name))
        {
            return Err(errf!(
                Conflict,
                "the app already has a config set named {name:?}: use persist \"update\" on it, or another name"
            ));
        }
    }
    let wait = match args.get("wait") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(wait_options(&Map::new())?),
        Some(Value::Object(m)) => Some(wait_options(m)?),
        Some(_) => {
            return Err(errf!(
                Invalid,
                "wait is true or {{for, timeoutSeconds, readiness, commandIds}}"
            ));
        }
    };
    Ok(RunPlan {
        snap,
        kind,
        changes,
        commands,
        persist,
        persist_shared,
        start,
        wait,
    })
}

fn wait_options(m: &Map<String, Value>) -> Res<WaitOptions> {
    let mut o = WaitOptions {
        until: m
            .get("for")
            .or_else(|| m.get("until"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        readiness: m
            .get("readiness")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        timeout_seconds: m
            .get("timeoutSeconds")
            .or_else(|| m.get("timeout"))
            .and_then(Value::as_i64)
            .unwrap_or(0),
        command_ids: m
            .get("commandIds")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_i64).collect()),
        ..Default::default()
    };
    o.validate()?;
    Ok(o)
}

/// The configuration to run: `kind` (a key or a name), else what Start all
/// would pick (a populated `dev`, then a readiness-enabled one, then the first
/// with commands). With temporary commands any key goes.
async fn pick_kind(
    link: &DaemonLink,
    snap: &Snapshot,
    wanted: &str,
    temp_commands: bool,
    check: &mut Check,
) -> Res<String> {
    let res = link
        .call(
            methods::RUN_CONFIG_LIST,
            json!({"appID": snap.app_id(), "configSetID": snap.set_id()}),
        )
        .await?;
    let configs = as_maps(&res);
    let populated = |c: &Value| {
        c.get("commands")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
    };
    if wanted.is_empty() {
        if temp_commands {
            return Ok("temporary".into());
        }
        let pick = configs
            .iter()
            .find(|c| populated(c) && str_of(c, "kind") == "dev")
            .or_else(|| {
                configs.iter().find(|c| {
                    populated(c)
                        && c.get("detect_ready")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                })
            })
            .or_else(|| configs.iter().find(|c| populated(c)));
        return match pick {
            Some(c) => Ok(str_of(c, "kind").to_string()),
            None => Err(errf!(
                Failed,
                "config set {:?} has no run configuration with commands: pass commands, or add one with runConfig.save",
                snap.set_name()
            )),
        };
    }
    if configs.iter().any(|c| str_of(c, "kind") == wanted) || temp_commands {
        return Ok(wanted.to_string());
    }
    if let Some(c) = configs
        .iter()
        .find(|c| equal_fold(str_of(c, "kind"), wanted) || equal_fold(str_of(c, "name"), wanted))
    {
        return Ok(str_of(c, "kind").to_string());
    }
    let names: Vec<&str> = configs.iter().map(|c| str_of(c, "kind")).collect();
    let listed = list_names(&names);
    let set_name = snap.set_name().to_string();
    Ok(check
        .settle(
            best_match(wanted, &names, true),
            wanted,
            json!({"field": "kind"}),
            || errf!(NotFound, "config set {set_name:?} has no run configuration {wanted:?}; configurations: {listed}"),
        )?
        .unwrap_or_default())
}

impl RunPlan {
    /// What a dry run reports.
    pub fn describe(&self) -> Value {
        json!({
            "app": str_of(&self.snap.app, "name"),
            "base": {"id": self.snap.set_id(), "name": self.snap.set_name()},
            "kind": self.kind,
            "changes": self.changes.iter().map(Change::describe).collect::<Vec<_>>(),
            "commands": self.commands.as_ref().map(|c| json!(c)),
            "persist": match &self.persist {
                Persist::None => Value::Null,
                Persist::Update => json!("update"),
                Persist::NewSet { name, activate } => json!({"newSet": name, "activate": activate}),
            },
            "persistShared": self.persist_shared,
            "start": self.start,
        })
    }

    /// Saves what was asked, starts the run with the rest as temporary
    /// changes and waits when asked.
    pub async fn execute(self, link: &DaemonLink) -> Res<Value> {
        let app_id = self.snap.app_id();
        let mut target = json!({"id": self.snap.set_id(), "name": self.snap.set_name()});
        let mut saved: Vec<String> = Vec::new();
        let mut saved_shared: Vec<String> = Vec::new();
        let mut not_saved: Vec<Value> = Vec::new();
        let mut temporary: Vec<&Change> = Vec::new();

        // The app's own variables (and new ones) go to the base or new set.
        let own: Vec<&Change> = self.changes.iter().filter(|c| !c.shared()).collect();
        match &self.persist {
            Persist::None => temporary.extend(own.iter().copied()),
            Persist::Update => {
                for c in &own {
                    save_own(link, app_id, self.snap.set_id(), c, c.var.as_ref()).await?;
                    saved.push(c.key.clone());
                }
            }
            Persist::NewSet { name, activate } => {
                let set = link
                    .call(
                        methods::CONFIG_SETS_CREATE,
                        json!({"appID": app_id, "body": {
                            "name": name,
                            "copy_from_id": self.snap.set_id(),
                            "parts": copy_parts(""),
                            "activate": activate,
                        }}),
                    )
                    .await?;
                let new_id = int_of(&set, "id");
                // The copy takes the linked variables as own ones: link the
                // new set to the same shared set so they stay shared.
                if let Some(shared_id) = self.snap.shared_set_id() {
                    link.call(
                        methods::CONFIG_SETS_LINK_SHARED,
                        json!({"id": new_id, "body": {"shared_set_id": shared_id, "replace": true}}),
                    )
                    .await?;
                }
                let vars = link
                    .call(
                        methods::ENV_VARS_LIST,
                        json!({"appID": app_id, "configSetID": new_id}),
                    )
                    .await?;
                let vars = as_maps(&vars);
                for c in &own {
                    let row = vars.iter().find(|v| str_of(v, "key") == c.key);
                    save_own(link, app_id, new_id, c, row).await?;
                    saved.push(c.key.clone());
                }
                target = json!({"id": new_id, "name": name, "created": true, "active": activate});
            }
        }
        // Linked shared variables are only written when asked.
        for c in self.changes.iter().filter(|c| c.shared()) {
            if self.persist_shared {
                let id = c.var.as_ref().map_or(0, |v| int_of(v, "shared_var_id"));
                link.call(
                    methods::SHARED_VARS_UPDATE,
                    json!({"id": id, "body": c.body()}),
                )
                .await?;
                saved_shared.push(c.key.clone());
            } else {
                temporary.push(c);
                if self.persist != Persist::None {
                    not_saved.push(json!({
                        "key": c.key,
                        "reason": "linked shared variable: saved only with persistShared (changes every app linked to the shared set)",
                    }));
                }
            }
        }

        let mut result = Map::new();
        result.insert("app".into(), json!(str_of(&self.snap.app, "name")));
        result.insert("set".into(), target.clone());
        if !saved.is_empty() {
            result.insert("saved".into(), json!(saved));
        }
        if !saved_shared.is_empty() {
            result.insert("savedShared".into(), json!(saved_shared));
        }
        if !not_saved.is_empty() {
            result.insert("notSaved".into(), json!(not_saved));
        }
        if !self.start {
            result.insert("started".into(), json!(false));
            return Ok(Value::Object(result));
        }

        let mut overrides = RunOverrides {
            vars: temporary
                .iter()
                .map(|c| (c.key.clone(), c.to_override()))
                .collect::<BTreeMap<_, _>>(),
            commands: self.commands.clone(),
        };
        // A saved value needs no temporary copy.
        overrides
            .vars
            .retain(|k, _| !saved.contains(k) && !saved_shared.contains(k));
        let mut params =
            json!({"appID": app_id, "kind": self.kind, "configSetID": int_of(&target, "id")});
        if !overrides.is_empty() {
            params["overrides"] = json!(overrides);
        }
        let status = link.call(methods::RUNNER_START, params).await?;
        // A daemon from an older build ignores `overrides` and would run with
        // the stored values: stop that run instead of reporting success.
        if !overrides.is_empty() && status.get("temporary") != Some(&json!(true)) {
            let _ = link
                .call(methods::RUNNER_STOP, json!({"appID": app_id}))
                .await;
            return Err(errf!(
                Failed,
                "the daemon does not support temporary runs (an older build is still running): stop it (restart the GUI, or server.stop) and try again; the run was stopped"
            ));
        }
        result.insert("kind".into(), json!(self.kind));
        result.insert(
            "temporary".into(),
            json!(overrides.vars.keys().collect::<Vec<_>>()),
        );
        if let Some(mut options) = self.wait {
            options.session_id = str_of(&status, "sessionId").to_string();
            let client = link.dial().await?;
            let timeout = Duration::from_secs(options.timeout_seconds as u64);
            let waited = wait_for_run(&ClientConn(client.clone()), app_id, options, timeout).await;
            client.close();
            let waited = waited?;
            result.insert(
                "wait".into(),
                json!({"reason": waited.reason, "urls": waited.urls}),
            );
            result.insert(
                "status".into(),
                serde_json::to_value(&waited.status).unwrap_or(Value::Null),
            );
        } else {
            result.insert("status".into(), status);
        }
        Ok(Value::Object(result))
    }
}

/// Writes one of the app's own changes into a config set: an update of
/// `row`, or a new public variable.
async fn save_own(
    link: &DaemonLink,
    app_id: i64,
    set_id: i64,
    c: &Change,
    row: Option<&Value>,
) -> Res<()> {
    match row {
        Some(row) => {
            let mut body = c.body();
            body["key"] = json!(c.key);
            link.call(
                methods::ENV_VARS_UPDATE,
                json!({"id": int_of(row, "id"), "body": body}),
            )
            .await?;
        }
        None => {
            link.call(
                methods::ENV_VARS_CREATE,
                json!({"appID": app_id, "configSetID": set_id, "body": {
                    "key": c.key, "value": c.value.clone().unwrap_or_default(), "private": false,
                }}),
            )
            .await?;
        }
    }
    Ok(())
}

// ---- run.startAll ----------------------------------------------------------

/// A checked `run.startAll`: the workspace, the excluded apps and the
/// temporary changes per app (on each app's active set).
pub(super) struct StartAllPlan {
    workspace_id: i64,
    exclude: Vec<i64>,
    sequential: bool,
    overrides: BTreeMap<i64, RunOverrides>,
    described: Vec<Value>,
}

pub(super) async fn check_start_all(
    link: &DaemonLink,
    args: &Args,
    check: &mut Check,
) -> Res<StartAllPlan> {
    let ws = resolve_workspace(link, arg_str(args, "workspace")).await?;
    let mut exclude = Vec::new();
    for reference in arg_str_list(args, "exclude") {
        exclude.push(app_id_of(&resolve_app(link, &reference).await?));
    }
    let mut overrides = BTreeMap::new();
    let mut described = Vec::new();
    match args.get("env") {
        None | Some(Value::Null) => {}
        Some(Value::Object(per_app)) => {
            for (app_ref, env) in per_app {
                let Value::Object(env) = env else {
                    return Err(errf!(
                        Invalid,
                        "env.{app_ref} must be an object of variable changes"
                    ));
                };
                let app = resolve_app(link, app_ref).await?;
                if int_of(&app, "workspace_id") != ws.id {
                    return Err(errf!(
                        Invalid,
                        "app {app_ref} is not in workspace {:?}",
                        ws.name
                    ));
                }
                let snap = snapshot(link, &app, "").await?;
                let changes = match_env(&snap, env, check)?;
                described.push(json!({
                    "app": str_of(&app, "name"),
                    "changes": changes.iter().map(Change::describe).collect::<Vec<_>>(),
                }));
                overrides.insert(
                    snap.app_id(),
                    RunOverrides {
                        vars: changes
                            .iter()
                            .map(|c| (c.key.clone(), c.to_override()))
                            .collect(),
                        commands: None,
                    },
                );
            }
        }
        Some(_) => return Err(errf!(Invalid, "env must map app names to variable changes")),
    }
    Ok(StartAllPlan {
        workspace_id: ws.id,
        exclude,
        sequential: arg_bool(args, "sequential", false),
        overrides,
        described,
    })
}

impl StartAllPlan {
    pub fn describe(&self) -> Value {
        json!({"workspace": self.workspace_id, "exclude": self.exclude, "sequential": self.sequential, "apps": self.described})
    }

    pub async fn execute(self, link: &DaemonLink) -> Res<Value> {
        let mut params = json!({
            "workspaceID": self.workspace_id,
            "excludeAppIds": self.exclude,
            "sequential": self.sequential,
        });
        if !self.overrides.is_empty() {
            params["overrides"] = json!(self.overrides);
        }
        link.call(methods::RUNNER_START_WORKSPACE, params).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot {
            app: json!({"id": 1, "name": "api"}),
            set: json!({"id": 2, "name": "staging", "shared_set_id": 9, "shared_set_name": "Databases"}),
            vars: vec![
                json!({"id": 10, "key": "DB_MODE", "value": "", "private": true, "selected": "docker",
                       "options": [{"label": "docker", "value": ""}, {"label": "local", "value": ""}]}),
                json!({"id": 11, "key": "PORT", "value": "3000", "private": false, "options": []}),
                json!({"id": 12, "key": "DB_URL", "value": "pg://a", "private": false, "selected": "a",
                       "shared_var_id": 5,
                       "options": [{"label": "a", "value": "pg://a"}, {"label": "b", "value": "pg://b"}]}),
            ],
        }
    }

    fn env(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn exact_and_shorthand() {
        let mut c = Check::new(false);
        let changes = match_env(
            &snap(),
            &env(json!({"DB_MODE": "local", "PORT": 3001, "DB_URL": {"selected": "b"}})),
            &mut c,
        )
        .unwrap();
        assert!(c.suggestions.is_empty() && c.notes.is_empty());
        let by = |k: &str| changes.iter().find(|c| c.key == k).unwrap().clone();
        assert_eq!(by("DB_MODE").selected.as_deref(), Some("local"));
        assert_eq!(by("PORT").value.as_deref(), Some("3001"));
        assert!(by("DB_URL").shared());
    }

    #[test]
    fn case_fix_is_noted_typo_is_proposed() {
        let mut c = Check::new(false);
        let changes = match_env(&snap(), &env(json!({"DB_MODE": "LOCAL"})), &mut c).unwrap();
        assert_eq!(changes[0].selected.as_deref(), Some("local"));
        assert_eq!(c.notes.len(), 1);

        let mut c = Check::new(false);
        match_env(
            &snap(),
            &env(json!({"DB_MODE": "locl", "DB_MODEL": "local"})),
            &mut c,
        )
        .unwrap();
        assert_eq!(c.suggestions.len(), 2, "{:?}", c.suggestions);
        let key = c.suggestions.iter().find(|s| s["field"] == "key").unwrap();
        assert_eq!(key["proposed"], "DB_MODE");

        // Confirmed: the proposals are used.
        let mut c = Check::new(true);
        let changes = match_env(&snap(), &env(json!({"DB_MODE": "locl"})), &mut c).unwrap();
        assert!(c.suggestions.is_empty());
        assert_eq!(changes[0].selected.as_deref(), Some("local"));
    }

    #[test]
    fn value_as_label_needs_confirmation() {
        let mut c = Check::new(false);
        match_env(&snap(), &env(json!({"DB_URL": "pg://b"})), &mut c).unwrap();
        assert_eq!(c.suggestions[0]["proposed"], "b");
    }

    #[test]
    fn refusals() {
        let err = |v: Value| {
            match_env(&snap(), &env(v), &mut Check::new(false))
                .unwrap_err()
                .message
        };
        assert!(err(json!({"DB_MODE": "postgres-prod"})).contains("options: docker, local"));
        assert!(err(json!({"HOST": "x"})).contains("add: true"));
        assert!(err(json!({"PORT": {"selected": "x"}})).contains("not a choice"));
        assert!(err(json!({"PORT": {"value": "1", "selected": "x"}})).contains("not both"));
        assert!(err(json!({"NEW": {"selected": "x", "add": true}})).contains("new variable"));
        let mut c = Check::new(false);
        let changes = match_env(
            &snap(),
            &env(json!({"HOST": {"value": "h", "add": true}})),
            &mut c,
        )
        .unwrap();
        assert!(changes[0].var.is_none());
        assert!(changes[0].to_override().add);
    }

    #[test]
    fn persist_forms() {
        assert_eq!(parse_persist(None).unwrap(), Persist::None);
        assert_eq!(
            parse_persist(Some(&json!("update"))).unwrap(),
            Persist::Update
        );
        assert_eq!(
            parse_persist(Some(&json!({"newSet": "x", "activate": true}))).unwrap(),
            Persist::NewSet {
                name: "x".into(),
                activate: true
            }
        );
        assert!(parse_persist(Some(&json!("yes"))).is_err());
        assert!(parse_persist(Some(&json!({"newSet": " "}))).is_err());
    }
}
