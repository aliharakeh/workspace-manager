//! Workspaces and apps (port of `apps.go`).

use std::path::PathBuf;

use wm_api::types as t;
use wm_api::util::fs::validate_project_path;
use wm_api::{Error, Result, errf};
use wm_db::logos;

use super::{Ops, ok};

/// Returns the color to store: `None` (none) for `None` or "", otherwise a
/// lower-case "#rrggbb". The UI puts it straight into CSS, so anything else is
/// rejected.
pub(crate) fn normalize_workspace_color(color: Option<&str>) -> Result<Option<String>> {
    let Some(c) = color.filter(|c| !c.is_empty()) else {
        return Ok(None);
    };
    let b = c.as_bytes();
    if b.len() != 7 || b[0] != b'#' || !b[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err(Error::failed("color must be a hex value like #3b82f6"));
    }
    Ok(Some(c.to_ascii_lowercase()))
}

/// Result of [`Ops::store_logo_data`].
pub(crate) struct StoredLogo {
    /// The new logo's file name (`None` = remove when `set`).
    pub(crate) name: Option<String>,
    /// Whether the logo changes at all.
    pub(crate) set: bool,
}

/// Validates an app project path the way Go's `lib.ValidateProjectPath` +
/// `fmt.Errorf("%s", errMsg)` does: a failure is a plain (`failed`) error.
pub(crate) fn project_path(path: &str) -> Result<PathBuf> {
    validate_project_path(path).map_err(Error::failed)
}

impl Ops {
    /// Writes the logo an input carries and returns its file name: no data
    /// means "keep" (`set` false), "" means "remove" (no name).
    pub(crate) fn store_logo_data(&self, data: Option<&str>) -> Result<StoredLogo> {
        let Some(data) = data else {
            return Ok(StoredLogo {
                name: None,
                set: false,
            });
        };
        if data.is_empty() {
            return Ok(StoredLogo {
                name: None,
                set: true,
            });
        }
        let raw = logos::decode_logo_data(data)?;
        let stored = logos::store_logo(self.db.data_dir(), &raw)?;
        Ok(StoredLogo {
            name: Some(stored),
            set: true,
        })
    }

    /// Removes a logo file a failed write had already stored, keeping the
    /// original error.
    fn drop_logo(&self, name: Option<&str>, err: Error) -> Error {
        if let Some(n) = name {
            let _ = logos::remove_logo(self.db.data_dir(), n);
        }
        err
    }

    pub fn workspaces_list(&self) -> Result<Vec<t::Workspace>> {
        Ok(self.db.with(|q| q.list_workspaces_t())?)
    }

    pub fn workspaces_create(&self, body: t::WorkspaceCreateInput) -> Result<t::Workspace> {
        let name = body.name.trim().to_string();
        if name.is_empty() {
            return Err(Error::failed("name is required"));
        }
        let color = normalize_workspace_color(body.color.as_deref())?;
        let _g = self.logos_mu.lock().unwrap();
        let logo = self.store_logo_data(body.logo_data.as_deref())?;
        let ws = self
            .db
            .with(|q| q.create_workspace_t(&name, logo.name.as_deref(), color.as_deref()));
        let ws = match ws {
            Ok(ws) => ws,
            Err(e) => return Err(self.drop_logo(logo.name.as_deref(), e.into())),
        };
        self.changed("workspace", &[ws.id]);
        Ok(ws)
    }

