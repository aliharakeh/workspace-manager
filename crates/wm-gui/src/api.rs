//! The typed daemon API the UI calls (port of `frontend/host.ts` over the
//! Wails-bound methods of `gui/bind.go`).
//!
//! Every function mirrors one `bind.go` method and sends the exact JSON keys
//! `bind.go` sends (`workspaceID`, `appID`, `id`, `body`, ...), so the daemon
//! sees the same requests as from the Go GUI. Namespaces follow `host.ts`:
//!
//! ```ignore
//! let list = api.workspaces().list().await?;
//! api.apps().reorder(ws_id, ids).await?;
//! ```
//!
//! Methods the Go GUI runs in its own process (git, file dialogs, URL
//! opening) are either implemented on GPUI (the pickers, see [`fs`]) or are
//! stubs returning an `unavailable` error until Phase 4 ports them (git).
//! Like `bind.go`, a few calls swallow errors by design (`runner.status`,
//! `runner.output`, `apps.editors`, `runner.resize`, `blueprints.resolve`,
//! `blueprints.resize`, `blueprints.cancel`); they are documented below.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use gpui::{App as GpuiApp, AsyncApp};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use wm_api::Kind;
use wm_api::methods as m;
use wm_api::types as t;

use crate::link::Link;

/// A failed call. `kind` is the daemon's error kind (`Failed` for transport
/// problems); `message` is what a toast shows.
#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    pub kind: Kind,
    pub message: String,
}

