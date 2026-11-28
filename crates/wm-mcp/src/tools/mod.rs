//! The tool registry and the JSON-Schema builders (port of `mcp/tools.go`).
//! `tools/<domain>.rs` holds each tool's schema and handler.

use std::future::Future;
use std::pin::Pin;

use serde_json::{Map, Value, json};

use crate::daemon::{Args, DaemonLink, Res};

mod app;
mod blueprint;
mod call;
mod config;
mod diagnostics;
mod env;
mod envscript;
mod file;
mod notes;
mod overview;
mod ports;
mod run;
mod shared;
mod template;
mod wait;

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
}

/// Builds a JSON-Schema object node.
pub fn schema(desc: &str, props: Value, required: &[&str]) -> Value {
    let mut s = Map::new();
    s.insert("type".into(), json!("object"));
    s.insert("description".into(), json!(desc));
    s.insert("properties".into(), props);
    if !required.is_empty() {
        s.insert("required".into(), json!(required));
    }
    Value::Object(s)
}

pub fn str_prop(desc: &str) -> Value {
    json!({"type": "string", "description": desc})
}
pub fn bool_prop(desc: &str) -> Value {
    json!({"type": "boolean", "description": desc})
}
pub fn num_prop(desc: &str) -> Value {
    json!({"type": "number", "description": desc})
}
pub fn arr_prop(desc: &str, item: &str) -> Value {
    json!({"type": "array", "description": desc, "items": {"type": item}})
}

pub const APP_REF_DESC: &str = "app id or name; omit when there is exactly one app";
pub const WS_REF_DESC: &str =
    "workspace id or name; omit to cover all workspaces (or the only one)";
pub const SET_REF_DESC: &str = "config set id or name; omit for the app's active set";

/// Every tool, in the order `tools/list` reports them.
pub fn all_tools() -> Vec<Tool> {
    vec![
        overview::tool(),
        app::tool(),
        config::tool(),
        env::tool(),
        envscript::tool(),
        shared::tool(),
        template::tool(),
        notes::tool(),
        run::tool(),
        wait::tool(),
        diagnostics::tool(),
        blueprint::tool(),
        ports::tool(),
        file::tool(),
        call::tool(),
    ]
}

pub fn find_tool(name: &str) -> Option<Tool> {
    all_tools().into_iter().find(|t| t.name == name)
}

/// The `tools` array of `tools/list`.
pub fn tool_schemas() -> Vec<Value> {
    all_tools()
        .into_iter()
        .map(|t| {
            json!({
                "name": t.name,
                "description": t.description,
                "inputSchema": t.schema,
            })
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
