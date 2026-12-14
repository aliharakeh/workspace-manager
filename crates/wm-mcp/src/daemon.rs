//! The daemon connection and the argument and reference helpers shared by the
//! tools (port of `mcp/daemon.go`).
//!
//! Tool arguments arrive as JSON objects ([`Args`]); daemon results are plain
//! JSON values whose object keys are sorted, as Go's `map[string]any` encodes
//! them, so tool output text is identical to the Go server's.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};
use wm_api::{Error, methods};
use wm_rpc::{Client, Options, start_daemon};

pub type Args = Map<String, Value>;
pub type Res<T> = Result<T, Error>;

/// How the server reaches the daemon. The server is stateless across tool
/// calls: [`DaemonLink::session`] gives each tool call its own connection
/// (dialed on first use, redialed when the daemon went away) and its own cache
/// of the workspace, app and config set lists, dropped by any write.
#[derive(Clone)]
pub struct DaemonLink {
    opts: Options,
    session: Arc<Session>,
}

#[derive(Default)]
struct Session {
    client: tokio::sync::Mutex<Option<Client>>,
    /// (method, params) -> result of the cacheable list reads.
    cache: Mutex<HashMap<(String, String), Value>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(c) = self.client.get_mut().take() {
            c.close();
        }
    }
}

/// Reads whose results are cached for the rest of a tool call.
fn cacheable(method: &str) -> bool {
    matches!(
        method,
        methods::WORKSPACES_LIST | methods::APPS_LIST | methods::CONFIG_SETS_LIST
    )
}

/// Methods that change nothing, so the cache survives them. Anything not
/// listed counts as a write.
fn read_only(method: &str) -> bool {
    let last = method.rsplit('.').next().unwrap_or("");
    matches!(
        last,
        "list"
            | "get"
            | "detail"
            | "status"
            | "workspaceStatus"
            | "output"
            | "compare"
            | "logo"
            | "image"
            | "editors"
    )
}

impl DaemonLink {
    /// A link to the same daemon with a fresh connection and an empty cache,
    /// for one tool call.
    pub fn session(&self) -> Self {
        Self {
            opts: self.opts.clone(),
            session: Arc::default(),
        }
    }

    /// The session's connection, dialed when missing or closed.
    async fn client(&self) -> Res<Client> {
        let mut slot = self.session.client.lock().await;
        if let Some(c) = slot.as_ref()
            && !c.conn().is_closed()
        {
            return Ok(c.clone());
        }
        let c = self.dial().await?;
        *slot = Some(c.clone());
        Ok(c)
    }

    /// An `agent` client that starts the daemon on demand; `WM_SOCKET` points
    /// at a specific daemon socket.
    pub fn from_env() -> Self {
        let mut opts = Options {
            kind: wm_api::CLIENT_AGENT.into(),
            version: wm_api::VERSION.into(),
            start: Some(start_daemon()),
            ..Default::default()
        };
        if let Some(socket) = std::env::var_os("WM_SOCKET").filter(|v| !v.is_empty()) {
            opts.socket = Some(socket.into());
        }
        Self::with_options(opts)
    }

    /// A link with explicit connection options (tests).
    pub fn with_options(opts: Options) -> Self {
        Self {
            opts,
            session: Arc::default(),
        }
    }

    /// Connects to the daemon, starting it when it is not running.
    pub async fn dial(&self) -> Res<Client> {
        Client::dial(self.opts.clone()).await
    }

