//! Workspace export and import (port of `handlers/workspaceio.go`). Only the
//! GUI may receive secrets in an export; the ops layer downgrades an agent's
//! request.

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(ExportArgs {
    id: i64 = "id",
    options: t::WorkspaceExportOptions = "options"
});
args!(ImportArgs {
    bundle: t::WorkspaceBundle = "bundle",
    options: t::WorkspaceImportOptions = "options"
});

impl Registry<'_> {
    pub(crate) fn workspace_io(&self) {
        self.sync(m::WORKSPACES_EXPORT, |o, ctx, a: ExportArgs| {
            o.workspaces_export(a.id, a.options, ctx.is_gui())
        });
        self.sync(m::WORKSPACES_IMPORT, |o, _, a: ImportArgs| {
            o.workspaces_import(a.bundle, a.options)
        });
    }
}
