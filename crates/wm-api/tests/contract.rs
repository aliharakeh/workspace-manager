//! Drift guard: every payload type must read and write the JSON the original
//! Go implementation produced. The fixtures in `tests/fixtures/contract` are
//! static files recorded from that implementation; edit them by hand only when
//! the contract itself changes.
//!
//! Known, intended difference: Go writes a nil slice or map as `null`; Rust
//! always writes `[]`/`{}`. Comparison treats `null` on the Go side as equal to
//! an empty array or object on the Rust side, and a separate test checks that
//! `null` is accepted on input.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use wm_api::types::*;
use wm_api::{ClientInfo, DataChanged, Endpoint, Event, ServerInfo, SubscribeInput};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("contract")
}

fn read(file: &str) -> Value {
    let path = dir().join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"))
}

/// Semantic equality where a Go `null` equals a Rust empty array or object.
fn same(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Null, Value::Array(a)) => a.is_empty(),
        (Value::Null, Value::Object(o)) => o.is_empty(),
        (Value::Array(e), Value::Array(a)) => {
            e.len() == a.len() && e.iter().zip(a).all(|(e, a)| same(e, a))
        }
        (Value::Object(e), Value::Object(a)) => {
            e.len() == a.len()
                && e.iter()
                    .all(|(k, ev)| a.get(k).is_some_and(|av| same(ev, av)))
        }
        _ => expected == actual,
    }
}

/// Replaces every empty array/object by `null`, the way Go encodes nil ones.
fn nilify(v: &Value) -> Value {
    match v {
        Value::Array(a) if a.is_empty() => Value::Null,
        Value::Object(o) if o.is_empty() => Value::Null,
        Value::Array(a) => Value::Array(a.iter().map(nilify).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), nilify(v))).collect()),
        other => other.clone(),
    }
}

fn round_trip<T: Serialize + DeserializeOwned>(name: &str, file: &str, fixture: Value) {
    let value: T = serde_json::from_value(fixture.clone())
        .unwrap_or_else(|e| panic!("{file}: deserializing {name}: {e}"));
    let back = serde_json::to_value(&value).unwrap();
    assert!(
        same(&fixture, &back),
        "{file}: {name} drifted\n  go:   {fixture}\n  rust: {back}"
    );
    // The encoding is stable: reading what we wrote gives the same JSON.
    let again: T = serde_json::from_value(back.clone()).unwrap();
    assert_eq!(serde_json::to_value(&again).unwrap(), back, "{file}");
}

fn check<T: Serialize + DeserializeOwned>(name: &str) {
    round_trip::<T>(name, &format!("{name}.json"), read(&format!("{name}.json")));

    let zero = read(&format!("{name}.zero.json"));
    round_trip::<T>(name, &format!("{name}.zero.json"), zero.clone());
    // Go output for nil slices and maps is null: it must be accepted too.
    let nil = match &zero {
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), nilify(v))).collect()),
        other => other.clone(),
    };
    round_trip::<T>(name, &format!("{name}.zero.json (nil)"), nil);
}

macro_rules! contract {
    ($($name:literal => $ty:ty),* $(,)?) => {
        const NAMES: &[&str] = &[$($name),*];
        fn run_all() { $( check::<$ty>($name); )* }
    };
}

