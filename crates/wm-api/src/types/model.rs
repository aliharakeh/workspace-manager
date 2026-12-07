use super::{is_default, null_default};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub id: i64,
    pub name: String,
    pub color: Option<String>,
    /// Full path of the workspace's logo file in the data folder's logos
    /// directory, or "" for none. Read it with `workspaces.logo`.
    pub logo_path: String,
    pub pinned: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    pub id: i64,
    pub workspace_id: i64,
    pub name: String,
    pub project_path: String,
    pub active_config_set_id: Option<i64>,
    pub active_config_set_name: Option<String>,
    /// Leaves the app out of its workspace's "Start all".
    pub exclude_from_start_all: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSet {
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    /// The workspace shared set this config set takes variables from (`None`
    /// when not linked); `shared_set_name` is that set's name.
    pub shared_set_id: Option<i64>,
    pub shared_set_name: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// One named value a variable can take.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvVarOption {
    pub label: String,
    pub value: String,
}

/// One variable of a config set. A variable with `options` is a choice:
/// `selected` is the label in use and `value` always equals that option's
/// value, so anything that only reads `value` (runs, templates) needs no change.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvVar {
    pub id: i64,
    pub config_set_id: i64,
    pub key: String,
    pub value: String,
    pub private: bool,
    #[serde(deserialize_with = "null_default")]
    pub options: Vec<EnvVarOption>,
    pub selected: String,
    /// Set on a row that mirrors a workspace shared variable. Such a row is
    /// read-only in the app.
    pub shared_var_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Template {
    pub id: i64,
    pub config_set_id: i64,
    pub file_path: String,
    pub content: String,
    pub private: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunCommand {
    pub id: i64,
    pub run_config_id: i64,
    pub label: Option<String>,
    pub command: String,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

// Legacy configuration keys remain supported alongside custom keys. All
// configurations share the app's single runner session.
pub const KIND_DEV: &str = "dev";
pub const KIND_PROD: &str = "prod";
pub const KIND_BUILD: &str = "build";
pub const KIND_SETUP: &str = "setup";
/// Legacy alias of [`KIND_DEV`].
pub const KIND_RUN: &str = KIND_DEV;

/// Whether a kind starts the app and waits for it to come up (dev and prod),
/// as opposed to a build or setup that just ends.
pub fn is_serving(kind: &str) -> bool {
    kind == KIND_DEV || kind == KIND_PROD
}

/// A named command list. `kind` is its stable key, independent of `name`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConfig {
    pub id: i64,
    pub config_set_id: i64,
    pub kind: String,
    pub name: String,
    pub detect_ready: bool,
    pub mode: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<RunCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetDetail {
    #[serde(flatten)]
    pub config_set: ConfigSet,
    #[serde(deserialize_with = "null_default")]
    pub run_configs: Vec<RunConfig>,
    #[serde(deserialize_with = "null_default")]
    pub env_vars: Vec<EnvVar>,
    #[serde(deserialize_with = "null_default")]
    pub templates: Vec<Template>,
    pub dev_config: Option<RunConfig>,
    pub prod_config: Option<RunConfig>,
    pub build_config: Option<RunConfig>,
    pub setup_config: Option<RunConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PackageScript {
    pub name: String,
    /// The raw script value from package.json.
    pub script: String,
    /// The full command line for the detected package manager.
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PackageScripts {
    pub has_package_json: bool,
    pub package_manager: String,
    #[serde(deserialize_with = "null_default")]
    pub scripts: Vec<PackageScript>,
}

/// Which parts to copy from another config set. Each selector is free-form
/// JSON (`true`, a list of keys, ...) interpreted by the daemon.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CopyParts {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_configs: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub templates: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prod: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub setup: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadyUrlPattern {
    pub id: i64,
    pub key: Option<String>,
    pub label: String,
    pub pattern: String,
    pub flags: String,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessState {
    pub command_id: i64,
    pub label: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i64>,
    pub pid: Option<i64>,
    #[serde(deserialize_with = "null_default")]
    pub urls: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct StatusEvent {
    pub config_name: String,
    pub detect_ready: bool,
    #[serde(rename = "type")]
    pub event_type: String,
    pub session_id: String,
    pub app_id: i64,
    /// What the session executes: "dev", "prod", "build" or "setup" (empty
    /// before any).
    pub kind: String,
    /// The root of the git worktree the session runs in; empty when it runs in
    /// the app's own project path.
    #[serde(skip_serializing_if = "is_default")]
    pub worktree: String,
    /// The config set the session runs with.
    #[serde(skip_serializing_if = "is_default")]
    pub config_set_id: i64,
    pub running: bool,
    #[serde(deserialize_with = "null_default")]
    pub processes: Vec<ProcessState>,
    #[serde(skip_serializing_if = "is_default")]
    pub error: String,
    pub ts: i64,
    /// The session runs with temporary changes (`runner.start` overrides) that
    /// were never written to the config set.
    #[serde(skip_serializing_if = "is_default")]
    pub temporary: bool,
    /// The variables changed for this run only (keys, never values).
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_default"
    )]
    pub overridden_keys: Vec<String>,
}

/// A temporary change to one variable for a single run: a new `value`, or
/// the option `selected` (a label) of a choice variable. `add` allows a key
/// the config set does not have.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunVarOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub add: bool,
}

/// Commands that replace the run configuration's commands for one run.
/// An empty `mode` keeps the configuration's mode (sequential when there is
/// no configuration).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunCommandsOverride {
    #[serde(skip_serializing_if = "is_default")]
    pub mode: String,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<RunCommandInput>,
}

/// Temporary changes applied on top of a config set for one run. They are
/// layered last over the set's variables and the env script output, before
/// the templates are filled, and are never written to the database.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunOverrides {
    #[serde(
        skip_serializing_if = "std::collections::BTreeMap::is_empty",
        deserialize_with = "null_default"
    )]
    pub vars: std::collections::BTreeMap<String, RunVarOverride>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<RunCommandsOverride>,
}

