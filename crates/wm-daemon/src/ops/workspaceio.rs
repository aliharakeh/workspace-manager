//! Workspace export and import (port of `workspaceio.go`).

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use wm_api::types as t;
use wm_api::util::fs::{abs, clean};
use wm_api::util::worktreelinks::normalize_worktree_links;
use wm_api::{Error, Result, errf};
use wm_db::models::WorkspaceEnvVar;
use wm_db::queries::{
    CreateEnvVarParams, CreateRunCommandParams, CreateSharedEnvVarParams, CreateTemplateParams,
    CreateWorkspaceEnvVarParams,
};
use wm_db::{Q, bool_int, default_mode, default_run_name, env_store, normalize_env_options};

use super::Ops;
use super::apps::normalize_workspace_color;
use super::runconfig::check_config_kind;
use super::shared::shared_var_as_env;

fn to_slash(p: &Path) -> String {
    p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
}

/// `time.Now().UTC().Format(time.RFC3339)`.
fn rfc3339_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Civil from days (Howard Hinnant).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

impl Ops {
    /// Bundles a workspace. `trusted` says whether the caller may receive
    /// secrets (the GUI): for any other client, a request for "include" is
    /// exported as "placeholder", so private=false values never reach an agent.
    pub fn workspaces_export(
        &self,
        id: i64,
        opts: t::WorkspaceExportOptions,
        trusted: bool,
    ) -> Result<t::WorkspaceBundle> {
        let mut mode = opts.secrets.clone();
        match mode.as_str() {
            "" => mode = t::SECRETS_PLACEHOLDER.to_string(),
            t::SECRETS_EXCLUDE | t::SECRETS_PLACEHOLDER | t::SECRETS_INCLUDE => {}
            _ => {
                return Err(Error::invalid(
                    "secrets must be exclude, placeholder or include",
                ));
            }
        }
        if mode == t::SECRETS_INCLUDE && !trusted {
            mode = t::SECRETS_PLACEHOLDER.to_string();
        }
        let ws = self.db.with(|q| q.get_workspace_t(id))?;
        let apps = self.db.with(|q| q.list_apps_by_workspace_t(id))?;
        let paths: Vec<String> = apps.iter().map(|a| a.project_path.clone()).collect();
        let root = common_root(&paths);
        // The bundle carries the logo image itself; a logo file that has gone
        // missing is left out rather than failing the export.
        let logo = match self.workspaces_logo(id) {
            Ok(u) if !u.is_empty() => Some(u),
            _ => None,
        };
        let mut bundle = t::WorkspaceBundle {
            format: t::WORKSPACE_BUNDLE_FORMAT.to_string(),
            version: t::WORKSPACE_BUNDLE_BASE_VERSION,
            exported_at: rfc3339_now(),
            secrets: mode.clone(),
            source_root: to_slash(Path::new(&root)),
            workspace: t::BundleWorkspace {
                name: ws.name.clone(),
                icon: logo,
                color: ws.color.clone(),
                shared_sets: Vec::new(),
            },
            apps: Vec::new(),
        };
        let include = mode == "include";
        self.db.with(|q| {
            let shared_sets = q.list_workspace_config_sets(id)?;
            for s in shared_sets {
                let rows = q.list_workspace_env_vars(s.id)?;
                let mut bs = t::BundleSharedSet {
                    name: s.name.clone(),
                    ..Default::default()
                };
                if include {
                    let p = q.env_provider(true, s.id)?;
                    if !p.command.is_empty() {
                        bs.env_provider = Some(p);
                        if bundle.version < 3 {
                            bundle.version = 3;
                        }
                    }
                }
                for r in &rows {
                    if let Some(bv) = bundle_env_var(&shared_var_as_env(r), &mode) {
                        bs.vars.push(bv);
                    }
                }
                bundle.workspace.shared_sets.push(bs);
            }
            if !bundle.workspace.shared_sets.is_empty() && bundle.version < 2 {
                bundle.version = 2;
            }
            let mut used = HashSet::new();
            for a in &apps {
                let mut ba = t::BundleApp {
                    key: unique_key(&slug(&a.name), &mut used),
                    name: a.name.clone(),
                    exclude_from_start_all: a.exclude_from_start_all,
                    ..Default::default()
                };
                match relative_to(&root, &a.project_path) {
                    Some(rel) if !root.is_empty() => ba.path = rel,
                    _ => {
                        ba.path = to_slash(Path::new(&a.project_path));
                        ba.absolute = true;
                    }
                }
                if let Some(n) = &a.active_config_set_name {
                    ba.active_config_set = n.clone();
                }
                let sets = q.list_config_sets_by_app_t(a.id)?;
                for set in &sets {
                    let d = q.config_set_detail_t(set)?;
                    let mut cs = bundle_config_set(&d, &mode);
                    if !cs.commands.is_empty() {
                        bundle.version = 4;
                    }
                    if include {
                        let p = q.env_provider(false, set.id)?;
                        if !p.command.is_empty() {
                            cs.env_provider = Some(p);
                            if bundle.version < 3 {
                                bundle.version = 3;
                            }
                        }
                    }
                    ba.config_sets.push(cs);
                }
                ba.worktree_links = q.list_worktree_links_t(a.id)?;
                bundle.apps.push(ba);
            }
            Ok(())
        })?;
        Ok(bundle)
    }

