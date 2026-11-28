//! Workspace and app methods (port of `handlers/workspaces.go`).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(NoArgs {});
args!(IdArgs { id: i64 = "id" });
args!(UpdateArgs {
    id: i64 = "id",
    body: t::WorkspaceUpdateInput = "body"
});
args!(PinArgs {
    id: i64 = "id",
    pinned: bool = "pinned"
});
args!(WorkspaceIdArgs {
    workspace_id: i64 = "workspaceID"
});
args!(AppCreateArgs {
    workspace_id: i64 = "workspaceID",
    body: t::AppCreateInput = "body"
});
args!(AppUpdateArgs {
    id: i64 = "id",
    body: t::AppUpdateInput = "body"
});
args!(EditorArgs {
    id: i64 = "id",
    editor: String = "editor"
});

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct ReorderArgs {
    #[serde(deserialize_with = "wm_api::null_vec")]
    ids: Vec<i64>,
}

#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct AppsReorderArgs {
    #[serde(rename = "workspaceID")]
    workspace_id: i64,
    #[serde(deserialize_with = "wm_api::null_vec")]
    ids: Vec<i64>,
}

impl Registry<'_> {
    pub(crate) fn workspaces(&self) {
        self.sync(m::WORKSPACES_LIST, |o, _, _: NoArgs| o.workspaces_list());
        self.sync(m::WORKSPACES_CREATE, |o, _, a: t::WorkspaceCreateInput| {
            o.workspaces_create(a)
        });
        self.sync(m::WORKSPACES_UPDATE, |o, _, a: UpdateArgs| {
            o.workspaces_update(a.id, a.body)
        });
        self.sync(m::WORKSPACES_LOGO, |o, _, a: IdArgs| {
            o.workspaces_logo(a.id)
        });
        self.sync(m::WORKSPACES_REORDER, |o, _, a: ReorderArgs| {
            o.workspaces_reorder(&a.ids)
        });
        self.sync(m::WORKSPACES_SET_PINNED, |o, _, a: PinArgs| {
            o.workspaces_set_pinned(a.id, a.pinned)
        });
        self.sync(m::WORKSPACES_DELETE, |o, _, a: IdArgs| {
            o.workspaces_delete(a.id)
        });
    }

    pub(crate) fn apps(&self) {
        self.sync(m::APPS_LIST, |o, _, a: WorkspaceIdArgs| {
            o.apps_list(a.workspace_id)
        });
        self.sync(m::APPS_GET, |o, _, a: IdArgs| o.apps_get(a.id));
        self.sync(m::APPS_CREATE, |o, _, a: AppCreateArgs| {
            o.apps_create(a.workspace_id, a.body)
        });
        self.sync(m::APPS_UPDATE, |o, _, a: AppUpdateArgs| {
            o.apps_update(a.id, a.body)
        });
        self.sync(m::APPS_REORDER, |o, _, a: AppsReorderArgs| {
            o.apps_reorder(a.workspace_id, &a.ids)
        });
        self.sync(m::APPS_DELETE, |o, _, a: IdArgs| o.apps_delete(a.id));
        self.sync(m::APPS_OPEN_FOLDER, |o, _, a: IdArgs| {
            o.apps_open_folder(a.id)
        });
        self.sync(m::APPS_EDITORS, |o, _, _: NoArgs| Ok(o.apps_editors()));
        self.sync(m::APPS_OPEN_IN_EDITOR, |o, _, a: EditorArgs| {
            o.apps_open_in_editor(a.id, &a.editor)
        });
    }
}
