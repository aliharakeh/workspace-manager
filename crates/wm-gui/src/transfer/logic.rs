//! The decisions of the export and import dialogs, apart from the views
//! (`workspace-transfer-dialogs.tsx`).

use std::collections::BTreeMap;

use wm_api::types::{
    SECRETS_EXCLUDE, SECRETS_INCLUDE, SECRETS_PLACEHOLDER, WorkspaceExportFileResult,
    WorkspaceImportApp, WorkspaceImportOptions, WorkspaceImportResult,
};

/// One way of exporting secrets.
pub struct SecretChoice {
    pub value: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

pub const SECRET_CHOICES: [SecretChoice; 3] = [
    SecretChoice {
        value: SECRETS_PLACEHOLDER,
        label: "Keep keys, hide secrets",
        hint: "Env vars and templates excluded from AI keep their key or path but lose their value. Safe to share.",
    },
    SecretChoice {
        value: SECRETS_EXCLUDE,
        label: "Leave secrets out",
        hint: "Env vars and templates excluded from AI are not written at all.",
    },
    SecretChoice {
        value: SECRETS_INCLUDE,
        label: "Include everything",
        hint: "Writes real secret values into the file. Use it for moving to another machine, and keep the file private.",
    },
];

/// The toast after a successful export.
pub fn export_message(result: &WorkspaceExportFileResult) -> String {
    format!("Exported {} app(s) to {}", result.apps, result.path)
}

/// The toast after a successful import.
pub fn import_message(result: &WorkspaceImportResult) -> String {
    format!(
        "Imported “{}” with {} app(s)",
        result.name,
        result.apps.len()
    )
}

/// The options of an import call. `folders` holds only the folders the user
/// typed or picked; the others follow the preview.
pub fn import_options(
    name: &str,
    base_folder: &str,
    folders: &BTreeMap<String, String>,
    dry_run: bool,
) -> WorkspaceImportOptions {
    WorkspaceImportOptions {
        name: name.to_string(),
        base_folder: base_folder.to_string(),
        folders: folders.clone(),
        dry_run,
    }
}

/// How many secret values were not exported, so come in empty.
pub fn empty_values(preview: Option<&WorkspaceImportResult>) -> i64 {
    preview.map_or(0, |p| {
        p.apps
            .iter()
            .map(|a| a.empty_env_vars + a.empty_templates)
            .sum()
    })
}

/// The note under the list when secrets are missing.
pub fn empty_values_note(n: i64) -> Option<String> {
    (n > 0).then(|| {
        format!(
            "{n} secret value(s) were not exported. They are created empty and hidden from AI; fill them in after importing."
        )
    })
}

/// What an app of the preview holds.
pub fn app_summary(app: &WorkspaceImportApp) -> String {
    format!(
        "{} config set(s) · {} env var(s) · {} template(s) · {} command(s)",
        app.config_sets, app.env_vars, app.templates, app.commands
    )
}

/// Whether "Import" can be pressed.
pub fn can_import(busy: bool, has_bundle: bool, has_preview: bool, name: &str) -> bool {
    !busy && has_bundle && has_preview && !name.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(env: i64, tpl: i64) -> WorkspaceImportApp {
        WorkspaceImportApp {
            key: "a".into(),
            name: "A".into(),
            config_sets: 2,
            env_vars: 5,
            templates: 1,
            commands: 3,
            empty_env_vars: env,
            empty_templates: tpl,
            ..Default::default()
        }
    }

    #[test]
    fn secret_choices_match_the_daemon_modes() {
        let values: Vec<_> = SECRET_CHOICES.iter().map(|c| c.value).collect();
        assert_eq!(values, ["placeholder", "exclude", "include"]);
    }

    #[test]
    fn messages() {
        let r = WorkspaceExportFileResult {
            path: "C:\\x\\a.workspace.json".into(),
            apps: 3,
            ..Default::default()
        };
        assert_eq!(
            export_message(&r),
            "Exported 3 app(s) to C:\\x\\a.workspace.json"
        );
        let i = WorkspaceImportResult {
            name: "Demo".into(),
            apps: vec![app(0, 0), app(0, 0)],
            ..Default::default()
        };
        assert_eq!(import_message(&i), "Imported “Demo” with 2 app(s)");
    }

    #[test]
    fn counts_empty_secret_values() {
        let p = WorkspaceImportResult {
            apps: vec![app(2, 1), app(0, 4)],
            ..Default::default()
        };
        assert_eq!(empty_values(Some(&p)), 7);
        assert_eq!(empty_values(None), 0);
        assert!(
            empty_values_note(7)
                .unwrap()
                .starts_with("7 secret value(s)")
        );
        assert!(empty_values_note(0).is_none());
    }

    #[test]
    fn summary_line() {
        assert_eq!(
            app_summary(&app(0, 0)),
            "2 config set(s) · 5 env var(s) · 1 template(s) · 3 command(s)"
        );
    }

    #[test]
    fn import_needs_a_bundle_a_preview_and_a_name() {
        assert!(can_import(false, true, true, "Demo"));
        assert!(!can_import(true, true, true, "Demo"));
        assert!(!can_import(false, false, true, "Demo"));
        assert!(!can_import(false, true, false, "Demo"));
        assert!(!can_import(false, true, true, "   "));
    }

    #[test]
    fn options_carry_the_choices() {
        let mut folders = BTreeMap::new();
        folders.insert("web".to_string(), "D:\\web".to_string());
        let o = import_options("N", "D:\\base", &folders, true);
        assert_eq!(o.name, "N");
        assert_eq!(o.base_folder, "D:\\base");
        assert_eq!(o.folders["web"], "D:\\web");
        assert!(o.dry_run);
    }
}
