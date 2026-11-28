//! Per-device view state (what the React app kept in `localStorage`): the
//! collapsed workspaces of the sidebar, the theme choice and the run
//! configuration chosen for each app. One JSON file in the OS config folder
//! (`WM_GUI_CONFIG_DIR` overrides the folder, which is how tests and
//! screenshot runs stay out of the real one).
//!
//! Reads and writes never fail the UI: a missing or unreadable file is the
//! default state, and a failed save is logged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "gui-state.json";

/// The theme choice (`ThemeProvider`'s `theme`): light, dark or follow the OS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    Light,
    Dark,
    #[default]
    System,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalState {
    /// Workspace ids whose apps are folded in the sidebar
    /// (`workspace-manager.sidebar.collapsed`).
    pub collapsed: BTreeSet<i64>,
    pub theme: ThemePref,
    /// The run configuration key chosen for each app (`run-config:<appId>`).
    pub run_config: BTreeMap<i64, String>,
    /// The sidebar is folded to its icon rail (`SidebarTrigger`).
    pub sidebar_collapsed: bool,
    /// The parent folder last used by "New app from blueprint"
    /// (`blueprint-parent-path`).
    pub blueprint_parent: String,
}

/// Where the state file lives.
pub fn config_dir() -> PathBuf {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("WM_GUI_CONFIG_DIR") {
        return d;
    }
    let home = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    if cfg!(windows) {
        env("APPDATA")
            .unwrap_or_else(|| home.join("AppData").join("Roaming"))
            .join("workspace-manager")
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support/workspace-manager")
    } else {
        env("XDG_CONFIG_HOME")
            .unwrap_or_else(|| home.join(".config"))
            .join("workspace-manager")
    }
}

/// The state and the file it is saved to.
#[derive(Debug, Clone)]
pub struct LocalStore {
    path: PathBuf,
    pub state: LocalState,
}

impl LocalStore {
    /// Loads the default location's state.
    pub fn load_default() -> Self {
        Self::load(&config_dir())
    }

    /// Loads `<dir>/gui-state.json`; anything unreadable is the default state.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(FILE_NAME);
        let state = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { path, state }
    }

    /// Writes the state (atomically, through a temporary file).
    pub fn save(&self) {
        if let Err(e) = self.try_save() {
            tracing::warn!("saving {}: {e}", self.path.display());
        }
    }

    fn try_save(&self) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(&self.state)?;
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, &self.path)
    }

    pub fn is_collapsed(&self, workspace_id: i64) -> bool {
        self.state.collapsed.contains(&workspace_id)
    }

    /// Folds or unfolds a workspace and saves.
    pub fn set_collapsed(&mut self, workspace_id: i64, collapsed: bool) {
        let changed = if collapsed {
            self.state.collapsed.insert(workspace_id)
        } else {
            self.state.collapsed.remove(&workspace_id)
        };
        if changed {
            self.save();
        }
    }

    pub fn set_theme(&mut self, theme: ThemePref) {
        if self.state.theme != theme {
            self.state.theme = theme;
            self.save();
        }
    }

    pub fn set_sidebar_collapsed(&mut self, collapsed: bool) {
        if self.state.sidebar_collapsed != collapsed {
            self.state.sidebar_collapsed = collapsed;
            self.save();
        }
    }

    pub fn set_blueprint_parent(&mut self, path: &str) {
        if self.state.blueprint_parent != path {
            self.state.blueprint_parent = path.to_string();
            self.save();
        }
    }

    pub fn run_config(&self, app_id: i64) -> Option<&str> {
        self.state.run_config.get(&app_id).map(String::as_str)
    }

    pub fn set_run_config(&mut self, app_id: i64, kind: &str) {
        if self.state.run_config.get(&app_id).map(String::as_str) != Some(kind) {
            self.state.run_config.insert(app_id, kind.to_string());
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_the_default_state() {
        let dir = tempfile::tempdir().unwrap();
        let s = LocalStore::load(dir.path());
        assert_eq!(s.state, LocalState::default());
        assert_eq!(s.state.theme, ThemePref::System);
    }

    #[test]
    fn collapse_state_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = LocalStore::load(dir.path());
        s.set_collapsed(3, true);
        s.set_collapsed(8, true);
        s.set_collapsed(3, false);
        s.set_theme(ThemePref::Dark);
        s.set_run_config(5, "prod");
        s.set_sidebar_collapsed(true);
        let again = LocalStore::load(dir.path());
        assert!(!again.is_collapsed(3));
        assert!(again.is_collapsed(8));
        assert_eq!(again.state.theme, ThemePref::Dark);
        assert_eq!(again.run_config(5), Some("prod"));
        assert!(again.state.sidebar_collapsed);
        assert_eq!(again.run_config(6), None);
    }

    #[test]
    fn a_corrupt_file_does_not_break_loading() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), b"{ not json").unwrap();
        assert_eq!(LocalStore::load(dir.path()).state, LocalState::default());
        std::fs::write(
            dir.path().join(FILE_NAME),
            br#"{"theme":"dark","future":1}"#,
        )
        .unwrap();
        assert_eq!(LocalStore::load(dir.path()).state.theme, ThemePref::Dark);
    }
}
