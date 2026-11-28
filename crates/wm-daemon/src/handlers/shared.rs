//! Shared config methods (port of `handlers/shared.go`).

use wm_api::methods as m;
use wm_api::types as t;
use wm_api::{Error, Result};

use super::{CLIENT_AGENT, Registry};
use crate::args;

/// What an agent sees for a private item: the same "not found" a GUI user would
/// get for a missing one, so an agent cannot tell what exists.
fn hidden() -> Error {
    Error::not_found("not found")
}

/// Blanks a private shared variable's values for agents, exactly as
/// `hide_env_var` does for an app variable (the option labels stay).
pub(crate) fn hide_shared_var(kind: &str, mut v: t::SharedEnvVar) -> t::SharedEnvVar {
    if kind != CLIENT_AGENT || !v.private {
        return v;
    }
    v.value = String::new();
    v.options = v
        .options
        .into_iter()
        .map(|o| t::EnvVarOption {
            label: o.label,
            value: String::new(),
        })
        .collect();
    v
}

pub(crate) fn hide_shared_vars(kind: &str, vars: Vec<t::SharedEnvVar>) -> Vec<t::SharedEnvVar> {
    if kind != CLIENT_AGENT {
        return vars;
    }
    vars.into_iter().map(|v| hide_shared_var(kind, v)).collect()
}

args!(WorkspaceArgs {
    workspace_id: i64 = "workspaceID"
});
args!(IdArgs { id: i64 = "id" });
args!(CreateSetArgs {
    workspace_id: i64 = "workspaceID",
    name: String = "name"
});
args!(RenameArgs {
    id: i64 = "id",
    name: String = "name"
});
args!(VarCreateArgs {
    set_id: i64 = "setID",
    body: t::EnvVarCreateInput = "body"
});
args!(VarUpdateArgs {
    id: i64 = "id",
    body: t::EnvVarUpdateInput = "body"
});
args!(LinkArgs {
    id: i64 = "id",
    body: t::SharedLinkInput = "body"
});
args!(UnlinkArgs {
    id: i64 = "id",
    keep: bool = "keep"
});
args!(NoArgs {});

impl Registry<'_> {
    pub(crate) fn shared_config(&self) {
        self.sync(m::SHARED_SETS_LIST, |o, _, a: WorkspaceArgs| {
            o.shared_sets_list(a.workspace_id)
        });
        self.sync(m::SHARED_SETS_GET, |o, ctx, a: IdArgs| {
            let mut d = o.shared_sets_get(a.id)?;
            d.vars = hide_shared_vars(&ctx.kind, d.vars);
            Ok(d)
        });
        self.sync(m::SHARED_SETS_CREATE, |o, _, a: CreateSetArgs| {
            o.shared_sets_create(a.workspace_id, &a.name)
        });
        self.sync(m::SHARED_SETS_RENAME, |o, _, a: RenameArgs| {
            o.shared_sets_rename(a.id, &a.name)
        });
        self.sync(m::SHARED_SETS_DELETE, |o, _, a: IdArgs| {
            o.shared_sets_delete(a.id)
        });

        self.sync(m::SHARED_VARS_CREATE, |o, ctx, a: VarCreateArgs| {
            if ctx.kind == CLIENT_AGENT {
                // Creating over a private key would overwrite what the agent cannot see.
                let d = o.shared_sets_get(a.set_id)?;
                let key = a.body.key.trim();
                if d.vars.iter().any(|v| v.key == key && v.private) {
                    return Err(hidden());
                }
            }
            let v = o.shared_vars_create(a.set_id, a.body)?;
            Ok(hide_shared_var(&ctx.kind, v))
        });
        self.sync(m::SHARED_VARS_UPDATE, |o, ctx, mut a: VarUpdateArgs| {
            if ctx.kind == CLIENT_AGENT {
                let existing = o.shared_vars_get(a.id)?;
                if existing.private {
                    // Private variables allow value replacement, never renaming, making
                    // public or changing their options and choice.
                    let b = &a.body;
                    if b.value.is_none()
                        || b.options.is_some()
                        || b.selected.is_some()
                        || b.key.as_deref().is_some_and(|k| k.trim() != existing.key)
                        || b.private == Some(false)
                    {
                        return Err(hidden());
                    }
                    a.body.private = Some(existing.private);
                }
            }
            let v = o.shared_vars_update(a.id, a.body)?;
            Ok(hide_shared_var(&ctx.kind, v))
        });
        self.sync(m::SHARED_VARS_DELETE, |o, _, a: IdArgs| {
            // Deleting reveals nothing, so agents may delete private variables.
            o.shared_vars_delete(a.id)
        });

        self.sync(m::CONFIG_SETS_LINK_SHARED, |o, _, a: LinkArgs| {
            o.config_sets_link_shared(a.id, a.body)
        });
        self.sync(m::CONFIG_SETS_UNLINK_SHARED, |o, _, a: UnlinkArgs| {
            o.config_sets_unlink_shared(a.id, a.keep)
        });
        self.sync(m::SHARED_LINKS_REFRESH, |o, _, _: NoArgs| {
            let r: Result<_> = o.shared_links_refresh();
            r
        });
    }
}
