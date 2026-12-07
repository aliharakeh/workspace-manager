//! The tool registry (`wm_get`, `wm_execute`) and shared helpers.
//! `tools/<domain>.rs` holds each tool's schema and handler.

use std::future::Future;
use std::pin::Pin;

use serde_json::{Map, Value, json};

use crate::daemon::{Args, DaemonLink, Res};

// Two tools: `wm_get` (every read) and `wm_execute` (every change and run).
// The domain modules below are their handlers, called with an `action`.

mod app;
mod blueprint;
mod config;
mod diagnostics;
mod env;
mod envscript;
mod execute;
mod file;
mod get;
mod matcher;
mod notes;
mod overview;
mod ports;
mod run;
mod runplan;
mod shared;
mod template;
mod wait;
mod workspace;

pub type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// What a handler returns: the JSON value (sent as `structuredContent` for
/// structured tools) and, when the field order matters (Go encodes structs in
/// field order and maps sorted), the exact text.
pub struct Output {
    pub value: Value,
    pub text: Option<String>,
}

impl From<Value> for Output {
    fn from(value: Value) -> Self {
        Output { value, text: None }
    }
}

impl Output {
    /// The `content[0].text` of the tool result: the value pretty-printed
    /// with two-space indentation.
    pub fn text(&self) -> String {
        match &self.text {
            Some(t) => t.clone(),
            None => pretty(&crate::daemon::sorted(self.value.clone())),
        }
    }
}

/// Go's `json.MarshalIndent(v, "", "  ")`.
pub fn pretty(v: &Value) -> String {
    go_escape(&serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string()))
}

/// Go's encoder escapes `<`, `>`, `&`, U+2028 and U+2029 in strings; they can
/// only occur inside strings of the serialized text.
pub fn go_escape(s: &str) -> String {
    if !s.contains(['<', '>', '&', '\u{2028}', '\u{2029}']) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out
}

pub type Handler = fn(DaemonLink, Args) -> BoxFut<Res<Output>>;

/// One MCP tool: a name, a description and a JSON-Schema input.
pub struct Tool {
    pub name: &'static str,
    pub description: String,
    pub schema: Value,
    pub handler: Handler,
    /// Also return the result as `structuredContent`.
    pub structured: bool,
    /// MCP tool annotations (`readOnlyHint`, ...).
    pub annotations: Option<Value>,
}

/// Every tool, in the order `tools/list` reports them.
pub fn all_tools() -> Vec<Tool> {
    vec![get::tool(), execute::tool()]
}

pub fn find_tool(name: &str) -> Option<Tool> {
    all_tools().into_iter().find(|t| t.name == name)
}

/// The `tools` array of `tools/list`.
pub fn tool_schemas() -> Vec<Value> {
    all_tools()
        .into_iter()
        .map(|t| {
            let mut v = json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.schema,
            });
            if let Some(a) = t.annotations {
                v["annotations"] = a;
            }
            v
        })
        .collect()
}

/// A `{command, label}` list as the tools accept it: entries without a
/// command are dropped; `null` when nothing is left.
pub(crate) fn command_entries(items: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for c in items {
        let Some(m) = c.as_object() else { continue };
        let cmd = m.get("command").and_then(Value::as_str).unwrap_or("");
        if cmd.is_empty() {
            continue;
        }
        let mut entry = Map::new();
        entry.insert("command".into(), json!(cmd));
        if let Some(label) = m
            .get("label")
            .and_then(Value::as_str)
            .filter(|l| !l.is_empty())
        {
            entry.insert("label".into(), json!(label));
        }
        out.push(Value::Object(entry));
    }
    out
}

/// Shorthand for the plain (unordered) handlers.
pub(crate) fn out(v: Value) -> Res<Output> {
    Ok(Output::from(v))
}

/// Every daemon method a `wm_get` query or a `wm_execute` op calls. A test
/// checks that it covers every method open to agents, so whatever the GUI can
/// do over the daemon an agent can do too.
pub fn covered_methods() -> Vec<&'static str> {
    let mut all: Vec<&'static str> = get::QUERIES
        .iter()
        .flat_map(|q| q.methods.iter().copied())
        .chain(execute::OPS.iter().flat_map(|o| o.methods.iter().copied()))
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}
