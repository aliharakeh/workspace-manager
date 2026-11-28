//! `ShellBus`: how widgets without a window ask the shell for something that
//! needs one (a dialog, the settings, the palette).

use gpui::EventEmitter;

use crate::panels::SettingsTab;

/// Modal dialogs the shell can open (Phase 4 row 1 and friends). The ones that
/// are not built yet toast "not yet ported".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DialogKind {
    NewWorkspace,
    EditWorkspace,
    DeleteWorkspace,
    ExportWorkspace,
    ImportWorkspace,
    NewApp,
    EditApp,
    DeleteApp,
    NewAppFromBlueprint,
    SharedConfig,
}

impl DialogKind {
    pub fn title(self) -> &'static str {
        match self {
            DialogKind::NewWorkspace => "New workspace",
            DialogKind::EditWorkspace => "Edit workspace",
            DialogKind::DeleteWorkspace => "Delete workspace",
            DialogKind::ExportWorkspace => "Export workspace",
            DialogKind::ImportWorkspace => "Import workspace",
            DialogKind::NewApp => "Add app",
            DialogKind::EditApp => "Edit app",
            DialogKind::DeleteApp => "Delete app",
            DialogKind::NewAppFromBlueprint => "New app from blueprint",
            DialogKind::SharedConfig => "Shared config",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ShellRequest {
    /// Open a dialog about a workspace and/or app.
    Dialog {
        kind: DialogKind,
        workspace_id: Option<i64>,
        app_id: Option<i64>,
    },
    /// Open the settings dialog on a tab (`None`: keep the last one).
    Settings(Option<SettingsTab>),
    /// Open the search palette.
    Search,
    /// Switch between light and dark.
    ToggleTheme,
}

#[derive(Default)]
pub struct ShellBus;

impl EventEmitter<ShellRequest> for ShellBus {}
