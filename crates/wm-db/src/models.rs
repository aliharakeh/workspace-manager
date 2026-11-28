//! Row models (port of the sqlc-generated `models.go`). Columns that hold
//! booleans are `i64`, as in Go; use [`crate::bool_int`] to write them.
//!
//! Rows are read by column name, so a database whose columns were appended by
//! an upgrade (a different order than `schema.sql`) reads the same.

use serde::{Deserialize, Serialize};

macro_rules! model {
    ($(#[$m:meta])* $name:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            $(pub $field: $ty),*
        }
        #[allow(dead_code)]
        impl $name {
            pub(crate) fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
                Ok(Self { $($field: r.get(stringify!($field))?),* })
            }
        }
    };
}

model!(
    /// An `apps` row.
    App {
        id: i64,
        workspace_id: i64,
        name: String,
        project_path: String,
        active_config_set_id: Option<i64>,
        sort_order: i64,
        exclude_from_start_all: i64,
        created_at: String,
        updated_at: String,
    }
);

model!(
    /// An app joined with its active config set's name (Go: `GetAppRow` and
    /// `ListAppsByWorkspaceRow`, which are identical).
    AppRow {
        id: i64,
        workspace_id: i64,
        name: String,
        project_path: String,
        active_config_set_id: Option<i64>,
        created_at: String,
        updated_at: String,
        exclude_from_start_all: i64,
        active_config_set_name: Option<String>,
    }
);

model!(AppSetting {
    key: String,
    value: String,
    updated_at: String,
});

model!(Blueprint {
    id: i64,
    name: String,
    description: String,
    create_folder: i64,
    commands: String,
    created_at: String,
    updated_at: String,
    sample_name: String,
});

model!(ConfigSet {
    id: i64,
    app_id: i64,
    name: String,
    shared_set_id: Option<i64>,
    created_at: String,
    updated_at: String,
});

model!(EnvProvider {
    app_set_id: Option<i64>,
    shared_set_id: Option<i64>,
    config: String,
});

model!(EnvVar {
    id: i64,
    config_set_id: i64,
    key: String,
    value: String,
    private: i64,
    options: String,
    selected: String,
    shared_var_id: Option<i64>,
    created_at: String,
    updated_at: String,
});

model!(Note {
    id: i64,
    app_id: i64,
    title: String,
    content: String,
    items: String,
    image: String,
    created_at: String,
    updated_at: String,
});

model!(ReadyUrlPattern {
    id: i64,
    key: Option<String>,
    label: String,
    pattern: String,
    flags: String,
    sort_order: i64,
    created_at: String,
    updated_at: String,
});

model!(RunCommand {
    id: i64,
    run_config_id: i64,
    label: Option<String>,
    command: String,
    sort_order: i64,
    created_at: String,
    updated_at: String,
});

model!(RunConfig {
    id: i64,
    config_set_id: i64,
    kind: String,
    name: String,
    detect_ready: i64,
    mode: String,
    created_at: String,
    updated_at: String,
});

model!(RunnerDiagnostic {
    app_id: i64,
    session_id: String,
    snapshot: String,
});

model!(Template {
    id: i64,
    config_set_id: i64,
    file_path: String,
    content: String,
    private: i64,
    created_at: String,
    updated_at: String,
});

model!(Workspace {
    id: i64,
    name: String,
    icon: Option<String>,
    color: Option<String>,
    sort_order: i64,
    pinned: i64,
    created_at: String,
    updated_at: String,
});

model!(WorkspaceConfigSet {
    id: i64,
    workspace_id: i64,
    name: String,
    created_at: String,
    updated_at: String,
});

model!(WorkspaceEnvVar {
    id: i64,
    workspace_config_set_id: i64,
    key: String,
    value: String,
    private: i64,
    options: String,
    selected: String,
    created_at: String,
    updated_at: String,
});

model!(WorktreeLink {
    id: i64,
    app_id: i64,
    path: String,
    sort_order: i64,
    created_at: String,
});

model!(
    /// Result row of `list_shared_usage_by_set`.
    SharedUsageRow {
        shared_var_id: Option<i64>,
        config_set_id: i64,
        config_set_name: String,
        app_id: i64,
        app_name: String,
    }
);

model!(
    /// Result row of `list_shared_rename_conflicts`.
    SharedRenameConflictRow {
        app_name: String,
        config_set_name: String,
    }
);