    /// Runs one daemon method and returns the decoded result (`null` for a
    /// method without a result).
    pub async fn call(&self, method: &str, params: Value) -> Res<Value> {
        let key = cacheable(method).then(|| (method.to_string(), params.to_string()));
        if let Some(key) = &key
            && let Some(v) = self.cache().get(key)
        {
            return Ok(v.clone());
        }
        if !read_only(method) {
            self.cache().clear();
        }
        let conn = self.client().await?;
        let res = conn.call_value(method, &params).await;
        if !read_only(method) {
            // A write may land even when its reply is lost.
            self.cache().clear();
        }
        let res = sorted(res?);
        if let Some(key) = key {
            self.cache().insert(key, res.clone());
        }
        Ok(res)
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, HashMap<(String, String), Value>> {
        self.session
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Recursively orders object keys, like Go's encoding of `map[string]any`.
pub fn sorted(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().map(|(k, v)| (k, sorted(v))).collect())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

// ---- argument helpers ----

pub fn arg_str<'a>(args: &'a Args, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A non-empty string argument.
pub fn arg_opt<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

pub fn arg_bool(args: &Args, key: &str, default: bool) -> bool {
    args.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn arg_num(args: &Args, key: &str) -> Option<i64> {
    match args.get(key) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        _ => None,
    }
}

pub fn arg_list<'a>(args: &'a Args, key: &str) -> &'a [Value] {
    args.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

pub fn arg_str_list(args: &Args, key: &str) -> Vec<String> {
    arg_list(args, key)
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

/// A required string argument.
pub fn need<'a>(args: &'a Args, key: &str, what: &str) -> Res<&'a str> {
    let v = arg_str(args, key);
    if v.is_empty() {
        return Err(Error::failed(format!("missing {what}: pass {key:?}")));
    }
    Ok(v)
}

fn number_as_i64(n: &serde_json::Number) -> i64 {
    n.as_i64()
        .or_else(|| n.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

/// An integer field of a daemon object (0 when absent).
pub fn int_of(v: &Value, key: &str) -> i64 {
    match v.get(key) {
        Some(Value::Number(n)) => number_as_i64(n),
        _ => 0,
    }
}

pub fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The items of a daemon list (`null` is empty).
pub fn as_maps(v: &Value) -> Vec<Value> {
    v.as_array().cloned().unwrap_or_default()
}

/// Makes a path absolute and lexically clean (Go's `filepath.Abs`).
pub fn abs_path(path: &str) -> String {
    use std::path::{Component, PathBuf};
    let Ok(abs) = std::path::absolute(path) else {
        return path.to_string();
    };
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

// ---- id-or-name resolution ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdName {
    pub id: i64,
    pub name: String,
}

pub fn id_name(v: &Value) -> IdName {
    IdName {
        id: int_of(v, "id"),
        name: str_of(v, "name").to_string(),
    }
}

/// The workspace an explicit `workspace` argument names, else the app's own.
pub async fn workspace_id(link: &DaemonLink, app: Option<&Value>, args: &Args) -> Res<i64> {
    if let Some(w) = arg_opt(args, "workspace") {
        return Ok(resolve_workspace(link, w).await?.id);
    }
    if let Some(app) = app
        && let Some(Value::Number(n)) = app.get("workspace_id")
    {
        return Ok(number_as_i64(n));
    }
    Err(Error::failed(
        "no workspace: pass \"workspace\" (id or name)",
    ))
}

pub async fn all_workspaces(link: &DaemonLink) -> Res<Vec<Value>> {
    let out = link.call(methods::WORKSPACES_LIST, Value::Null).await?;
    Ok(as_maps(&out))
}

/// `workspace_id`, falling back to the only workspace when there is one.
pub async fn workspace_id_or_only(link: &DaemonLink, app: Option<&Value>, args: &Args) -> Res<i64> {
    match workspace_id(link, app, args).await {
        Ok(id) => Ok(id),
        Err(err) => match all_workspaces(link).await {
            Ok(all) if all.len() == 1 => Ok(int_of(&all[0], "id")),
            _ => Err(err),
        },
    }
}

pub async fn resolve_workspace(link: &DaemonLink, arg: &str) -> Res<IdName> {
    let all = all_workspaces(link).await?;
    // No reference: the only workspace.
    if arg.is_empty() {
        return match all.as_slice() {
            [only] => Ok(id_name(only)),
            [] => Err(wm_api::errf!(NotFound, "there is no workspace yet")),
            _ => Err(Error::failed(
                "several workspaces: pass \"workspace\" (id or name)",
            )),
        };
    }
    for w in all {
        let id = int_of(&w, "id");
        let name = str_of(&w, "name");
        if arg == id.to_string() || equal_fold(name, arg) {
            return Ok(IdName {
                id,
                name: name.to_string(),
            });
        }
    }
    Err(wm_api::errf!(NotFound, "no workspace {arg:?}"))
}

pub async fn all_apps(link: &DaemonLink) -> Res<Vec<Value>> {
    // One request per workspace, all in flight at once on the session's
    // connection; results keep the workspace order and the first error wins.
    let mut tasks = tokio::task::JoinSet::new();
    let workspaces = all_workspaces(link).await?;
    for (i, w) in workspaces.iter().enumerate() {
        let link = link.clone();
        let params = serde_json::json!({"workspaceID": int_of(w, "id")});
        tasks.spawn(async move { (i, link.call(methods::APPS_LIST, params).await) });
    }
    let mut lists: Vec<Option<Res<Value>>> = (0..workspaces.len()).map(|_| None).collect();
    while let Some(done) = tasks.join_next().await {
        let (i, res) = done.map_err(|e| Error::failed(e.to_string()))?;
        lists[i] = Some(res);
    }
    let mut out = Vec::new();
    for res in lists.into_iter().flatten() {
        out.extend(as_maps(&res?));
    }
    Ok(out)
}

/// Finds an app by id or name; with no reference, the only app. Ambiguity is
/// reported instead of guessed.
pub async fn resolve_app(link: &DaemonLink, arg: &str) -> Res<Value> {
    if arg.is_empty() {
        let mut apps = all_apps(link).await?;
        return match apps.len() {
            1 => Ok(apps.remove(0)),
            0 => Err(wm_api::errf!(NotFound, "there are no apps yet")),
            _ => Err(wm_api::errf!(
                Invalid,
                "several apps exist; pass \"app\" (id or name)"
            )),
        };
    }
    if let Some(id) = parse_id(arg) {
        let res = link
            .call(methods::APPS_GET, serde_json::json!({"id": id}))
            .await?;
        return Ok(if res.is_object() { res } else { Value::Null });
    }
    let mut matches: Vec<Value> = all_apps(link)
        .await?
        .into_iter()
        .filter(|a| equal_fold(str_of(a, "name"), arg))
        .collect();
    match matches.len() {
        0 => Err(wm_api::errf!(NotFound, "no app named {arg:?}")),
        1 => Ok(matches.remove(0)),
        n => Err(wm_api::errf!(
            Invalid,
            "{n} apps are named {arg:?}; pass an id"
        )),
    }
}

pub fn app_id_of(app: &Value) -> i64 {
    int_of(app, "id")
}

/// Resolves a config set of the app by id or name; with no reference, the
/// active one.
pub async fn resolve_config_set(link: &DaemonLink, app: &Value, arg: &str) -> Res<IdName> {
    let res = link
        .call(
            methods::CONFIG_SETS_LIST,
            serde_json::json!({"appID": app_id_of(app)}),
        )
        .await?;
    let sets = as_maps(&res);
    if arg.is_empty() {
        if sets.len() == 1 {
            return Ok(id_name(&sets[0]));
        }
        let active = int_of(app, "active_config_set_id");
        if active != 0
            && let Some(s) = sets.iter().find(|s| int_of(s, "id") == active)
        {
            return Ok(id_name(s));
        }
        if let Some(first) = sets.first() {
            return Ok(id_name(first));
        }
        return Err(wm_api::errf!(
            NotFound,
            "app {} has no config sets",
            str_of(app, "name")
        ));
    }
    if let Some(id) = parse_id(arg) {
        return match sets.iter().find(|s| int_of(s, "id") == id) {
            Some(s) => Ok(id_name(s)),
            None => Err(wm_api::errf!(
                NotFound,
                "no config set with id {id} on this app"
            )),
        };
    }
    let matches: Vec<&Value> = sets
        .iter()
        .filter(|s| equal_fold(str_of(s, "name"), arg))
        .collect();
    match matches.len() {
        1 => Ok(id_name(matches[0])),
        0 => Err(wm_api::errf!(
            NotFound,
            "no config set named {arg:?} on this app"
        )),
        n => Err(wm_api::errf!(
            Invalid,
            "{n} config sets are named {arg:?}; pass an id"
        )),
    }
}

/// Resolves the optional `set` argument (or the older `configSet` alias) to a
/// config set id of the app; 0 means the app's active set.
pub async fn set_id_arg(link: &DaemonLink, app: &Value, args: &Args) -> Res<i64> {
    let mut reference = arg_str(args, "set");
    if reference.is_empty() {
        reference = arg_str(args, "configSet");
    }
    if reference.is_empty() {
        return Ok(0);
    }
    Ok(resolve_config_set(link, app, reference).await?.id)
}

/// ASCII case-insensitive equality.
pub fn equal_fold(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// A positive decimal id.
pub fn parse_id(s: &str) -> Option<i64> {
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: i64 = s.parse().ok()?;
    (n > 0).then_some(n)
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in s.to_ascii_lowercase().bytes() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c as char);
            last_dash = false;
        } else if !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_slugs() {
        assert_eq!(parse_id("12"), Some(12));
        assert_eq!(parse_id("0"), None);
        assert_eq!(parse_id("-3"), None);
        assert_eq!(parse_id("a1"), None);
        assert_eq!(parse_id(""), None);
        assert_eq!(slugify("  My App!! v2 "), "my-app-v2");
        assert!(equal_fold("Demo", "dEMO"));
        assert!(!equal_fold("", "x"));
    }

    #[test]
    fn sorting_is_recursive() {
        let v = sorted(serde_json::json!({"b": {"z": 1, "a": 2}, "a": [{"y": 1, "x": 2}]}));
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"a":[{"x":2,"y":1}],"b":{"a":2,"z":1}}"#
        );
    }
}
