use super::{ConfigSet, is_default, null_default};
use serde::{Deserialize, Serialize};

// Statuses of an entry in a `ConfigSetCompare`. Command entries use "changed"
// where env vars and templates use "different".
pub const DIFF_ONLY_LEFT: &str = "only_left";
pub const DIFF_ONLY_RIGHT: &str = "only_right";
pub const DIFF_SAME: &str = "same";
pub const DIFF_DIFFERENT: &str = "different";
pub const DIFF_CHANGED: &str = "changed";

/// One env var key across two config sets. Redacted entries (private, seen by
/// an agent) carry the status only: `left` and `right` are `None`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetEnvDiff {
    pub key: String,
    pub status: String,
    pub left: Option<String>,
    pub right: Option<String>,
    pub redacted: bool,
    /// A side whose variable is taken from the workspace's shared config.
    #[serde(skip_serializing_if = "is_default")]
    pub left_shared: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub right_shared: bool,
}

/// One template (matched on `file_path`). `left`/`right` are `None` on a side
/// that lacks the template, and on both when redacted.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetTemplateDiff {
    pub file_path: String,
    pub status: String,
    pub left: Option<String>,
    pub right: Option<String>,
    pub redacted: bool,
}

/// One command of a list. Commands match by label when they have one,
/// otherwise by position among the unlabeled commands.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetCommandDiff {
    pub label: String,
    pub status: String,
    pub left: Option<String>,
    pub right: Option<String>,
}

/// Compares the command list of one kind.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetCommandListDiff {
    pub name: String,
    pub kind: String,
    pub left_mode: String,
    pub right_mode: String,
    /// `same` or `different`.
    pub status: String,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<ConfigSetCommandDiff>,
}

/// The result of `configSets.compare`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetCompare {
    pub left: ConfigSet,
    pub right: ConfigSet,
    #[serde(deserialize_with = "null_default")]
    pub env: Vec<ConfigSetEnvDiff>,
    #[serde(deserialize_with = "null_default")]
    pub templates: Vec<ConfigSetTemplateDiff>,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<ConfigSetCommandListDiff>,
}