    /// Creates a workspace from a bundle in one transaction, or with `dry_run`
    /// reports what it would create.
    pub fn workspaces_import(
        &self,
        bundle: t::WorkspaceBundle,
        opts: t::WorkspaceImportOptions,
    ) -> Result<t::WorkspaceImportResult> {
        if bundle.format != t::WORKSPACE_BUNDLE_FORMAT {
            return Err(Error::invalid("not a workspace bundle"));
        }
        if bundle.version < 1 || bundle.version > t::WORKSPACE_BUNDLE_VERSION {
            return Err(errf!(
                Invalid,
                "unsupported bundle version {} (this build reads up to {})",
                bundle.version,
                t::WORKSPACE_BUNDLE_VERSION
            ));
        }
        let mut name = opts.name.trim().to_string();
        if name.is_empty() {
            name = bundle.workspace.name.trim().to_string();
        }
        if name.is_empty() {
            return Err(Error::invalid("name is required"));
        }
        let color = normalize_workspace_color(bundle.workspace.color.as_deref())
            .map_err(|e| Error::invalid(e.message))?;
        let mut base = opts.base_folder.trim().to_string();
        if base.is_empty() {
            base = from_slash(&bundle.source_root);
        }

        validate_bundle_shared(&bundle.workspace.shared_sets, &bundle.apps)
            .map_err(Error::invalid)?;

        let mut planned: Vec<(t::BundleApp, String)> = Vec::with_capacity(bundle.apps.len());
        let mut result = t::WorkspaceImportResult {
            name: name.clone(),
            dry_run: opts.dry_run,
            ..Default::default()
        };
        let mut keys = HashSet::new();
        for (i, a) in bundle.apps.iter().enumerate() {
            let mut a = a.clone();
            a.name = a.name.trim().to_string();
            if a.name.is_empty() {
                return Err(errf!(Invalid, "app {} has no name", i + 1));
            }
            if a.key.is_empty() {
                a.key = (i + 1).to_string();
            }
            if !keys.insert(a.key.clone()) {
                return Err(errf!(Invalid, "app key {:?} is used twice", a.key));
            }
            let folder = import_folder(
                &a,
                &base,
                opts.folders.get(&a.key).map(String::as_str).unwrap_or(""),
            )
            .map_err(|e| errf!(Invalid, "{}: {}", a.name, e))?;
            validate_bundle_app(&mut a).map_err(|e| errf!(Invalid, "{}: {}", a.name, e))?;
            let mut info = t::WorkspaceImportApp {
                key: a.key.clone(),
                name: a.name.clone(),
                folder: folder.clone(),
                config_sets: a.config_sets.len() as i64,
                ..Default::default()
            };
            if !Path::new(&folder).is_dir() {
                info.folder_missing = true;
            }
            for cs in &a.config_sets {
                info.env_vars += cs.env_vars.len() as i64;
                info.env_vars += cs.shared_keys.len() as i64;
                info.templates += cs.templates.len() as i64;
                info.empty_env_vars += cs.env_vars.iter().filter(|v| v.redacted).count() as i64;
                info.empty_templates += cs.templates.iter().filter(|t| t.redacted).count() as i64;
                for l in cs.commands.values() {
                    info.commands += l.commands.len() as i64;
                }
            }
            result.apps.push(info);
            planned.push((a, folder));
        }
        if opts.dry_run {
            return Ok(result);
        }

        // A bundle may come from anywhere (or an older build that stored other
        // values in icon): an unusable logo is dropped, not an error. A stored
        // file is removed again unless the import commits.
        let _g = self.logos_mu.lock().unwrap();
        let mut logo: Option<String> = None;
        if let Some(icon) = bundle.workspace.icon.as_deref().filter(|i| !i.is_empty())
            && let Ok(stored) = self.store_logo_data(Some(icon))
        {
            logo = stored.name;
        }
        let res = self.db.tx(|q| {
            let ws = q.create_workspace(&name, logo.as_deref(), color.as_deref())?;
            let shared = import_shared_sets(q, ws.id, &bundle.workspace.shared_sets)?;
            let mut app_ids = Vec::new();
            for (src, folder) in &planned {
                let app = q.create_app(ws.id, &src.name, folder)?;
                if src.exclude_from_start_all {
                    q.set_app_exclude_from_start_all(1, app.id)?;
                }
                let sets = if src.config_sets.is_empty() {
                    vec![t::BundleConfigSet {
                        name: "Default".into(),
                        ..Default::default()
                    }]
                } else {
                    src.config_sets.clone()
                };
                let active = sets[0].name.clone();
                let mut active_id = 0i64;
                for cs in &sets {
                    let set = q.create_config_set(app.id, &cs.name)?;
                    if cs.name == src.active_config_set || (active_id == 0 && cs.name == active) {
                        active_id = set.id;
                    }
                    import_config_set(q, set.id, cs)?;
                    link_imported_shared(q, set.id, cs, &shared)?;
                }
                q.set_active_config_set(Some(active_id), app.id)?;
                for (i, link) in src.worktree_links.iter().enumerate() {
                    q.create_worktree_link(app.id, link, i as i64)?;
                }
                app_ids.push(app.id);
            }
            Ok((ws.id, app_ids))
        });
        match res {
            Ok((ws_id, app_ids)) => {
                result.workspace_id = ws_id;
                result.app_ids = app_ids;
                self.changed("workspace", &[ws_id]);
                self.changed("app", &result.app_ids);
                Ok(result)
            }
            Err(e) => {
                if let Some(l) = &logo {
                    let _ = wm_db::logos::remove_logo(self.db.data_dir(), l);
                }
                Err(e.into())
            }
        }
    }
}

