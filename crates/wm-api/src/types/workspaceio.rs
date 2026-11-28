//! Workspace export and import. A bundle is plain JSON describing a workspace
//! and its apps, for moving to another machine or sharing with a teammate.

use super::{EnvProvider, EnvVarOption, is_default, null_default};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Identifies a workspace bundle file.
pub const WORKSPACE_BUNDLE_FORMAT: &str = "workspace-manager/workspace";
/// The newest layout this build reads. Version 2 added shared config; version
/// 3 adds environment providers; version 4 adds named run configurations and
/// readiness behavior. Exports use the oldest layout that carries their
/// content.
pub const WORKSPACE_BUNDLE_VERSION: i64 = 4;
/// The layout without shared config.
pub const WORKSPACE_BUNDLE_BASE_VERSION: i64 = 1;

// How secrets are handled on export. "Secret" means an env var or template
// whose private is false.

/// Drops secret env vars and templates altogether.
pub const SECRETS_EXCLUDE: &str = "exclude";
/// Keeps their keys and paths but replaces the values and contents with a
/// placeholder. This is the default.
pub const SECRETS_PLACEHOLDER: &str = "placeholder";
/// Writes the real values. Only the GUI may ask for it; an agent client gets
/// placeholder instead.
pub const SECRETS_INCLUDE: &str = "include";

