//! Config sets, env vars, templates and package scripts (port of
//! `handlers/config.go` and the `scripts` part of `handlers/runner.go`).

use wm_api::methods as m;
use wm_api::types as t;
use wm_api::{Error, Result};

use super::{CLIENT_AGENT, Registry};
use crate::args;
use crate::ops::Ops;

/// What an agent sees for a private item: the same "not found" a GUI user would
/// get for a missing one, so an agent cannot tell what exists.
pub(crate) fn err_hidden() -> Error {
    Error::not_found("not found")
}

/// Blanks private values and contents for agent clients.
pub(crate) fn mask_detail(kind: &str, mut d: t::ConfigSetDetail) -> t::ConfigSetDetail {
    if kind != CLIENT_AGENT {
        return d;
    }
    d.env_vars = hide_env_vars(kind, d.env_vars);
    d.templates = hide_templates(kind, d.templates);
    d
}

fn require_visible_var_key(kind: &str, o: &Ops, app_id: i64, set_id: i64, key: &str) -> Result<()> {
    if kind != CLIENT_AGENT {
        return Ok(());
    }
    let vars = o.env_vars_list(app_id, set_id)?;
    if vars.iter().any(|v| v.key == key && v.private) {
        return Err(err_hidden());
    }
    Ok(())
}

pub(crate) fn hide_env_vars(kind: &str, vars: Vec<t::EnvVar>) -> Vec<t::EnvVar> {
    if kind != CLIENT_AGENT {
        return vars;
    }
    vars.into_iter().map(|v| hide_env_var(kind, v)).collect()
}

/// Blanks the value of a private variable for agents, and the value of each of
/// its options (the labels stay so the choice can still be described).
pub(crate) fn hide_env_var(kind: &str, mut v: t::EnvVar) -> t::EnvVar {
    if kind == CLIENT_AGENT && v.private {
        v.value = String::new();
        v.options = v
            .options
            .into_iter()
            .map(|o| t::EnvVarOption {
                label: o.label,
                value: String::new(),
            })
            .collect();
    }
    v
}

pub(crate) fn hide_templates(kind: &str, tpls: Vec<t::Template>) -> Vec<t::Template> {
    if kind != CLIENT_AGENT {
        return tpls;
    }
    tpls.into_iter().map(|x| hide_template(kind, x)).collect()
}

pub(crate) fn hide_template(kind: &str, mut x: t::Template) -> t::Template {
    if kind == CLIENT_AGENT && x.private {
        x.content = String::new();
    }
    x
}

args!(AppIn {
    app_id: i64 = "appID"
});
args!(IdIn { id: i64 = "id" });
args!(AppSetIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID"
});
args!(CsCreateIn {
    app_id: i64 = "appID",
    body: t::ConfigSetCreateInput = "body"
});
args!(CsUpdateIn {
    id: i64 = "id",
    body: t::ConfigSetUpdateInput = "body"
});
args!(CsCopyIn { id: i64 = "id", source_id: i64 = "sourceID", parts: Option<t::CopyParts> = "parts" });
args!(CsApplyIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    patch: t::AppAIPatch = "patch"
});
args!(EvCreateIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    body: t::EnvVarCreateInput = "body"
});
args!(EvUpdateIn {
    id: i64 = "id",
    body: t::EnvVarUpdateInput = "body"
});
args!(EvImportIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    path: String = "path"
});
args!(TplCreateIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    body: t::TemplateCreateInput = "body"
});
args!(TplUpdateIn {
    id: i64 = "id",
    body: t::TemplateUpdateInput = "body"
});