    pub fn workspaces_update(
        &self,
        id: i64,
        body: t::WorkspaceUpdateInput,
    ) -> Result<t::Workspace> {
        if body.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
            return Err(Error::failed("name cannot be empty"));
        }
        let color = normalize_workspace_color(body.color.as_deref())?;
        let name = body.name.as_deref().map(|n| n.trim().to_string());
        let _g = self.logos_mu.lock().unwrap();
        let logo = self.store_logo_data(body.logo_data.as_deref())?;
        let logo_arg = logo.set.then_some(logo.name.as_deref());
        let color_arg = body.color.is_some().then_some(color.as_deref());
        let res = self
            .db
            .with(|q| q.update_workspace_t(id, name.as_deref(), logo_arg, color_arg));
        let (ws, old) = match res {
            Ok(r) => r,
            Err(e) => return Err(self.drop_logo(logo.name.as_deref(), e.into())),
        };
        self.changed("workspace", &[ws.id]);
        if logo.set
            && let Some(old) = old.as_deref()
            && logos::is_logo_name(old)
            && let Err(e) = logos::remove_logo(self.db.data_dir(), old)
        {
            return Err(errf!(
                Failed,
                "workspace saved but old logo cleanup failed: {e}"
            ));
        }
        Ok(ws)
    }

    /// Returns the workspace's logo as a data URL ("" for none). It reads by
    /// workspace id, never by a caller-supplied path.
    pub fn workspaces_logo(&self, id: i64) -> Result<String> {
        let _g = self.logos_mu.lock().unwrap();
        let name = self
            .db
            .with(|q| q.workspace_logo_name(id))
            .map_err(|e| Error::not_found(e.to_string()))?;
        Ok(logos::read_logo_data_url(
            self.db.data_dir(),
            name.as_deref(),
        )?)
    }

    pub fn workspaces_delete(&self, id: i64) -> Result<t::OkResult> {
        let _n = self.notes_mu.lock().unwrap();
        let _l = self.logos_mu.lock().unwrap();
        let logo = self.db.with(|q| q.workspace_logo_name(id))?;
        let apps = self.db.with(|q| q.list_apps_by_workspace_t(id))?;
        let ids: Vec<i64> = apps.iter().map(|a| a.id).collect();
        let images = self.note_images_for_apps(&ids)?;
        let n = self.db.with(|q| q.delete_workspace(id))?;
        if n == 0 {
            return Err(Error::failed("Workspace not found"));
        }
        self.changed("workspace", &[id]);
        if let Err(e) = super::notes::remove_note_images(self.db.data_dir(), &images) {
            return Err(errf!(
                Failed,
                "workspace deleted but note image cleanup failed: {e}"
            ));
        }
        if let Some(logo) = logo
            && let Err(e) = logos::remove_logo(self.db.data_dir(), &logo)
        {
            return Err(errf!(
                Failed,
                "workspace deleted but logo cleanup failed: {e}"
            ));
        }
        Ok(ok())
    }

    pub fn apps_list(&self, workspace_id: i64) -> Result<Vec<t::App>> {
        self.db
            .with(|q| {
                q.get_workspace_t(workspace_id)?;
                q.list_apps_by_workspace_t(workspace_id)
            })
            .map_err(Into::into)
    }

    pub fn apps_get(&self, id: i64) -> Result<t::App> {
        Ok(self.db.with(|q| q.get_app_t(id))?)
    }

    pub fn apps_create(&self, workspace_id: i64, body: t::AppCreateInput) -> Result<t::App> {
        self.db.with(|q| q.get_workspace_t(workspace_id))?;
        if body.name.trim().is_empty() {
            return Err(Error::failed("name is required"));
        }
        if body.project_path.trim().is_empty() {
            return Err(Error::failed("project_path is required"));
        }
        let resolved = project_path(&body.project_path)?;
        let app = self.db.with(|q| {
            q.create_app_t(workspace_id, body.name.trim(), &resolved.to_string_lossy())
        })?;
        self.changed("app", &[app.id]);
        Ok(app)
    }

    pub fn apps_update(&self, id: i64, body: t::AppUpdateInput) -> Result<t::App> {
        if body.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
            return Err(Error::failed("name cannot be empty"));
        }
        let name = body.name.as_deref().map(|n| n.trim().to_string());
        let path = match body.project_path.as_deref() {
            Some(p) => Some(project_path(p)?.to_string_lossy().into_owned()),
            None => None,
        };
        let mut app = self
            .db
            .with(|q| q.update_app_t(id, name.as_deref(), path.as_deref()))?;
        if let Some(ex) = body.exclude_from_start_all {
            self.db
                .with(|q| q.set_app_exclude_from_start_all_t(id, ex))?;
            app.exclude_from_start_all = ex;
        }
        self.changed("app", &[app.id]);
        Ok(app)
    }

    /// Saves the order of a workspace's apps; `ids` lists all of them.
    pub fn apps_reorder(&self, workspace_id: i64, ids: &[i64]) -> Result<t::OkResult> {
        self.db.with(|q| q.reorder_apps_t(workspace_id, ids))?;
        self.changed("app", &[]);
        Ok(ok())
    }

    pub fn apps_delete(&self, id: i64) -> Result<t::OkResult> {
        let _n = self.notes_mu.lock().unwrap();
        let images = self.note_images_for_apps(&[id])?;
        let n = self.db.with(|q| q.delete_app(id))?;
        if n == 0 {
            return Err(Error::failed("App not found"));
        }
        self.changed("app", &[id]);
        if let Err(e) = super::notes::remove_note_images(self.db.data_dir(), &images) {
            return Err(errf!(
                Failed,
                "app deleted but note image cleanup failed: {e}"
            ));
        }
        Ok(ok())
    }

    pub fn apps_open_folder(&self, id: i64) -> Result<t::OkResult> {
        let dir = self.app_project_dir(id)?;
        wm_native::open_folder(&dir.to_string_lossy()).map_err(|e| Error::failed(e.to_string()))?;
        Ok(ok())
    }

    pub fn apps_editors(&self) -> Vec<t::Editor> {
        wm_native::editors()
            .into_iter()
            .map(|e| t::Editor {
                id: e.id.to_string(),
                name: e.name.to_string(),
            })
            .collect()
    }

    pub fn apps_open_in_editor(&self, id: i64, editor: &str) -> Result<t::OkResult> {
        let dir = self.app_project_dir(id)?;
        wm_native::open_in_editor(editor, &dir.to_string_lossy())
            .map_err(|e| Error::failed(e.to_string()))?;
        Ok(ok())
    }

    /// The validated project path of an app.
    pub(crate) fn app_project_dir(&self, app_id: i64) -> Result<PathBuf> {
        let app = self.db.with(|q| q.get_app_t(app_id))?;
        project_path(&app.project_path)
    }

    /// Saves the order of the workspaces; `ids` lists all of them.
    pub fn workspaces_reorder(&self, ids: &[i64]) -> Result<t::OkResult> {
        self.db.with(|q| q.reorder_workspaces_t(ids))?;
        self.changed("workspace", ids);
        Ok(ok())
    }

    /// Pins a workspace to the top of the list, or unpins it.
    pub fn workspaces_set_pinned(&self, id: i64, pinned: bool) -> Result<t::Workspace> {
        let ws = self.db.with(|q| q.set_workspace_pinned_t(id, pinned))?;
        self.changed("workspace", &[ws.id]);
        Ok(ws)
    }
}