/// Replaces a secret value in a bundle. Import ignores the text and relies on
/// the item's `redacted` flag.
pub const SECRET_PLACEHOLDER: &str = "<redacted>";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceExportOptions {
    /// "exclude", "placeholder" (default) or "include".
    pub secrets: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceBundle {
    pub format: String,
    pub version: i64,
    /// An RFC 3339 timestamp.
    pub exported_at: String,
    /// The mode the export actually used (an agent asking for "include" is
    /// exported as "placeholder").
    pub secrets: String,
    /// The folder app paths are relative to, on the exporting machine. Empty
    /// when the apps share no folder (their paths are absolute).
    pub source_root: String,
    pub workspace: BundleWorkspace,
    #[serde(deserialize_with = "null_default")]
    pub apps: Vec<BundleApp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleWorkspace {
    pub name: String,
    /// The workspace logo as a data URL, so a bundle carries the image itself
    /// rather than a path on the exporting machine.
    pub icon: Option<String>,
    pub color: Option<String>,
    /// The workspace's shared config sets (bundle version 2).
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub shared_sets: Vec<BundleSharedSet>,
}

/// A workspace shared config set with its variables.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleSharedSet {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_provider: Option<EnvProvider>,
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub vars: Vec<BundleEnvVar>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleApp {
    /// Identifies the app inside the bundle (import folder overrides use it).
    pub key: String,
    pub name: String,
    /// The app folder, relative to `source_root` with forward slashes ("." is
    /// the root itself), or absolute when `absolute` is true.
    pub path: String,
    #[serde(skip_serializing_if = "is_default")]
    pub absolute: bool,
    /// The name of the active config set.
    pub active_config_set: String,
    #[serde(deserialize_with = "null_default")]
    pub config_sets: Vec<BundleConfigSet>,
    /// The shared paths of the app's git worktrees.
    #[serde(deserialize_with = "null_default")]
    pub worktree_links: Vec<String>,
    /// Leaves the app out of the workspace's "Start all".
    #[serde(skip_serializing_if = "is_default")]
    pub exclude_from_start_all: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleConfigSet {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env_provider: Option<EnvProvider>,
    pub name: String,
    #[serde(deserialize_with = "null_default")]
    pub env_vars: Vec<BundleEnvVar>,
    #[serde(deserialize_with = "null_default")]
    pub templates: Vec<BundleTemplate>,
    /// Named configurations by stable key (sorted by key when encoded, as Go
    /// sorts map keys).
    #[serde(deserialize_with = "null_default")]
    pub commands: BTreeMap<String, BundleCommandList>,
    /// The workspace shared set this config set is linked to.
    #[serde(skip_serializing_if = "is_default")]
    pub shared_set: String,
    /// The variables it takes from the shared set. They are not repeated in
    /// `env_vars`.
    #[serde(skip_serializing_if = "is_default", deserialize_with = "null_default")]
    pub shared_keys: Vec<String>,
}

/// An env var of a bundle. Bundles exported before `include_in_ai` became
/// `private` carry the older field, which meant the opposite; deserializing
/// keeps what they hold private.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, from = "BundleEnvVarWire")]
pub struct BundleEnvVar {
    pub key: String,
    pub value: String,
    pub private: bool,
    /// `options` and `selected` carry a choice variable; `value` is the
    /// selected one.
    #[serde(skip_serializing_if = "is_default")]
    pub options: Vec<EnvVarOption>,
    #[serde(skip_serializing_if = "is_default")]
    pub selected: String,
    /// Marks a value replaced by a placeholder: import stores it empty.
    #[serde(skip_serializing_if = "is_default")]
    pub redacted: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BundleEnvVarWire {
    key: String,
    value: String,
    private: Option<bool>,
    include_in_ai: Option<bool>,
    #[serde(deserialize_with = "null_default")]
    options: Vec<EnvVarOption>,
    selected: String,
    redacted: bool,
}

impl From<BundleEnvVarWire> for BundleEnvVar {
    fn from(w: BundleEnvVarWire) -> Self {
        BundleEnvVar {
            key: w.key,
            value: w.value,
            private: legacy_private(w.private, w.include_in_ai),
            options: w.options,
            selected: w.selected,
            redacted: w.redacted,
        }
    }
}

/// A template of a bundle; reads the legacy `include_in_ai` like
/// [`BundleEnvVar`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, from = "BundleTemplateWire")]
pub struct BundleTemplate {
    pub file_path: String,
    pub content: String,
    pub private: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub redacted: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct BundleTemplateWire {
    file_path: String,
    content: String,
    private: Option<bool>,
    include_in_ai: Option<bool>,
    redacted: bool,
}

impl From<BundleTemplateWire> for BundleTemplate {
    fn from(w: BundleTemplateWire) -> Self {
        BundleTemplate {
            file_path: w.file_path,
            content: w.content,
            private: legacy_private(w.private, w.include_in_ai),
            redacted: w.redacted,
        }
    }
}

fn legacy_private(private: Option<bool>, include_in_ai: Option<bool>) -> bool {
    match private {
        Some(p) => p,
        None => include_in_ai == Some(false),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleCommandList {
    #[serde(skip_serializing_if = "is_default")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detect_ready: Option<bool>,
    pub mode: String,
    #[serde(deserialize_with = "null_default")]
    pub commands: Vec<BundleCommand>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BundleCommand {
    pub label: Option<String>,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceImportOptions {
    /// Overrides the workspace name in the bundle.
    pub name: String,
    /// Replaces the bundle's source root: relative app paths are joined to it.
    pub base_folder: String,
    /// Maps an app key to the absolute folder to use for it.
    #[serde(deserialize_with = "null_default")]
    pub folders: BTreeMap<String, String>,
    /// Reports what would be created and writes nothing.
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceImportApp {
    pub key: String,
    pub name: String,
    pub folder: String,
    pub folder_missing: bool,
    pub config_sets: i64,
    pub env_vars: i64,
    pub templates: i64,
    pub commands: i64,
    /// Count the redacted items that come in empty and need filling.
    pub empty_env_vars: i64,
    pub empty_templates: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceImportResult {
    /// 0 for a dry run.
    pub workspace_id: i64,
    pub name: String,
    pub dry_run: bool,
    #[serde(deserialize_with = "null_default")]
    pub apps: Vec<WorkspaceImportApp>,
    #[serde(deserialize_with = "null_default")]
    pub app_ids: Vec<i64>,
}

/// What the GUI's "Export..." returns after the save dialog: where the bundle
/// was written, or `cancelled`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceExportFileResult {
    pub path: String,
    pub cancelled: bool,
    pub apps: i64,
    pub secrets: String,
}

/// What the GUI's open dialog returns for an import.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceBundleFileResult {
    pub path: String,
    pub cancelled: bool,
    pub bundle: Option<WorkspaceBundle>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bundle exported before include_in_ai became private must keep its
    /// secrets private, and one that carries neither field stays public.
    #[test]
    fn bundle_reads_legacy_include_in_ai() {
        let input = r#"[{"key":"A","value":"1","include_in_ai":false},
            {"key":"B","value":"2","include_in_ai":true},
            {"key":"C","value":"3","private":true,"include_in_ai":true},
            {"key":"D","value":"4"}]"#;
        let vars: Vec<BundleEnvVar> = serde_json::from_str(input).unwrap();
        let want = [true, false, true, false];
        for (v, want) in vars.iter().zip(want) {
            assert_eq!(v.private, want, "var {}", v.key);
        }
        assert_eq!(vars[0].value, "1");
        assert_eq!(vars[3].key, "D");

        let input = r#"[{"file_path":".env","content":"x","include_in_ai":false},{"file_path":"a","content":"y","private":false}]"#;
        let tpls: Vec<BundleTemplate> = serde_json::from_str(input).unwrap();
        assert!(tpls[0].private && !tpls[1].private && tpls[0].content == "x");

        let out = serde_json::to_string(&BundleEnvVar {
            key: "K".into(),
            private: true,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(out, r#"{"key":"K","value":"","private":true}"#);
    }
}