impl Registry<'_> {
    pub(crate) fn config_sets(&self) {
        self.sync(m::CONFIG_SETS_LIST, |o, _, i: AppIn| {
            o.config_sets_list(i.app_id)
        });
        self.sync(m::CONFIG_SETS_DETAIL, |o, ctx, i: IdIn| {
            let d = o.config_sets_get_detail(i.id)?;
            Ok(mask_detail(&ctx.kind, d))
        });
        self.sync(m::CONFIG_SETS_CREATE, |o, _, i: CsCreateIn| {
            o.config_sets_create(i.app_id, i.body)
        });
        self.sync(m::CONFIG_SETS_UPDATE, |o, _, i: CsUpdateIn| {
            o.config_sets_update(i.id, i.body)
        });
        self.sync(m::CONFIG_SETS_DELETE, |o, _, i: IdIn| {
            o.config_sets_delete(i.id)
        });
        self.sync(m::CONFIG_SETS_ACTIVATE, |o, _, i: IdIn| {
            o.config_sets_activate(i.id)
        });
        self.sync(m::CONFIG_SETS_COPY_FROM, |o, _, i: CsCopyIn| {
            o.config_sets_copy_from(i.id, i.source_id, i.parts.as_ref())
        });
        self.sync(m::CONFIG_SETS_APPLY_CHANGES, |o, _, i: CsApplyIn| {
            o.config_sets_apply_changes(i.app_id, i.config_set_id, i.patch)?;
            Ok(t::OkResult { ok: true })
        });
    }

    pub(crate) fn env_vars(&self) {
        self.sync(m::ENV_VARS_LIST, |o, ctx, i: AppSetIn| {
            let vars = o.env_vars_list(i.app_id, i.config_set_id)?;
            Ok(hide_env_vars(&ctx.kind, vars))
        });
        self.sync(m::ENV_VARS_CREATE, |o, ctx, i: EvCreateIn| {
            require_visible_var_key(&ctx.kind, o, i.app_id, i.config_set_id, &i.body.key)?;
            let v = o.env_vars_create(i.app_id, i.config_set_id, i.body)?;
            Ok(hide_env_var(&ctx.kind, v))
        });
        self.sync(m::ENV_VARS_UPDATE, |o, ctx, mut i: EvUpdateIn| {
            if ctx.kind == CLIENT_AGENT {
                let existing = o.get_env_var_by_id(i.id)?;
                if existing.private {
                    // Private variables allow value replacement, never renaming,
                    // making public or changing their options and choice.
                    if i.body.value.is_none()
                        || i.body.options.is_some()
                        || i.body.selected.is_some()
                        || i.body
                            .key
                            .as_deref()
                            .is_some_and(|k| k.trim() != existing.key)
                        || i.body.private == Some(false)
                    {
                        return Err(err_hidden());
                    }
                    i.body.private = Some(existing.private);
                }
            }
            let v = o.env_vars_update(i.id, i.body)?;
            Ok(hide_env_var(&ctx.kind, v))
        });
        // Deleting reveals nothing, so agents may delete private variables.
        self.sync(m::ENV_VARS_DELETE, |o, _, i: IdIn| o.env_vars_delete(i.id));
        self.sync(m::ENV_VARS_IMPORT, |o, ctx, i: EvImportIn| {
            let mut res = o.env_vars_import(i.app_id, i.config_set_id, &i.path)?;
            res.vars = hide_env_vars(&ctx.kind, res.vars);
            Ok(res)
        });
    }

    pub(crate) fn templates(&self) {
        self.sync(m::TEMPLATES_LIST, |o, ctx, i: AppSetIn| {
            let tpls = o.templates_list(i.app_id, i.config_set_id)?;
            Ok(hide_templates(&ctx.kind, tpls))
        });
        self.sync(m::TEMPLATES_CREATE, |o, ctx, i: TplCreateIn| {
            let x = o.templates_create(i.app_id, i.config_set_id, i.body)?;
            Ok(hide_template(&ctx.kind, x))
        });
        self.sync(m::TEMPLATES_UPDATE, |o, ctx, mut i: TplUpdateIn| {
            if ctx.kind == CLIENT_AGENT {
                let existing = o.get_template_by_id(i.id)?;
                if existing.private {
                    // Private templates allow content replacement, never
                    // renaming or making public.
                    if i.body.content.is_none()
                        || i.body
                            .file_path
                            .as_deref()
                            .is_some_and(|p| p.trim() != existing.file_path)
                        || i.body.private == Some(false)
                    {
                        return Err(err_hidden());
                    }
                    i.body.private = Some(existing.private);
                }
            }
            let x = o.templates_update(i.id, i.body)?;
            Ok(hide_template(&ctx.kind, x))
        });
        // Deleting reveals nothing, so agents may delete private templates.
        self.sync(m::TEMPLATES_DELETE, |o, _, i: IdIn| {
            o.templates_delete(i.id)
        });
        // templates.render is registered with the service-backed handlers.
    }

    pub(crate) fn scripts(&self) {
        self.sync(m::PACKAGE_SCRIPTS_LIST, |o, _, i: AppIn| {
            o.package_scripts_list(i.app_id)
        });
    }
}