/// A variable as a bundle writes it under a secrets mode; `None` means it is
/// left out.
fn bundle_env_var(v: &t::EnvVar, mode: &str) -> Option<t::BundleEnvVar> {
    let secret = v.private;
    if secret && mode == t::SECRETS_EXCLUDE {
        return None;
    }
    if secret && mode == t::SECRETS_PLACEHOLDER {
        return Some(t::BundleEnvVar {
            key: v.key.clone(),
            value: t::SECRET_PLACEHOLDER.to_string(),
            redacted: true,
            ..Default::default()
        });
    }
    Some(t::BundleEnvVar {
        key: v.key.clone(),
        value: v.value.clone(),
        private: v.private,
        options: v.options.clone(),
        selected: v.selected.clone(),
        redacted: false,
    })
}

fn bundle_config_set(d: &t::ConfigSetDetail, mode: &str) -> t::BundleConfigSet {
    let mut out = t::BundleConfigSet {
        name: d.config_set.name.clone(),
        ..Default::default()
    };
    for v in &d.env_vars {
        let Some(bv) = bundle_env_var(v, mode) else {
            continue;
        };
        if v.shared_var_id.is_some() {
            // A shared row is recorded as a link, not copied: the workspace owns it.
            out.shared_keys.push(v.key.clone());
            continue;
        }
        out.env_vars.push(bv);
    }
    match (&d.config_set.shared_set_name, out.shared_keys.is_empty()) {
        (Some(n), false) => out.shared_set = n.clone(),
        _ => out.shared_keys = Vec::new(),
    }
    for tpl in &d.templates {
        let secret = tpl.private;
        if secret && mode == t::SECRETS_EXCLUDE {
            continue;
        }
        if secret && mode == t::SECRETS_PLACEHOLDER {
            out.templates.push(t::BundleTemplate {
                file_path: tpl.file_path.clone(),
                content: t::SECRET_PLACEHOLDER.to_string(),
                redacted: true,
                ..Default::default()
            });
        } else {
            out.templates.push(t::BundleTemplate {
                file_path: tpl.file_path.clone(),
                content: tpl.content.clone(),
                private: tpl.private,
                redacted: false,
            });
        }
    }
    for c in &d.run_configs {
        out.commands.insert(
            c.kind.clone(),
            t::BundleCommandList {
                name: c.name.clone(),
                detect_ready: Some(c.detect_ready),
                mode: c.mode.clone(),
                commands: c
                    .commands
                    .iter()
                    .map(|cmd| t::BundleCommand {
                        label: cmd.label.clone(),
                        command: cmd.command.clone(),
                    })
                    .collect(),
            },
        );
    }
    out
}

