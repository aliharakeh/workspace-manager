use super::{is_default, null_default};
use serde::{Deserialize, Serialize};

// Outcomes of one app in a workspace-wide start or stop.
pub const WORKSPACE_RUN_STARTED: &str = "started";
pub const WORKSPACE_RUN_STOPPED: &str = "stopped";
pub const WORKSPACE_RUN_SKIPPED: &str = "skipped";
pub const WORKSPACE_RUN_EXCLUDED: &str = "excluded";
pub const WORKSPACE_RUN_ERROR: &str = "error";

/// What a workspace-wide start or stop did to one app. `status` is one of the
/// `WORKSPACE_RUN_*` constants; `message` explains a skip, an exclusion or an
/// error.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceRunAppResult {
    #[serde(rename = "appId")]
    pub app_id: i64,
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "is_default")]
    pub message: String,
}

/// The per-app summary of `runner.startWorkspace` and `runner.stopWorkspace`,
/// in the workspace's app order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceRunResult {
    #[serde(rename = "workspaceId")]
    pub workspace_id: i64,
    #[serde(deserialize_with = "null_default")]
    pub results: Vec<WorkspaceRunAppResult>,
}