contract! {
    "Event" => Event,
    "DataChanged" => DataChanged,
    "ServerInfo" => ServerInfo,
    "ClientInfo" => ClientInfo,
    "SubscribeInput" => SubscribeInput,
    "Endpoint" => Endpoint,
    "Workspace" => Workspace,
    "App" => App,
    "ConfigSet" => ConfigSet,
    "EnvVarOption" => EnvVarOption,
    "EnvVar" => EnvVar,
    "Template" => Template,
    "RunCommand" => RunCommand,
    "RunConfig" => RunConfig,
    "ConfigSetDetail" => ConfigSetDetail,
    "PackageScript" => PackageScript,
    "PackageScripts" => PackageScripts,
    "CopyParts" => CopyParts,
    "ReadyUrlPattern" => ReadyUrlPattern,
    "ProcessState" => ProcessState,
    "StatusEvent" => StatusEvent,
    "LogEvent" => LogEvent,
    "RunnerOutput" => RunnerOutput,
    "ListeningProcess" => ListeningProcess,
    "Editor" => Editor,
    "Ok" => OkResult,
    "PortsListResult" => PortsListResult,
    "PortsKillResult" => PortsKillResult,
    "ValidatePathResult" => ValidatePathResult,
    "PickFolderResult" => PickFolderResult,
    "PickFileResult" => PickFileResult,
    "ReadAppFileResult" => ReadAppFileResult,
    "ImportTemplateResult" => ImportTemplateResult,
    "ImportEnvResult" => ImportEnvResult,
    "RunCommandInput" => RunCommandInput,
    "RunOverrides" => RunOverrides,
    "WorkspaceCreateInput" => WorkspaceCreateInput,
    "WorkspaceUpdateInput" => WorkspaceUpdateInput,
    "AppCreateInput" => AppCreateInput,
    "AppUpdateInput" => AppUpdateInput,
    "ConfigSetUpdateInput" => ConfigSetUpdateInput,
    "ConfigSetCreateInput" => ConfigSetCreateInput,
    "ConfigSetActivateResult" => ConfigSetActivateResult,
    "EnvVarCreateInput" => EnvVarCreateInput,
    "EnvVarUpdateInput" => EnvVarUpdateInput,
    "TemplateCreateInput" => TemplateCreateInput,
    "TemplateUpdateInput" => TemplateUpdateInput,
    "RunConfigSaveInput" => RunConfigSaveInput,
    "ReadyUrlPatternCreateInput" => ReadyUrlPatternCreateInput,
    "ReadyUrlPatternUpdateInput" => ReadyUrlPatternUpdateInput,
    "SettingsSetInput" => SettingsSetInput,
    "FsPickFolderInput" => FsPickFolderInput,
    "FsPickFileInput" => FsPickFileInput,
    "AppAIEnvUpsert" => AppAIEnvUpsert,
    "AppAIEnvPatch" => AppAIEnvPatch,
    "AppAITemplatePatch" => AppAITemplatePatch,
    "AppAIRunCommand" => AppAIRunCommand,
    "AppAIRunPatch" => AppAIRunPatch,
    "AppAIPatch" => AppAIPatch,
    "GitWorktree" => GitWorktree,
    "GitLocalBranch" => GitLocalBranch,
    "GitInfo" => GitInfo,
    "GitWorktreeAddInput" => GitWorktreeAddInput,
    "GitPullResult" => GitPullResult,
    "GitOutput" => GitOutput,
    "GitWorktreeAddResult" => GitWorktreeAddResult,
    "WorktreeLinkState" => WorktreeLinkState,
    "BlueprintCommand" => BlueprintCommand,
    "Blueprint" => Blueprint,
    "BlueprintInput" => BlueprintInput,
    "BlueprintRunInput" => BlueprintRunInput,
    "BlueprintRunResult" => BlueprintRunResult,
    "BlueprintLogEvent" => BlueprintLogEvent,
    "TemplateRenderInput" => TemplateRenderInput,
    "TemplateRenderResult" => TemplateRenderResult,
    "ConfigSetEnvDiff" => ConfigSetEnvDiff,
    "ConfigSetTemplateDiff" => ConfigSetTemplateDiff,
    "ConfigSetCommandDiff" => ConfigSetCommandDiff,
    "ConfigSetCommandListDiff" => ConfigSetCommandListDiff,
    "ConfigSetCompare" => ConfigSetCompare,
    "Diagnostic" => Diagnostic,
    "DiagnosticsQuery" => DiagnosticsQuery,
    "DiagnosticsResult" => DiagnosticsResult,
    "EnvProvider" => EnvProvider,
    "NoteItem" => NoteItem,
    "Note" => Note,
    "NoteSaveInput" => NoteSaveInput,
    "SharedSet" => SharedSet,
    "SharedUsage" => SharedUsage,
    "SharedEnvVar" => SharedEnvVar,
    "SharedSetDetail" => SharedSetDetail,
    "SharedLinkInput" => SharedLinkInput,
    "WorkspaceRunAppResult" => WorkspaceRunAppResult,
    "WorkspaceRunResult" => WorkspaceRunResult,
    "WorkspaceExportOptions" => WorkspaceExportOptions,
    "WorkspaceBundle" => WorkspaceBundle,
    "BundleWorkspace" => BundleWorkspace,
    "BundleSharedSet" => BundleSharedSet,
    "BundleApp" => BundleApp,
    "BundleConfigSet" => BundleConfigSet,
    "BundleEnvVar" => BundleEnvVar,
    "BundleTemplate" => BundleTemplate,
    "BundleCommandList" => BundleCommandList,
    "BundleCommand" => BundleCommand,
    "WorkspaceImportOptions" => WorkspaceImportOptions,
    "WorkspaceImportApp" => WorkspaceImportApp,
    "WorkspaceImportResult" => WorkspaceImportResult,
    "WorkspaceExportFileResult" => WorkspaceExportFileResult,
    "WorkspaceBundleFileResult" => WorkspaceBundleFileResult,
}

#[test]
fn every_fixture_round_trips() {
    run_all();
}

/// A fixture without a Rust type (or a Rust type without a fixture) means the
/// two sides no longer describe the same set of payloads.
#[test]
fn fixtures_and_types_cover_each_other() {
    let mut on_disk = BTreeSet::new();
    for entry in std::fs::read_dir(dir()).expect("tests/fixtures/contract exists") {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if let Some(base) = name.strip_suffix(".zero.json") {
            on_disk.insert(base.to_string());
        } else if let Some(base) = name.strip_suffix(".json") {
            on_disk.insert(base.to_string());
        }
    }
    let known: BTreeSet<String> = NAMES.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        on_disk.difference(&known).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "fixtures with no Rust type"
    );
    assert_eq!(
        known.difference(&on_disk).collect::<Vec<_>>(),
        Vec::<&String>::new(),
        "Rust types with no fixture"
    );
}

/// Go omits zero `omitempty` fields; make sure the populated fixtures really
/// exercise them, so a wrong `skip_serializing_if` cannot hide.
#[test]
fn populated_fixtures_have_no_null_scalars_for_omitempty() {
    let event = read("Event.json");
    assert_eq!(event["appId"], 7);
    assert!(event["data"].is_object());
    let status = read("StatusEvent.json");
    assert_eq!(status["configSetId"], 11);
    assert_eq!(status["worktree"], "C:\\code\\api-wt");
    let zero = read("StatusEvent.zero.json");
    assert!(zero.get("worktree").is_none() && zero.get("configSetId").is_none());
}