fn import_config_set(q: &Q<'_>, set_id: i64, cs: &t::BundleConfigSet) -> wm_db::Result<()> {
    if let Some(p) = &cs.env_provider {
        validate_bundle_provider(p, false)?;
        q.save_env_provider(false, set_id, p)?;
    }
    for v in &cs.env_vars {
        let (mut value, mut private, mut opts) = (v.value.clone(), v.private, v.options.clone());
        if v.redacted {
            value = String::new();
            private = true;
            opts = Vec::new();
        }
        let (value, options, selected) = env_store(&value, &opts, &v.selected)?;
        q.create_env_var(&CreateEnvVarParams {
            config_set_id: set_id,
            key: v.key.clone(),
            value,
            private: bool_int(private),
            options,
            selected,
        })?;
    }
    for tpl in &cs.templates {
        let (mut content, mut private) = (tpl.content.clone(), tpl.private);
        if tpl.redacted {
            content = String::new();
            private = true;
        }
        q.create_template(&CreateTemplateParams {
            config_set_id: set_id,
            file_path: tpl.file_path.clone(),
            content,
            private: bool_int(private),
        })?;
    }
    for (kind, list) in &cs.commands {
        let mut mode = list.mode.clone();
        if mode.is_empty() {
            mode = default_mode(kind).to_string();
        }
        let cfg = q.create_run_config(set_id, kind, &mode)?;
        let mut name = list.name.clone();
        let mut ready = t::is_serving(kind);
        if name.is_empty() {
            name = default_run_name(kind);
        }
        if let Some(r) = list.detect_ready {
            ready = r;
        }
        q.update_run_config_details(&name, bool_int(ready), cfg.id)?;
        for (i, c) in list.commands.iter().enumerate() {
            q.create_run_command(&CreateRunCommandParams {
                run_config_id: cfg.id,
                label: c.label.clone(),
                command: c.command.clone(),
                sort_order: i as i64,
            })?;
        }
    }
    Ok(())
}

