use super::{is_default, null_default};
use serde::{Deserialize, Serialize};

/// A detected problem, grouped by command, severity and message. `revision`
/// changes on repeats and context updates; it is the incremental cursor.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Diagnostic {
    pub id: i64,
    pub command_id: i64,
    pub severity: String,
    pub source: String,
    pub message: String,
    #[serde(skip_serializing_if = "is_default")]
    pub file: String,
    #[serde(skip_serializing_if = "is_default")]
    pub line: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub column: i64,
    pub count: i64,
    pub first_seen: i64,
    pub last_seen: i64,
    pub revision: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub context: String,
    pub context_truncated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DiagnosticsQuery {
    #[serde(rename = "appID")]
    pub app_id: i64,
    pub session_id: String,
    pub command_id: i64,
    pub severity: String,
    pub cursor: i64,
    pub limit: i64,
    pub id: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DiagnosticsResult {
    pub app_id: i64,
    pub session_id: String,
    pub config_set_id: i64,
    pub kind: String,
    #[serde(deserialize_with = "null_default")]
    pub items: Vec<Diagnostic>,
    pub error_groups: i64,
    pub warning_groups: i64,
    pub occurrences: i64,
    pub next_cursor: i64,
    pub has_more: bool,
    pub dropped: i64,
    pub input_truncated: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub persistence_error: String,
    pub detection: String,
}