impl RunOverrides {
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty() && self.commands.is_none()
    }
}

/// A chunk of terminal output of one run command. `data` is the raw bytes
/// (escape sequences included) base64-encoded; `offset` is the number of bytes
/// the command had produced before this chunk, so a UI that also loaded
/// `RunnerOutput` can drop what it already has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LogEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(skip_serializing_if = "is_default")]
    pub app_id: i64,
    pub command_id: i64,
    pub offset: i64,
    pub data: String,
    pub ts: i64,
}

/// The recent terminal output of one run command (base64), up to `end`, the
/// total number of bytes produced so far.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunnerOutput {
    pub session_id: String,
    pub data: String,
    pub end: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListeningProcess {
    pub port: i64,
    pub pid: i64,
    pub name: String,
}

/// A code editor installed on this machine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editor {
    pub id: String,
    pub name: String,
}

/// Go's `types.Ok`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OkResult {
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortsListResult {
    pub min: i64,
    pub max: i64,
    #[serde(deserialize_with = "null_default")]
    pub processes: Vec<ListeningProcess>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PortsKillResult {
    pub ok: bool,
    pub pid: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ValidatePathResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub error: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PickFolderResult {
    pub cancelled: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PickFileResult {
    pub cancelled: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub relative_path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadAppFileResult {
    pub ok: bool,
    pub content: String,
    pub relative_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportTemplateResult {
    pub id: i64,
    pub file_path: String,
    pub created: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportEnvResult {
    pub cancelled: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub format: String,
    #[serde(skip_serializing_if = "is_default")]
    pub imported: i64,
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub vars: Vec<EnvVar>,
    pub template: Option<ImportTemplateResult>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunCommandInput {
    pub label: Option<String>,
    pub command: String,
}

/// `color` is a "#rrggbb" hex string. `logo_data` is a PNG, JPEG or GIF image
/// as base64 (bare or a data URL): omitted keeps the current logo, an empty
/// string removes it, data replaces it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceCreateInput {
    pub name: String,
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_data: Option<String>,
}

/// On update, an empty `color` clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceUpdateInput {
    pub name: Option<String>,
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub logo_data: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppCreateInput {
    pub name: String,
    pub project_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppUpdateInput {
    pub name: Option<String>,
    pub project_path: Option<String>,
    /// Sets the app's "Start all" exclusion; `None` keeps it.
    pub exclude_from_start_all: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetUpdateInput {
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetCreateInput {
    pub name: String,
    pub copy_from_id: Option<i64>,
    pub activate: Option<bool>,
    pub parts: Option<CopyParts>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConfigSetActivateResult {
    pub id: i64,
    pub app_id: i64,
    pub name: String,
    pub app: App,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvVarCreateInput {
    pub key: String,
    pub value: Option<String>,
    pub private: Option<bool>,
    pub options: Option<Vec<EnvVarOption>>,
    pub selected: Option<String>,
}

/// Changes a variable. `options` replaces the whole list (an empty list turns
/// the variable back into a plain value); `selected` picks the option in use
/// (the first when empty or when options change and it is gone). `value` on a
/// variable with options edits the selected option.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EnvVarUpdateInput {
    pub key: Option<String>,
    pub value: Option<String>,
    pub private: Option<bool>,
    pub options: Option<Vec<EnvVarOption>>,
    pub selected: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateCreateInput {
    pub file_path: String,
    pub content: Option<String>,
    pub private: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateUpdateInput {
    pub file_path: Option<String>,
    pub content: Option<String>,
    pub private: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunConfigSaveInput {
    pub name: Option<String>,
    pub detect_ready: Option<bool>,
    pub mode: Option<String>,
    /// `None` (omitted or `null`) keeps the stored commands; `Some(vec![])`
    /// deletes them all.
    pub commands: Option<Vec<RunCommandInput>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadyUrlPatternCreateInput {
    pub label: String,
    pub pattern: String,
    pub flags: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadyUrlPatternUpdateInput {
    pub label: Option<String>,
    pub pattern: Option<String>,
    pub flags: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsSetInput {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FsPickFolderInput {
    #[serde(rename = "startDir")]
    pub start_dir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FsPickFileInput {
    #[serde(rename = "startDir")]
    pub start_dir: Option<String>,
    #[serde(rename = "appId")]
    pub app_id: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAIEnvUpsert {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAIEnvPatch {
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub upsert: Vec<AppAIEnvUpsert>,
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub delete: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAITemplatePatch {
    pub file_path: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAIRunCommand {
    pub label: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAIRunPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// `None` keeps the current commands; `Some(vec![])` clears them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commands: Option<Vec<AppAIRunCommand>>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppAIPatch {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<AppAIEnvPatch>,
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub templates: Vec<AppAITemplatePatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev: Option<AppAIRunPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prod: Option<AppAIRunPatch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<AppAIRunPatch>,
}

/// One entry of `git worktree list`. `main` is the repository's main worktree;
/// `current` is the one the app's project path is in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitWorktree {
    pub path: String,
    pub head: String,
    pub branch: String,
    pub detached: bool,
    pub bare: bool,
    pub locked: bool,
    pub prunable: bool,
    pub main: bool,
    pub current: bool,
    /// The worktree's own shared paths, chosen when it was added (empty: it
    /// uses the app's).
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub shared_links: Vec<String>,
}

/// One local branch. `worktree` is the path of the worktree that has it
/// checked out ("" when none does), which blocks deleting it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitLocalBranch {
    pub name: String,
    pub head: String,
    pub subject: String,
    pub upstream: String,
    /// The upstream branch no longer exists on the remote.
    pub gone: bool,
    pub ahead: i64,
    pub behind: i64,
    pub worktree: String,
    /// The tip commit's time in Unix seconds.
    pub date: i64,
}

/// The git state of an app's project path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitInfo {
    pub is_repo: bool,
    #[serde(deserialize_with = "null_default")]
    pub worktrees: Vec<GitWorktree>,
    #[serde(deserialize_with = "null_default")]
    pub branches: Vec<String>,
    #[serde(deserialize_with = "null_default")]
    pub local_branches: Vec<GitLocalBranch>,
}

/// Creates a worktree. `path` is optional (default: a sibling of the main
/// worktree) and relative paths are taken from the project path. `new_branch`
/// creates `branch` from `base` (default HEAD); otherwise `branch` must exist.
/// `link_shared` links the shared worktree paths into the new worktree.
/// `links`, when set, replaces the app's shared paths for this worktree only.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitWorktreeAddInput {
    pub path: String,
    pub branch: String,
    pub new_branch: bool,
    pub base: String,
    pub link_shared: bool,
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub links: Vec<String>,
}

/// A `git pull` in the worktree at `path`. `conflicts` lists the absolute
/// paths of files left with merge conflicts (the pull then stopped midway and
/// `output` holds git's message); it is empty after a clean pull.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitPullResult {
    pub output: String,
    pub path: String,
    #[serde(deserialize_with = "null_default")]
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitOutput {
    pub output: String,
}

/// The new worktree. `links` holds the shared paths it tried to link (empty
/// without `link_shared` or when the app has none).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitWorktreeAddResult {
    pub path: String,
    #[serde(deserialize_with = "null_default")]
    pub links: Vec<WorktreeLinkState>,
}

/// One shared path of an app in one worktree. `path` is relative to the app
/// folder; `state` is one of the `services.Link*` values.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorktreeLinkState {
    pub path: String,
    pub state: String,
    #[serde(skip_serializing_if = "is_default")]
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlueprintCommand {
    pub label: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blueprint {
    pub id: i64,
    pub name: String,
    pub description: String,
    /// An example app name the new-app dialog starts with.
    pub sample_name: String,
    pub create_folder: bool,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<BlueprintCommand>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlueprintInput {
    pub name: String,
    pub description: String,
    pub sample_name: String,
    pub create_folder: bool,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<BlueprintCommand>,
}

/// Starts a blueprint run. `run_id` is chosen by the UI so it can filter
/// `blueprintEvent` logs and cancel the run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlueprintRunInput {
    pub run_id: String,
    pub blueprint_id: i64,
    /// The workspace the new app is added to.
    pub workspace_id: i64,
    pub name: String,
    pub parent_path: String,
    pub folder_name: String,
    pub create_folder: bool,
    /// Pauses the run when a command fails and waits for `blueprints.resolve`
    /// ("skip" or "abort"); otherwise a failure stops the run.
    pub ask_on_error: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlueprintRunResult {
    pub app: App,
    #[serde(skip_serializing_if = "is_default")]
    pub warning: String,
}

/// Either terminal output (`stream` "data", `data` holds the base64 bytes) or
/// a failed command waiting for an answer (`stream` "failed", `text` holds the
/// message).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BlueprintLogEvent {
    pub run_id: String,
    pub stream: String,
    pub text: String,
    pub data: String,
    pub ts: i64,
}

/// Asks for content to be rendered with a config set's env.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateRenderInput {
    pub config_set_id: i64,
    pub content: String,
}

/// A template rendered the way a run would write it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TemplateRenderResult {
    pub content: String,
}