impl ApiError {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// For GUI-process operations that are not ported yet.
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(Kind::Unavailable, message)
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        let kind = e
            .downcast_ref::<wm_rpc::RpcError>()
            .map(|r| r.kind())
            .unwrap_or(Kind::Failed);
        ApiError::new(kind, e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

/// The daemon API. Cheap to clone; hand it to async blocks.
#[derive(Clone)]
pub struct Api {
    link: Link,
}

impl Api {
    pub fn new(link: Link) -> Self {
        Self { link }
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    /// Calls a method by name. Panels normally use the typed namespaces;
    /// this is the escape hatch for a method with no wrapper yet.
    pub async fn call<R, P>(&self, method: &'static str, params: P) -> Result<R>
    where
        R: DeserializeOwned + Send + 'static,
        P: Serialize,
    {
        // Serialize first, so borrowed parameters can be sent.
        let params = serde_json::to_value(params)
            .map_err(|e| ApiError::new(Kind::Invalid, e.to_string()))?;
        self.link
            .call::<R, Value>(method, params)
            .await
            .map_err(Into::into)
    }

    pub fn notes(&self) -> Notes {
        Notes(self.clone())
    }
    pub fn env_provider(&self) -> EnvProvider {
        EnvProvider(self.clone())
    }
    pub fn workspaces(&self) -> Workspaces {
        Workspaces(self.clone())
    }
    pub fn apps(&self) -> Apps {
        Apps(self.clone())
    }
    pub fn blueprints(&self) -> Blueprints {
        Blueprints(self.clone())
    }
    pub fn config_sets(&self) -> ConfigSets {
        ConfigSets(self.clone())
    }
    pub fn shared_sets(&self) -> SharedSets {
        SharedSets(self.clone())
    }
    pub fn env_vars(&self) -> EnvVars {
        EnvVars(self.clone())
    }
    pub fn templates(&self) -> Templates {
        Templates(self.clone())
    }
    pub fn package_scripts(&self) -> PackageScripts {
        PackageScripts(self.clone())
    }
    pub fn run_config(&self) -> RunConfig {
        RunConfig(self.clone())
    }
    pub fn runner(&self) -> Runner {
        Runner(self.clone())
    }
    pub fn git(&self) -> Git {
        Git(self.clone())
    }
    pub fn ports(&self) -> Ports {
        Ports(self.clone())
    }
    pub fn ready_url_patterns(&self) -> ReadyUrlPatterns {
        ReadyUrlPatterns(self.clone())
    }
    pub fn settings(&self) -> Settings {
        Settings(self.clone())
    }
    pub fn fs(&self) -> Fs {
        Fs(self.clone())
    }
}

// ---------------------------------------------------------------------------
// notes

pub struct Notes(Api);

impl Notes {
    pub async fn list(&self, app_id: i64) -> Result<Vec<t::Note>> {
        self.0.call(m::NOTES_LIST, json!({"appID": app_id})).await
    }
    pub async fn save(&self, app_id: i64, id: i64, body: &t::NoteSaveInput) -> Result<t::Note> {
        self.0
            .call(
                m::NOTES_SAVE,
                json!({"appID": app_id, "id": id, "body": body}),
            )
            .await
    }
    pub async fn delete(&self, app_id: i64, id: i64) -> Result<t::OkResult> {
        self.0
            .call(m::NOTES_DELETE, json!({"appID": app_id, "id": id}))
            .await
    }
    /// The note's image as a data URL ("" for none).
    pub async fn image(&self, app_id: i64, id: i64) -> Result<String> {
        self.0
            .call(m::NOTES_IMAGE, json!({"appID": app_id, "id": id}))
            .await
    }
}

// ---------------------------------------------------------------------------
// env provider

pub struct EnvProvider(Api);

impl EnvProvider {
    pub async fn run(&self, shared: bool, id: i64) -> Result<t::OkResult> {
        self.0
            .call(m::ENV_PROVIDER_RUN, json!({"shared": shared, "id": id}))
            .await
    }
    pub async fn stop(&self) -> Result<t::OkResult> {
        self.0.call(m::ENV_PROVIDER_STOP, json!({})).await
    }
    pub async fn get(&self, shared: bool, id: i64) -> Result<t::EnvProvider> {
        self.0
            .call(m::ENV_PROVIDER_GET, json!({"shared": shared, "id": id}))
            .await
    }
    pub async fn save(&self, shared: bool, id: i64, body: &t::EnvProvider) -> Result<t::OkResult> {
        self.0
            .call(
                m::ENV_PROVIDER_SAVE,
                json!({"shared": shared, "id": id, "body": body}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// workspaces

pub struct Workspaces(Api);

impl Workspaces {
    pub async fn list(&self) -> Result<Vec<t::Workspace>> {
        self.0.call(m::WORKSPACES_LIST, Value::Null).await
    }
    /// `logo_data`: base64 image or data URL; "" removes the logo, `None`
    /// keeps it.
    pub async fn create(&self, body: &t::WorkspaceCreateInput) -> Result<t::Workspace> {
        self.0.call(m::WORKSPACES_CREATE, body).await
    }
    pub async fn update(&self, id: i64, body: &t::WorkspaceUpdateInput) -> Result<t::Workspace> {
        self.0
            .call(m::WORKSPACES_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::WORKSPACES_DELETE, json!({"id": id})).await
    }
    /// The workspace's logo as a data URL ("" for none).
    pub async fn logo(&self, id: i64) -> Result<String> {
        self.0.call(m::WORKSPACES_LOGO, json!({"id": id})).await
    }
    /// Saves the order of all workspaces; `ids` lists every one of them.
    pub async fn reorder(&self, ids: &[i64]) -> Result<t::OkResult> {
        self.0
            .call(m::WORKSPACES_REORDER, json!({"ids": ids}))
            .await
    }
    pub async fn set_pinned(&self, id: i64, pinned: bool) -> Result<t::Workspace> {
        self.0
            .call(
                m::WORKSPACES_SET_PINNED,
                json!({"id": id, "pinned": pinned}),
            )
            .await
    }
    /// A workspace's bundle without writing a file.
    pub async fn export(
        &self,
        id: i64,
        options: &t::WorkspaceExportOptions,
    ) -> Result<t::WorkspaceBundle> {
        self.0
            .call(m::WORKSPACES_EXPORT, json!({"id": id, "options": options}))
            .await
    }
    /// Creates a workspace from a bundle; with `options.dry_run` only previews.
    pub async fn import(
        &self,
        bundle: &t::WorkspaceBundle,
        options: &t::WorkspaceImportOptions,
    ) -> Result<t::WorkspaceImportResult> {
        self.0
            .call(
                m::WORKSPACES_IMPORT,
                json!({"bundle": bundle, "options": options}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// apps

pub struct Apps(Api);

impl Apps {
    pub async fn list(&self, workspace_id: i64) -> Result<Vec<t::App>> {
        self.0
            .call(m::APPS_LIST, json!({"workspaceID": workspace_id}))
            .await
    }
    pub async fn get(&self, id: i64) -> Result<t::App> {
        self.0.call(m::APPS_GET, json!({"id": id})).await
    }
    pub async fn create(&self, workspace_id: i64, body: &t::AppCreateInput) -> Result<t::App> {
        self.0
            .call(
                m::APPS_CREATE,
                json!({"workspaceID": workspace_id, "body": body}),
            )
            .await
    }
    pub async fn update(&self, id: i64, body: &t::AppUpdateInput) -> Result<t::App> {
        self.0
            .call(m::APPS_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    /// Saves the order of a workspace's apps; `ids` lists all of them.
    pub async fn reorder(&self, workspace_id: i64, ids: &[i64]) -> Result<t::OkResult> {
        self.0
            .call(
                m::APPS_REORDER,
                json!({"workspaceID": workspace_id, "ids": ids}),
            )
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::APPS_DELETE, json!({"id": id})).await
    }
    pub async fn open_folder(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::APPS_OPEN_FOLDER, json!({"id": id})).await
    }
    /// The code editors installed here. Like `bind.go`, an error is an empty
    /// list.
    pub async fn editors(&self) -> Vec<t::Editor> {
        self.0
            .call::<Vec<t::Editor>, _>(m::APPS_EDITORS, Value::Null)
            .await
            .unwrap_or_default()
    }
    pub async fn open_in_editor(&self, id: i64, editor: &str) -> Result<t::OkResult> {
        self.0
            .call(m::APPS_OPEN_IN_EDITOR, json!({"id": id, "editor": editor}))
            .await
    }
}

// ---------------------------------------------------------------------------
// blueprints

pub struct Blueprints(Api);

impl Blueprints {
    pub async fn list(&self) -> Result<Vec<t::Blueprint>> {
        self.0.call(m::BLUEPRINTS_LIST, Value::Null).await
    }
    pub async fn create(&self, body: &t::BlueprintInput) -> Result<t::Blueprint> {
        self.0.call(m::BLUEPRINTS_CREATE, body).await
    }
    pub async fn update(&self, id: i64, body: &t::BlueprintInput) -> Result<t::Blueprint> {
        self.0
            .call(m::BLUEPRINTS_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::BLUEPRINTS_DELETE, json!({"id": id})).await
    }
    /// Runs a blueprint to completion (logs stream as `blueprintEvent`s) and
    /// returns the created app.
    pub async fn create_app(&self, body: &t::BlueprintRunInput) -> Result<t::BlueprintRunResult> {
        self.0.call(m::BLUEPRINTS_CREATE_APP, body).await
    }
    /// Answers a run that paused on a failed command: "skip" or "abort".
    /// Errors are ignored, as in `bind.go`.
    pub async fn resolve(&self, run_id: &str, action: &str) -> t::OkResult {
        self.0
            .call(
                m::BLUEPRINTS_RESOLVE,
                json!({"runID": run_id, "action": action}),
            )
            .await
            .unwrap_or_default()
    }
    /// Writes keystrokes to the terminal of the command a run executes.
    pub async fn send_input(&self, run_id: &str, data: &str) -> Result<t::OkResult> {
        self.0
            .call(
                m::BLUEPRINTS_SEND_INPUT,
                json!({"runID": run_id, "data": data}),
            )
            .await
    }
    /// Sets the size of a run's terminal. Errors are ignored.
    pub async fn resize(&self, run_id: &str, cols: u16, rows: u16) -> t::OkResult {
        self.0
            .call(
                m::BLUEPRINTS_RESIZE,
                json!({"runID": run_id, "cols": cols, "rows": rows}),
            )
            .await
            .unwrap_or_default()
    }
    /// Errors are ignored.
    pub async fn cancel(&self, run_id: &str) -> t::OkResult {
        self.0
            .call(m::BLUEPRINTS_CANCEL, json!({"runID": run_id}))
            .await
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// config sets

pub struct ConfigSets(Api);

impl ConfigSets {
    pub async fn list(&self, app_id: i64) -> Result<Vec<t::ConfigSet>> {
        self.0
            .call(m::CONFIG_SETS_LIST, json!({"appID": app_id}))
            .await
    }
    pub async fn detail(&self, id: i64) -> Result<t::ConfigSetDetail> {
        self.0.call(m::CONFIG_SETS_DETAIL, json!({"id": id})).await
    }
    pub async fn create(
        &self,
        app_id: i64,
        body: &t::ConfigSetCreateInput,
    ) -> Result<t::ConfigSet> {
        self.0
            .call(
                m::CONFIG_SETS_CREATE,
                json!({"appID": app_id, "body": body}),
            )
            .await
    }
    pub async fn update(&self, id: i64, name: &str) -> Result<t::ConfigSet> {
        self.0
            .call(
                m::CONFIG_SETS_UPDATE,
                json!({"id": id, "body": {"name": name}}),
            )
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::CONFIG_SETS_DELETE, json!({"id": id})).await
    }
    pub async fn activate(&self, id: i64) -> Result<t::ConfigSetActivateResult> {
        self.0
            .call(m::CONFIG_SETS_ACTIVATE, json!({"id": id}))
            .await
    }
    /// Diffs two config sets of the same app.
    pub async fn compare(&self, left_id: i64, right_id: i64) -> Result<t::ConfigSetCompare> {
        self.0
            .call(
                m::CONFIG_SETS_COMPARE,
                json!({"leftID": left_id, "rightID": right_id}),
            )
            .await
    }
    pub async fn copy_from(
        &self,
        id: i64,
        source_id: i64,
        parts: Option<&t::CopyParts>,
    ) -> Result<t::ConfigSet> {
        // `host.ts` sends `{}` when no parts are chosen.
        let parts = parts.cloned().unwrap_or_default();
        self.0
            .call(
                m::CONFIG_SETS_COPY_FROM,
                json!({"id": id, "sourceID": source_id, "parts": parts}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// shared config

/// Workspace shared config: sets a workspace owns that app config sets link to.
pub struct SharedSets(Api);

impl SharedSets {
    pub async fn list(&self, workspace_id: i64) -> Result<Vec<t::SharedSet>> {
        self.0
            .call(m::SHARED_SETS_LIST, json!({"workspaceID": workspace_id}))
            .await
    }
    pub async fn get(&self, id: i64) -> Result<t::SharedSetDetail> {
        self.0.call(m::SHARED_SETS_GET, json!({"id": id})).await
    }
    pub async fn create(&self, workspace_id: i64, name: &str) -> Result<t::SharedSet> {
        self.0
            .call(
                m::SHARED_SETS_CREATE,
                json!({"workspaceID": workspace_id, "name": name}),
            )
            .await
    }
    pub async fn rename(&self, id: i64, name: &str) -> Result<t::SharedSet> {
        self.0
            .call(m::SHARED_SETS_RENAME, json!({"id": id, "name": name}))
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::SHARED_SETS_DELETE, json!({"id": id})).await
    }
    pub async fn create_var(
        &self,
        set_id: i64,
        body: &t::EnvVarCreateInput,
    ) -> Result<t::SharedEnvVar> {
        self.0
            .call(
                m::SHARED_VARS_CREATE,
                json!({"setID": set_id, "body": body}),
            )
            .await
    }
    pub async fn update_var(
        &self,
        id: i64,
        body: &t::EnvVarUpdateInput,
    ) -> Result<t::SharedEnvVar> {
        self.0
            .call(m::SHARED_VARS_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    pub async fn delete_var(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::SHARED_VARS_DELETE, json!({"id": id})).await
    }
    /// Links an app config set to a shared set, taking all of its variables.
    pub async fn link(
        &self,
        config_set_id: i64,
        body: &t::SharedLinkInput,
    ) -> Result<t::ConfigSet> {
        self.0
            .call(
                m::CONFIG_SETS_LINK_SHARED,
                json!({"id": config_set_id, "body": body}),
            )
            .await
    }
    /// Adds shared variables that appeared since linking to every linked
    /// config set (runs no script).
    pub async fn refresh(&self) -> Result<t::OkResult> {
        self.0.call(m::SHARED_LINKS_REFRESH, json!({})).await
    }
    /// Stops sharing; with `keep` the shared variables stay as the app's own.
    pub async fn unlink(&self, config_set_id: i64, keep: bool) -> Result<t::ConfigSet> {
        self.0
            .call(
                m::CONFIG_SETS_UNLINK_SHARED,
                json!({"id": config_set_id, "keep": keep}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// env vars, templates, package scripts, run configurations

pub struct EnvVars(Api);

impl EnvVars {
    pub async fn list(&self, app_id: i64) -> Result<Vec<t::EnvVar>> {
        self.0
            .call(m::ENV_VARS_LIST, json!({"appID": app_id}))
            .await
    }
    pub async fn create(&self, app_id: i64, body: &t::EnvVarCreateInput) -> Result<t::EnvVar> {
        self.0
            .call(m::ENV_VARS_CREATE, json!({"appID": app_id, "body": body}))
            .await
    }
    pub async fn update(&self, id: i64, body: &t::EnvVarUpdateInput) -> Result<t::EnvVar> {
        self.0
            .call(m::ENV_VARS_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::ENV_VARS_DELETE, json!({"id": id})).await
    }
    /// The daemon half of `EnvVarsImport`: imports `path` into the app's
    /// active config set. Use [`Fs::pick_file`] first, as `bind.go` does.
    pub async fn import_path(&self, app_id: i64, path: &str) -> Result<t::ImportEnvResult> {
        self.0
            .call(m::ENV_VARS_IMPORT, json!({"appID": app_id, "path": path}))
            .await
    }
}

pub struct Templates(Api);

impl Templates {
    pub async fn list(&self, app_id: i64) -> Result<Vec<t::Template>> {
        self.0
            .call(m::TEMPLATES_LIST, json!({"appID": app_id}))
            .await
    }
    pub async fn create(&self, app_id: i64, body: &t::TemplateCreateInput) -> Result<t::Template> {
        self.0
            .call(m::TEMPLATES_CREATE, json!({"appID": app_id, "body": body}))
            .await
    }
    pub async fn update(&self, id: i64, body: &t::TemplateUpdateInput) -> Result<t::Template> {
        self.0
            .call(m::TEMPLATES_UPDATE, json!({"id": id, "body": body}))
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0.call(m::TEMPLATES_DELETE, json!({"id": id})).await
    }
    /// Renders `content` with a config set's env, as a run would write it.
    /// (The React app rendered locally with Handlebars.js; the Rust daemon
    /// offers `templates.render` for this.)
    pub async fn render(
        &self,
        config_set_id: i64,
        content: &str,
    ) -> Result<t::TemplateRenderResult> {
        self.0
            .call(
                m::TEMPLATES_RENDER,
                json!({"config_set_id": config_set_id, "content": content}),
            )
            .await
    }
}

pub struct PackageScripts(Api);

impl PackageScripts {
    pub async fn list(&self, app_id: i64) -> Result<t::PackageScripts> {
        self.0
            .call(m::PACKAGE_SCRIPTS_LIST, json!({"appID": app_id}))
            .await
    }
}

/// The active config set's named run configurations, by stable key.
pub struct RunConfig(Api);

impl RunConfig {
    /// `config_set_id` 0 means the app's active set.
    pub async fn list(&self, app_id: i64, config_set_id: i64) -> Result<Vec<t::RunConfig>> {
        self.0
            .call(
                m::RUN_CONFIG_LIST,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn delete(&self, app_id: i64, kind: &str) -> Result<t::OkResult> {
        self.0
            .call(m::RUN_CONFIG_DELETE, json!({"appID": app_id, "kind": kind}))
            .await
    }
    pub async fn get(&self, app_id: i64, kind: &str) -> Result<t::RunConfig> {
        self.0
            .call(m::RUN_CONFIG_GET, json!({"appID": app_id, "kind": kind}))
            .await
    }
    pub async fn save(
        &self,
        app_id: i64,
        kind: &str,
        body: &t::RunConfigSaveInput,
    ) -> Result<t::RunConfig> {
        self.0
            .call(
                m::RUN_CONFIG_SAVE,
                json!({"appID": app_id, "kind": kind, "body": body}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// runner

pub struct Runner(Api);

impl Runner {
    /// Starts the run configuration `kind` (`config_set_id` 0: the active set).
    pub async fn start(
        &self,
        app_id: i64,
        kind: &str,
        config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_START,
                json!({"appID": app_id, "kind": kind, "configSetID": config_set_id}),
            )
            .await
    }
    /// The app's current session. Like `bind.go`, an error is an empty status
    /// for the app.
    pub async fn status(&self, app_id: i64) -> t::StatusEvent {
        self.0
            .call(m::RUNNER_STATUS, json!({"appID": app_id}))
            .await
            .unwrap_or_else(|_| t::StatusEvent {
                app_id,
                ..Default::default()
            })
    }
    pub async fn workspace_status(&self, workspace_id: i64) -> Result<Vec<t::StatusEvent>> {
        self.0
            .call(
                m::RUNNER_WORKSPACE_STATUS,
                json!({"workspaceID": workspace_id}),
            )
            .await
    }
    /// Recent terminal output of one command (so a terminal opened late can
    /// catch up). Like `bind.go`, an error is an empty output.
    pub async fn output(&self, app_id: i64, command_id: i64) -> t::RunnerOutput {
        self.0
            .call(
                m::RUNNER_OUTPUT,
                json!({"appID": app_id, "commandID": command_id}),
            )
            .await
            .unwrap_or_default()
    }
    /// Sets the terminal size of a running command. Errors are ignored.
    pub async fn resize(&self, app_id: i64, command_id: i64, cols: u16, rows: u16) {
        let _: Result<t::OkResult> = self
            .0
            .call(
                m::RUNNER_RESIZE,
                json!({"appID": app_id, "commandID": command_id, "cols": cols, "rows": rows}),
            )
            .await;
    }
    pub async fn run(&self, app_id: i64, config_set_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_RUN,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn dev(&self, app_id: i64, config_set_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_DEV,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn prod(&self, app_id: i64, config_set_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_PROD,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn build(&self, app_id: i64, config_set_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_BUILD,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn setup(&self, app_id: i64, config_set_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_SETUP,
                json!({"appID": app_id, "configSetID": config_set_id}),
            )
            .await
    }
    pub async fn stop(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.0.call(m::RUNNER_STOP, json!({"appID": app_id})).await
    }
    pub async fn reload(&self, app_id: i64) -> Result<t::StatusEvent> {
        self.0
            .call(m::RUNNER_RELOAD, json!({"appID": app_id}))
            .await
    }
    pub async fn diagnostics(&self, query: &t::DiagnosticsQuery) -> Result<t::DiagnosticsResult> {
        self.0.call(m::RUNNER_DIAGNOSTICS, query).await
    }
    /// Starts the dev run of the workspace's apps (skipping the running,
    /// excluded and flagged ones) and reports what happened to each.
    pub async fn start_workspace(
        &self,
        workspace_id: i64,
        exclude_app_ids: &[i64],
        sequential: bool,
    ) -> Result<t::WorkspaceRunResult> {
        self.0
            .call(
                m::RUNNER_START_WORKSPACE,
                json!({
                    "workspaceID": workspace_id,
                    "excludeAppIds": exclude_app_ids,
                    "sequential": sequential,
                }),
            )
            .await
    }
    pub async fn stop_workspace(
        &self,
        workspace_id: i64,
        exclude_app_ids: &[i64],
    ) -> Result<t::WorkspaceRunResult> {
        self.0
            .call(
                m::RUNNER_STOP_WORKSPACE,
                json!({"workspaceID": workspace_id, "excludeAppIds": exclude_app_ids}),
            )
            .await
    }
    /// `gitBackend.StartIn`: runs the configuration in another folder (a git
    /// worktree). GUI-only on the daemon.
    pub async fn start_in(
        &self,
        app_id: i64,
        kind: &str,
        dir: &str,
        worktree: &str,
        config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        self.0
            .call(
                m::RUNNER_START_IN,
                json!({
                    "appID": app_id, "kind": kind, "dir": dir,
                    "worktree": worktree, "configSetID": config_set_id,
                }),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// git (GUI process only in the Go app)

/// Git and worktrees run in the GUI process in the Go app (`gui/git`). Until
/// Phase 4 ports them to `wm-git`, every operation here fails with an
/// `unavailable` error. Only the two shared-path calls go to the daemon.
///
/// TODO(Phase 4, row 8): replace the stubs with the `wm-git` calls.
pub struct Git(Api);

fn git_unavailable<T>() -> Result<T> {
    Err(ApiError::unavailable(
        "Git is not available yet in the Rust app (Phase 4, row 8: wm-git)",
    ))
}

impl Git {
    pub async fn info(&self, _app_id: i64) -> Result<t::GitInfo> {
        git_unavailable()
    }
    pub async fn fetch_all(&self, _app_id: i64) -> Result<t::GitOutput> {
        git_unavailable()
    }
    /// Creates a local branch at `base` (empty: HEAD) without checking it out.
    pub async fn branch_create(
        &self,
        _app_id: i64,
        _name: &str,
        _base: &str,
    ) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn branch_checkout(&self, _app_id: i64, _name: &str) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn branch_pull(&self, _app_id: i64, _name: &str) -> Result<t::GitPullResult> {
        git_unavailable()
    }
    pub async fn branch_push(
        &self,
        _app_id: i64,
        _name: &str,
        _force: bool,
    ) -> Result<t::GitOutput> {
        git_unavailable()
    }
    pub async fn branch_rename(&self, _app_id: i64, _old: &str, _new: &str) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn branch_delete(
        &self,
        _app_id: i64,
        _name: &str,
        _force: bool,
    ) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn file_open_in_editor(
        &self,
        _app_id: i64,
        _file: &str,
        _editor: &str,
    ) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn worktree_add(
        &self,
        _app_id: i64,
        _body: &t::GitWorktreeAddInput,
    ) -> Result<t::GitWorktreeAddResult> {
        git_unavailable()
    }
    pub async fn worktree_remove(
        &self,
        _app_id: i64,
        _path: &str,
        _force: bool,
    ) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn worktree_prune(&self, _app_id: i64) -> Result<t::GitOutput> {
        git_unavailable()
    }
    pub async fn worktree_open_folder(&self, _app_id: i64, _path: &str) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn worktree_open_in_editor(
        &self,
        _app_id: i64,
        _path: &str,
        _editor: &str,
    ) -> Result<t::OkResult> {
        git_unavailable()
    }
    pub async fn worktree_start(
        &self,
        _app_id: i64,
        _path: &str,
        _kind: &str,
        _config_set_id: i64,
    ) -> Result<t::StatusEvent> {
        git_unavailable()
    }
    pub async fn worktree_links(
        &self,
        _app_id: i64,
        _path: &str,
        _create: bool,
    ) -> Result<Vec<t::WorktreeLinkState>> {
        git_unavailable()
    }
    /// The app's shared worktree paths (a daemon call, `worktreeLinks.get`).
    pub async fn links_get(&self, app_id: i64) -> Result<Vec<String>> {
        self.0
            .call(m::WORKTREE_LINKS_GET, json!({"appID": app_id}))
            .await
    }
    /// Replaces the app's shared worktree paths; returns them cleaned up.
    pub async fn links_save(&self, app_id: i64, paths: &[String]) -> Result<Vec<String>> {
        self.0
            .call(
                m::WORKTREE_LINKS_SAVE,
                json!({"appID": app_id, "paths": paths}),
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// ports, ready URL patterns, settings

pub struct Ports(Api);

impl Ports {
    pub async fn list(&self) -> Result<t::PortsListResult> {
        self.0.call(m::PORTS_LIST, Value::Null).await
    }
    pub async fn kill(&self, pid: i64) -> Result<t::PortsKillResult> {
        self.0.call(m::PORTS_KILL, json!({"pid": pid})).await
    }
}

pub struct ReadyUrlPatterns(Api);

impl ReadyUrlPatterns {
    pub async fn list(&self) -> Result<Vec<t::ReadyUrlPattern>> {
        self.0.call(m::READY_URL_PATTERNS_LIST, Value::Null).await
    }
    pub async fn create(&self, body: &t::ReadyUrlPatternCreateInput) -> Result<t::ReadyUrlPattern> {
        self.0.call(m::READY_URL_PATTERNS_CREATE, body).await
    }
    pub async fn update(
        &self,
        id: i64,
        body: &t::ReadyUrlPatternUpdateInput,
    ) -> Result<t::ReadyUrlPattern> {
        self.0
            .call(
                m::READY_URL_PATTERNS_UPDATE,
                json!({"id": id, "body": body}),
            )
            .await
    }
    pub async fn delete(&self, id: i64) -> Result<t::OkResult> {
        self.0
            .call(m::READY_URL_PATTERNS_DELETE, json!({"id": id}))
            .await
    }
}

pub struct Settings(Api);

impl Settings {
    pub async fn get(&self) -> Result<HashMap<String, String>> {
        self.0.call(m::SETTINGS_GET, Value::Null).await
    }
    /// Stores one setting and returns all of them.
    pub async fn set(&self, key: &str, value: &str) -> Result<HashMap<String, String>> {
        self.0
            .call(m::SETTINGS_SET, json!({"key": key, "value": value}))
            .await
    }
}

// ---------------------------------------------------------------------------
// fs and dialogs (GUI process)

/// File helpers. The Go app runs these in the GUI process; so do we. Folder
/// and file pickers use GPUI's `prompt_for_paths`, which has no start
/// directory option, so `start_dir` is accepted but unused.
pub struct Fs(Api);

impl Fs {
    /// Checks a project path without a daemon (`FsValidatePath`).
    pub fn validate_path(&self, path: &str) -> Result<t::ValidatePathResult> {
        validate_path(path)
    }

    /// Reads a file of the app's project through the daemon.
    pub async fn read_app_file(&self, app_id: i64, path: &str) -> Result<t::ReadAppFileResult> {
        self.0
            .call(m::FS_READ_APP_FILE, json!({"appID": app_id, "path": path}))
            .await
    }

    /// Asks the daemon for the app (the pickers need its project path).
    async fn project_path(&self, app_id: i64) -> Result<String> {
        Ok(self.0.apps().get(app_id).await?.project_path)
    }

    /// `FsPickFolder`: a folder picker.
    pub async fn pick_folder(
        &self,
        cx: &mut AsyncApp,
        _start_dir: Option<&str>,
    ) -> Result<t::PickFolderResult> {
        let picked = pick_paths(cx, true, false, "Select project folder").await?;
        Ok(match picked {
            None => t::PickFolderResult {
                cancelled: true,
                ..Default::default()
            },
            Some(p) => t::PickFolderResult {
                cancelled: false,
                path: p.to_string_lossy().into_owned(),
            },
        })
    }

    /// `FsPickFile`: a file picker; reads the file. With `app_id`, the file
    /// must be inside the app's project and `relative_path` is set.
    pub async fn pick_file(
        &self,
        cx: &mut AsyncApp,
        _start_dir: Option<&str>,
        app_id: Option<i64>,
    ) -> Result<t::PickFileResult> {
        let root = match app_id {
            Some(id) => Some(self.project_path(id).await?),
            None => None,
        };
        let Some(path) = pick_paths(cx, false, true, "Select template file").await? else {
            return Ok(t::PickFileResult {
                cancelled: true,
                ..Default::default()
            });
        };
        read_picked(&path, root.as_deref())
    }

    /// `FsPickAppFile`: like [`pick_file`](Self::pick_file) for an app.
    pub async fn pick_app_file(&self, cx: &mut AsyncApp, app_id: i64) -> Result<t::PickFileResult> {
        self.pick_file(cx, None, Some(app_id)).await
    }

    /// `EnvVarsImport`: picks the file here, then lets the daemon import it.
    pub async fn import_env(&self, cx: &mut AsyncApp, app_id: i64) -> Result<t::ImportEnvResult> {
        let Some(path) = pick_paths(cx, false, true, "Select template file").await? else {
            return Ok(t::ImportEnvResult {
                cancelled: true,
                ..Default::default()
            });
        };
        self.0
            .env_vars()
            .import_path(app_id, &path.to_string_lossy())
            .await
    }
}

/// `FsValidatePath`: resolves and checks a project folder.
pub fn validate_path(path: &str) -> Result<t::ValidatePathResult> {
    if path.is_empty() {
        return Err(ApiError::new(Kind::Invalid, "path is required"));
    }
    Ok(match wm_api::util::fs::validate_project_path(path) {
        Ok(resolved) => t::ValidatePathResult {
            ok: true,
            path: resolved.to_string_lossy().into_owned(),
            error: String::new(),
        },
        Err(error) => t::ValidatePathResult {
            ok: false,
            path: String::new(),
            error,
        },
    })
}

fn read_picked(path: &std::path::Path, project_root: Option<&str>) -> Result<t::PickFileResult> {
    let data = std::fs::read_to_string(path)
        .map_err(|_| ApiError::new(Kind::Failed, "Failed to read selected file"))?;
    let mut out = t::PickFileResult {
        cancelled: false,
        path: path.to_string_lossy().into_owned(),
        relative_path: String::new(),
        content: data,
    };
    if let Some(root) = project_root {
        match wm_api::util::fs::to_project_relative(std::path::Path::new(root), path) {
            Some(rel) => out.relative_path = rel,
            None => {
                return Err(ApiError::new(
                    Kind::Invalid,
                    "Selected file must be inside the app project directory",
                ));
            }
        }
    }
    Ok(out)
}

/// Shows GPUI's path prompt; `None` means the user cancelled.
async fn pick_paths(
    cx: &mut AsyncApp,
    directories: bool,
    files: bool,
    prompt: &'static str,
) -> Result<Option<PathBuf>> {
    let rx = cx.update(|cx| {
        cx.prompt_for_paths(gpui::PathPromptOptions {
            files,
            directories,
            multiple: false,
            prompt: Some(prompt.into()),
        })
    });
    match rx.await {
        Ok(Ok(Some(mut v))) => Ok(v.pop()),
        Ok(Ok(None)) => Ok(None),
        Ok(Err(e)) => Err(ApiError::new(Kind::Failed, e.to_string())),
        Err(_) => Ok(None),
    }
}

/// Largest logo file the GUI sends (the daemon accepts 1 MB, `MAX_LOGO`).
const MAX_LOGO_BYTES: u64 = 1024 * 1024;

/// A logo chosen with a file picker, as a data URL the daemon takes in
/// `logo_data`. The web app scaled any image to 128x128 in a canvas; without an
/// image codec here the file is sent as is, so it must be a PNG, JPEG or GIF of
/// at most 1 MB. `None` means the user cancelled.
pub async fn pick_logo(cx: &mut AsyncApp) -> Result<Option<String>> {
    use base64::Engine as _;
    let Some(path) = pick_paths(cx, false, true, "Choose a logo image").await? else {
        return Ok(None);
    };
    let fail = |m: &str| ApiError::new(Kind::Invalid, m.to_string());
    let meta = std::fs::metadata(&path).map_err(|e| ApiError::new(Kind::Failed, e.to_string()))?;
    if meta.len() > MAX_LOGO_BYTES {
        return Err(fail("Choose an image of 1 MB or less"));
    }
    let bytes = std::fs::read(&path).map_err(|e| ApiError::new(Kind::Failed, e.to_string()))?;
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else {
        return Err(fail("Choose a PNG, JPEG or GIF image"));
    };
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(Some(format!("data:{mime};base64,{data}")))
}

/// `WorkspaceExportToFile`: exports the bundle, asks where to save it and
/// writes it (mode 0600 where the OS has modes: a bundle may hold secrets).
pub async fn export_workspace_to_file(
    api: &Api,
    cx: &mut AsyncApp,
    id: i64,
    options: &t::WorkspaceExportOptions,
) -> Result<t::WorkspaceExportFileResult> {
    let bundle = api.workspaces().export(id, options).await?;
    let name: String = bundle
        .workspace
        .name
        .trim()
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 {
                '-'
            } else {
                c
            }
        })
        .collect();
    let name = if name.is_empty() {
        "workspace".to_string()
    } else {
        name
    };
    let suggested = format!("{name}.workspace.json");
    let dir = std::env::current_dir().unwrap_or_default();
    let rx = cx.update(|cx| cx.prompt_for_new_path(&dir, Some(&suggested)));
    let path = match rx.await {
        Ok(Ok(Some(p))) => p,
        Ok(Ok(None)) | Err(_) => {
            return Ok(t::WorkspaceExportFileResult {
                cancelled: true,
                ..Default::default()
            });
        }
        Ok(Err(e)) => return Err(ApiError::new(Kind::Failed, e.to_string())),
    };
    let mut data = serde_json::to_vec_pretty(&bundle)
        .map_err(|e| ApiError::new(Kind::Failed, e.to_string()))?;
    data.push(b'\n');
    write_private(&path, &data).map_err(|e| ApiError::new(Kind::Failed, e.to_string()))?;
    Ok(t::WorkspaceExportFileResult {
        path: path.to_string_lossy().into_owned(),
        cancelled: false,
        apps: bundle.apps.len() as i64,
        secrets: bundle.secrets,
    })
}

fn write_private(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(data)
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, data)
    }
}

/// Largest bundle file the GUI reads (`maxBundleBytes` in `gui/workspaceio.go`).
const MAX_BUNDLE_BYTES: u64 = 32 << 20;

/// `WorkspaceImportOpenFile`: shows an open dialog and reads a bundle from the
/// chosen file; the daemon validates it on import.
pub async fn open_bundle_file(cx: &mut AsyncApp) -> Result<t::WorkspaceBundleFileResult> {
    let Some(path) = pick_paths(cx, false, true, "Import workspace").await? else {
        return Ok(t::WorkspaceBundleFileResult {
            cancelled: true,
            ..Default::default()
        });
    };
    read_bundle(&path)
}

/// Reads and checks a bundle file.
pub fn read_bundle(path: &std::path::Path) -> Result<t::WorkspaceBundleFileResult> {
    let base = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let fail = |m: String| ApiError::new(Kind::Failed, m);
    let meta = std::fs::metadata(path).map_err(|e| fail(e.to_string()))?;
    if meta.len() > MAX_BUNDLE_BYTES {
        return Err(fail(format!(
            "{base} is too large to be a workspace bundle"
        )));
    }
    let data = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
    let bundle: t::WorkspaceBundle = serde_json::from_slice(&data)
        .map_err(|e| fail(format!("{base} is not a workspace bundle: {e}")))?;
    if bundle.format != t::WORKSPACE_BUNDLE_FORMAT {
        return Err(fail(format!("{base} is not a workspace bundle")));
    }
    Ok(t::WorkspaceBundleFileResult {
        path: path.to_string_lossy().into_owned(),
        cancelled: false,
        bundle: Some(bundle),
    })
}

/// `OpenExternal`: opens a URL in the default browser.
pub fn open_external(cx: &GpuiApp, url: &str) -> Result<t::OkResult> {
    let url = url.trim();
    if url.is_empty() {
        return Err(ApiError::new(Kind::Invalid, "url is required"));
    }
    cx.open_url(url);
    Ok(t::OkResult { ok: true })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    fn recording(reply: Value) -> (Api, Calls) {
        let calls: Calls = Default::default();
        let c = calls.clone();
        let link = Link::fake(move |m, p| {
            c.lock().unwrap().push((m.to_string(), p));
            Ok(reply.clone())
        });
        (Api::new(link), calls)
    }

    #[test]
    fn param_keys_match_bind_go() {
        let (api, calls) = recording(json!({"ok": true}));
        futures::executor::block_on(async {
            api.apps().reorder(3, &[2, 1]).await.unwrap();
            api.workspaces().reorder(&[5, 4]).await.unwrap();
            api.workspaces()
                .set_pinned(7, true)
                .await
                .unwrap_or_default();
            api.runner()
                .start_workspace(2, &[9], true)
                .await
                .unwrap_or_default();
            api.config_sets().compare(1, 2).await.unwrap_or_default();
            api.apps()
                .update(4, &t::AppUpdateInput::default())
                .await
                .unwrap_or_default();
        });
        let calls = calls.lock().unwrap();
        assert_eq!(calls[0].0, m::APPS_REORDER);
        assert_eq!(calls[0].1, json!({"workspaceID": 3, "ids": [2, 1]}));
        assert_eq!(calls[1].1, json!({"ids": [5, 4]}));
        assert_eq!(calls[2].1, json!({"id": 7, "pinned": true}));
        assert_eq!(
            calls[3].1,
            json!({"workspaceID": 2, "excludeAppIds": [9], "sequential": true})
        );
        assert_eq!(calls[4].1, json!({"leftID": 1, "rightID": 2}));
        assert_eq!(calls[5].1["id"], json!(4));
        assert!(calls[5].1["body"].is_object());
    }

    #[test]
    fn go_style_error_swallowing() {
        let link = Link::fake(|_, _| Err(anyhow::anyhow!("daemon down")));
        let api = Api::new(link);
        futures::executor::block_on(async {
            let st = api.runner().status(8).await;
            assert_eq!(st.app_id, 8);
            assert!(!st.running);
            assert!(api.apps().editors().await.is_empty());
            assert!(api.workspaces().list().await.is_err());
        });
    }

    #[test]
    fn git_is_unavailable_but_link_paths_reach_the_daemon() {
        let (api, calls) = recording(json!(["a"]));
        futures::executor::block_on(async {
            let err = api.git().info(1).await.unwrap_err();
            assert_eq!(err.kind, Kind::Unavailable);
            assert_eq!(api.git().links_get(1).await.unwrap(), vec!["a".to_string()]);
        });
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn validate_path_requires_a_path() {
        assert!(validate_path("").is_err());
        let dir = tempfile::tempdir().unwrap();
        let ok = validate_path(dir.path().to_str().unwrap()).unwrap();
        assert!(ok.ok);
        let missing = validate_path(dir.path().join("nope").to_str().unwrap()).unwrap();
        assert!(!missing.ok && !missing.error.is_empty());
    }
}