/// Go's `path.Clean` (slash paths).
fn posix_clean(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

fn has_volume_name(p: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Checks and normalizes what import writes into the database, since a bundle
/// is untrusted input. Errors are plain messages.
fn validate_bundle_app(a: &mut t::BundleApp) -> std::result::Result<(), String> {
    let mut seen_set = HashSet::new();
    for cs in &mut a.config_sets {
        cs.name = cs.name.trim().to_string();
        if cs.name.is_empty() {
            return Err("a config set has no name".into());
        }
        if !seen_set.insert(cs.name.clone()) {
            return Err(format!("config set {:?} is listed twice", cs.name));
        }
        let mut seen = HashSet::new();
        for v in &mut cs.env_vars {
            let k = v.key.trim().to_string();
            if k.is_empty() || !seen.insert(k.clone()) {
                return Err(format!(
                    "config set {:?}: env var key {:?} is empty or repeated",
                    cs.name, k
                ));
            }
            v.key = k.clone();
            v.options = normalize_env_options(&v.options)
                .map_err(|e| format!("config set {:?}: env var {:?}: {}", cs.name, k, e))?;
        }
        let mut seen = HashSet::new();
        for tpl in &mut cs.templates {
            let p = posix_clean(&tpl.file_path.trim().replace('\\', "/"));
            if p == "."
                || p == ".."
                || p.starts_with("../")
                || p.starts_with('/')
                || has_volume_name(&p)
            {
                return Err(format!(
                    "config set {:?}: template path {:?} must stay inside the app folder",
                    cs.name, tpl.file_path
                ));
            }
            if !seen.insert(p.clone()) {
                return Err(format!(
                    "config set {:?}: template {:?} is listed twice",
                    cs.name, p
                ));
            }
            tpl.file_path = p;
        }
        let mut config_names = HashSet::new();
        for (kind, l) in cs.commands.iter_mut() {
            check_config_kind(kind).map_err(|e| e.message)?;
            let mut name = l.name.trim().to_string();
            if name.is_empty() {
                name = default_run_name(kind);
            }
            if name.len() > 128 {
                return Err("run configuration name is too long".into());
            }
            if !config_names.insert(name.to_lowercase()) {
                return Err(format!("duplicate run configuration name {name:?}"));
            }
            l.name = name.clone();
            for cmd in &l.commands {
                if cmd.command.trim().is_empty() {
                    return Err(format!("configuration {name:?} has an empty command"));
                }
            }
            if !l.mode.is_empty() && l.mode != "parallel" && l.mode != "sequential" {
                return Err(format!(
                    "config set {:?}: unknown mode {:?}",
                    cs.name, l.mode
                ));
            }
        }
    }
    a.worktree_links = normalize_worktree_links(&a.worktree_links)?;
    Ok(())
}

fn from_slash(p: &str) -> String {
    if cfg!(windows) {
        p.replace('/', "\\")
    } else {
        p.to_string()
    }
}

/// Decides where an imported app lives: an explicit override, an absolute path
/// from the bundle, or the bundle's relative path under `base`.
fn import_folder(a: &t::BundleApp, base: &str, over: &str) -> std::result::Result<String, String> {
    let o = over.trim();
    if !o.is_empty() {
        return abs(Path::new(o)).map(|p| p.to_string_lossy().into_owned());
    }
    let rel = from_slash(a.path.trim());
    if rel.is_empty() {
        return Err("the bundle has no folder for this app".into());
    }
    if a.absolute {
        return Ok(clean(Path::new(&rel)).to_string_lossy().into_owned());
    }
    let rel_path = Path::new(&rel);
    let has_prefix = rel_path
        .components()
        .next()
        .is_some_and(|c| matches!(c, Component::Prefix(_)));
    if rel_path.is_absolute() || has_prefix {
        return Err(format!("folder {:?} should be relative", a.path));
    }
    if base.is_empty() {
        return Err("choose a base folder".into());
    }
    // `Join` of a rooted-but-not-absolute path (Windows `\x`) stays under base.
    let rel_trim = rel.trim_start_matches(['/', '\\']);
    let base_clean = clean(Path::new(base));
    let full = clean(&base_clean.join(rel_trim));
    if full.strip_prefix(&base_clean).is_err() {
        return Err(format!("folder {:?} leaves the base folder", a.path));
    }
    abs(&full).map(|p| p.to_string_lossy().into_owned())
}

/// The deepest folder holding every path (the parent of the one path when
/// there is one), or "" when they share none.
fn common_root(paths: &[String]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    let mut root: PathBuf = clean(Path::new(first))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| clean(Path::new(first)));
    loop {
        let r = root.to_string_lossy().into_owned();
        if paths.iter().all(|p| relative_to(&r, p).is_some()) {
            return r;
        }
        match root.parent() {
            Some(parent) if parent != root => root = parent.to_path_buf(),
            _ => return String::new(),
        }
    }
}

/// `p` relative to `root` with forward slashes, when `p` is root or inside it.
fn relative_to(root: &str, p: &str) -> Option<String> {
    if root.is_empty() {
        return None;
    }
    let root = clean(Path::new(root));
    let full = clean(Path::new(p));
    let rel = full.strip_prefix(&root).ok()?;
    let s = to_slash(rel);
    Some(if s.is_empty() { ".".to_string() } else { s })
}

fn slug(name: &str) -> String {
    let mut b = String::new();
    for r in name.to_lowercase().chars() {
        if r.is_ascii_lowercase() || r.is_ascii_digit() {
            b.push(r);
        } else if !b.is_empty() && !b.ends_with('-') {
            b.push('-');
        }
    }
    let s = b.trim_matches('-');
    if s.is_empty() { "app".into() } else { s.into() }
}

fn unique_key(k: &str, used: &mut HashSet<String>) -> String {
    let mut key = k.to_string();
    let mut n = 2;
    while used.contains(&key) {
        key = format!("{k}-{n}");
        n += 1;
    }
    used.insert(key.clone());
    key
}

/// A shared set created by an import: its id and variables by key.
#[derive(Default)]
struct ImportedShared {
    id: i64,
    vars: HashMap<String, WorkspaceEnvVar>,
}

/// Checks the shared sets of a bundle and every link to them, since a bundle is
/// untrusted input.
fn validate_bundle_shared(
    sets: &[t::BundleSharedSet],
    apps: &[t::BundleApp],
) -> std::result::Result<(), String> {
    let mut by_name: HashMap<String, HashSet<String>> = HashMap::new();
    for (i, s) in sets.iter().enumerate() {
        let name = s.name.trim().to_string();
        if name.is_empty() {
            return Err(format!("shared set {} has no name", i + 1));
        }
        if by_name.contains_key(&name) {
            return Err(format!("shared set {name:?} is used twice"));
        }
        let mut keys = HashSet::new();
        for v in &s.vars {
            if v.key.trim().is_empty() {
                return Err(format!("shared set {name:?} has a variable without a key"));
            }
            if !keys.insert(v.key.clone()) {
                return Err(format!("shared set {:?} has {} twice", name, v.key));
            }
        }
        by_name.insert(name, keys);
    }
    for a in apps {
        for cs in &a.config_sets {
            if cs.shared_set.is_empty() {
                if !cs.shared_keys.is_empty() {
                    return Err(format!(
                        "{} / {} lists shared variables but no shared set",
                        a.name, cs.name
                    ));
                }
                continue;
            }
            let Some(keys) = by_name.get(&cs.shared_set) else {
                return Err(format!(
                    "{} / {} links to shared set {:?}, which the bundle does not have",
                    a.name, cs.name, cs.shared_set
                ));
            };
            let own: HashSet<&str> = cs.env_vars.iter().map(|v| v.key.as_str()).collect();
            let mut seen = HashSet::new();
            for k in &cs.shared_keys {
                if !keys.contains(k) {
                    return Err(format!(
                        "{} / {} takes {}, which shared set {:?} does not have",
                        a.name, cs.name, k, cs.shared_set
                    ));
                }
                if own.contains(k.as_str()) || !seen.insert(k.as_str()) {
                    return Err(format!("{} / {} has {} twice", a.name, cs.name, k));
                }
            }
        }
    }
    Ok(())
}

/// Creates a bundle's shared sets for a new workspace.
fn import_shared_sets(
    q: &Q<'_>,
    workspace_id: i64,
    sets: &[t::BundleSharedSet],
) -> wm_db::Result<HashMap<String, ImportedShared>> {
    let mut out = HashMap::new();
    for s in sets {
        let name = s.name.trim().to_string();
        let row = q.create_workspace_config_set(workspace_id, &name)?;
        let mut is = ImportedShared {
            id: row.id,
            vars: HashMap::new(),
        };
        for v in &s.vars {
            let (mut value, mut private, mut opts) =
                (v.value.clone(), v.private, v.options.clone());
            if v.redacted {
                value = String::new();
                private = true;
                opts = Vec::new();
            }
            let (value, options, selected) = env_store(&value, &opts, &v.selected)?;
            let vr = q.create_workspace_env_var(&CreateWorkspaceEnvVarParams {
                workspace_config_set_id: row.id,
                key: v.key.trim().to_string(),
                value,
                private: bool_int(private),
                options,
                selected,
            })?;
            is.vars.insert(vr.key.clone(), vr);
        }
        if let Some(p) = &s.env_provider {
            validate_bundle_provider(p, true)?;
            q.save_env_provider(true, row.id, p)?;
        }
        out.insert(name, is);
    }
    Ok(out)
}

/// Links an imported config set to its shared set and takes the variables its
/// bundle lists.
fn link_imported_shared(
    q: &Q<'_>,
    set_id: i64,
    cs: &t::BundleConfigSet,
    shared: &HashMap<String, ImportedShared>,
) -> wm_db::Result<()> {
    if cs.shared_set.is_empty() {
        return Ok(());
    }
    let empty = ImportedShared::default();
    let is = shared.get(cs.shared_set.trim()).unwrap_or(&empty);
    q.set_config_set_shared_set(Some(is.id), set_id)?;
    for key in &cs.shared_keys {
        let v = is.vars.get(key).cloned().unwrap_or_default();
        q.create_shared_env_var(&CreateSharedEnvVarParams {
            config_set_id: set_id,
            key: v.key.clone(),
            value: v.value.clone(),
            private: v.private,
            options: v.options.clone(),
            selected: v.selected.clone(),
            shared_var_id: Some(v.id),
        })?;
    }
    Ok(())
}

fn validate_bundle_provider(p: &t::EnvProvider, shared: bool) -> wm_db::Result<()> {
    if p.timeout < 0
        || p.timeout > 600
        || (shared && !p.command.is_empty() && !Path::new(&p.directory).is_absolute())
    {
        return Err(wm_db::Error::msg(
            "Invalid dynamic environment configuration",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "workspaceio_tests.rs"]
mod tests;
