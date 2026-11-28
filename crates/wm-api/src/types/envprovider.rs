use serde::{Deserialize, Serialize};

/// Generates private runtime values from a script's JSON object.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvProvider {
    pub command: String,
    pub directory: String,
    pub timeout: i64,
}
