//! Message framing shared by both ends.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CODE_INVALID_PARAMS: i64 = -32602;
pub const CODE_INTERNAL: i64 = -32603;
pub const CODE_METHOD_UNKNOWN: i64 = -32601;
/// Any error a handler returned (see `kind` for the classification).
pub const CODE_DOMAIN: i64 = 1;

/// One line on the wire. Only one of method/result/error/event is set. Absent
/// fields are omitted; a `result` of `Some(Null)` is written as `null`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<WireError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// The failure half of a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

/// Serializes a message as one newline-terminated line.
pub(crate) fn to_line(msg: &Message) -> Option<Vec<u8>> {
    let mut line = serde_json::to_vec(msg).ok()?;
    line.push(b'\n');
    Some(line)
}

/// Parses one line (trailing CR/LF already irrelevant to serde_json).
pub(crate) fn parse_line(line: &[u8]) -> Option<Message> {
    let mut end = line.len();
    while end > 0 && (line[end - 1] == b'\n' || line[end - 1] == b'\r') {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    serde_json::from_slice(&line[..end]).ok()
}
