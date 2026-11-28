//! Template rendering, apply and restore (port of `templates.go`).
//!
//! Go rendered with raymond, passing every env value as a `SafeString` (no
//! HTML escaping). Here the `handlebars` crate renders with escaping off and
//! with a few helpers adjusted to raymond's behavior: an unknown helper or a
//! variable called with arguments renders the variable (or nothing), an
//! unknown block renders as `if`, `equal` exists and the extra `eq`/`ne`/`gt`/
//! `lt`/`and`/`or`/`not`/`len` helpers of handlebars-rust do not.

use crate::db_call;
use handlebars::{
    Context, Handlebars, Helper, HelperDef, HelperResult, Output, RenderContext, RenderError,
    Renderable, ScopedJson,
};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use wm_api::util::fs::{abs, resolve_safe_path, to_project_relative};
use wm_api::{Error, Result};
use wm_db::Db;

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn root_value<'a>(ctx: &'a Context, name: &str) -> Option<&'a Value> {
    ctx.data().get(name)
}

fn str_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `{{unknown arg}}` and `{{VAR arg}}`: raymond renders the variable when it
/// exists and nothing otherwise.
fn helper_missing(
    h: &Helper<'_>,
    _: &Handlebars<'_>,
    ctx: &Context,
    _: &mut RenderContext<'_, '_>,
    out: &mut dyn Output,
) -> HelperResult {
    if h.params().is_empty() {
        return Ok(());
    }
    if let Some(v) = root_value(ctx, h.name()) {
        out.write(&str_of(v))?;
    }
    Ok(())
}

/// `{{#VAR}}...{{else}}...{{/VAR}}` on something that is not a helper: renders
/// the block when the variable is truthy, the inverse otherwise.
fn block_helper_missing<'reg, 'rc>(
    h: &Helper<'rc>,
    r: &'reg Handlebars<'reg>,
    ctx: &'rc Context,
    rc: &mut RenderContext<'reg, 'rc>,
    out: &mut dyn Output,
) -> HelperResult {
    let on = root_value(ctx, h.name()).is_some_and(truthy);
    let branch = if on { h.template() } else { h.inverse() };
    if let Some(t) = branch {
        t.render(r, ctx, rc, out)?;
    }
    Ok(())
}

/// raymond's `equal`: `{{#equal a b}}...{{/equal}}` renders the block when the
/// two compare equal as strings (and nothing otherwise, `else` is ignored);
/// as a subexpression it yields the comparison.
struct EqualHelper;

impl HelperDef for EqualHelper {
    fn call_inner<'reg: 'rc, 'rc>(
        &self,
        h: &Helper<'rc>,
        _: &'reg Handlebars<'reg>,
        _: &'rc Context,
        _: &mut RenderContext<'reg, 'rc>,
    ) -> std::result::Result<ScopedJson<'rc>, RenderError> {
        let a = h.param(0).map(|p| str_of(p.value()));
        let b = h.param(1).map(|p| str_of(p.value()));
        Ok(ScopedJson::Derived(Value::Bool(a == b)))
    }

    fn call<'reg: 'rc, 'rc>(
        &self,
        h: &Helper<'rc>,
        r: &'reg Handlebars<'reg>,
        ctx: &'rc Context,
        rc: &mut RenderContext<'reg, 'rc>,
        out: &mut dyn Output,
    ) -> HelperResult {
        if let Some(t) = h.template() {
            let a = h.param(0).map(|p| str_of(p.value()));
            let b = h.param(1).map(|p| str_of(p.value()));
            if a == b {
                t.render(r, ctx, rc, out)?;
            }
            return Ok(());
        }
        let v = self.call_inner(h, r, ctx, rc)?;
        out.write(if v.as_json() == &Value::Bool(true) {
            "true"
        } else {
            "false"
        })?;
        Ok(())
    }
}

fn registry() -> Handlebars<'static> {
    let mut hb = Handlebars::new();
    hb.register_escape_fn(handlebars::no_escape);
    for extra in [
        "eq", "ne", "gt", "gte", "lt", "lte", "and", "or", "not", "len",
    ] {
        hb.unregister_helper(extra);
    }
    hb.register_helper("helperMissing", Box::new(helper_missing));
    hb.register_helper("blockHelperMissing", Box::new(block_helper_missing));
    hb.register_helper("equal", Box::new(EqualHelper));
    hb
}

/// Renders template `content` with `env` as the context (values verbatim, no
/// HTML escaping; missing keys render empty).
pub fn render_handlebars(content: &str, env: &HashMap<String, String>) -> Result<String> {
    let mut hb = registry();
    hb.register_template_string("t", content)
        .map_err(|e| Error::failed(e.to_string()))?;
    hb.render("t", env)
        .map_err(|e| Error::failed(e.to_string()))
}

/// Renders template content with a config set's env vars, the way
/// [`apply_templates`] does when it writes a file.
pub fn render_template(content: &str, env: &HashMap<String, String>) -> Result<String> {
    render_handlebars(content, env)
}

fn backup_root(db: &Db, app_id: i64, session_id: &str) -> PathBuf {
    db.data_dir()
        .join("backups")
        .join(app_id.to_string())
        .join(session_id)
}

/// The file, beside a session's backup folder, that lists the files
/// `apply_templates` created because they did not exist yet.
fn created_manifest(backup_dir: &Path) -> PathBuf {
    let mut s = backup_dir.as_os_str().to_owned();
    s.push(".created.json");
    PathBuf::from(s)
}

/// A file a template created. `dir` is the outermost folder (relative to the
/// target dir, slash-separated) that was created for it, or empty when its
/// folder already existed.
#[derive(serde::Serialize, serde::Deserialize)]
struct CreatedFile {
    path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    dir: String,
}

fn failed_io(e: impl std::fmt::Display) -> Error {
    Error::failed(e.to_string())
}

/// Renders config set `set_id`'s templates into `dir` (the app's project path
/// when empty), backing up the originals for [`restore_templates`]. A template
/// whose file does not exist yet creates it (with any missing folders);
/// `restore_templates` removes it again. Blocking (file system and database).
pub fn apply_templates(
    db: &Db,
    app_id: i64,
    set_id: i64,
    dir: &str,
    session_id: &str,
) -> Result<()> {
    let env = db_call(db, |q| q.env_to_record(set_id))?;
    apply_templates_with_env(db, app_id, set_id, dir, session_id, &env)
}

pub(crate) fn apply_templates_with_env(
    db: &Db,
    app_id: i64,
    set_id: i64,
    dir: &str,
    session_id: &str,
    env: &HashMap<String, String>,
) -> Result<()> {
    let app = db_call(db, |q| q.get_app_t(app_id))?;
    let dir = if dir.is_empty() {
        &app.project_path
    } else {
        dir
    };
    let templates = db_call(db, |q| q.list_templates_t(set_id))?;
    if templates.is_empty() {
        return Ok(());
    }
    let root = abs(Path::new(dir)).map_err(Error::failed)?;
    let backup_dir = backup_root(db, app_id, session_id);
    fs::create_dir_all(&backup_dir).map_err(failed_io)?;
    let result = apply_each(&templates, &root, &backup_dir, env);
    if result.is_err() {
        let _ = restore_templates(db, app_id, set_id, dir, session_id);
    }
    result
}

fn apply_each(
    templates: &[wm_api::types::Template],
    root: &Path,
    backup_dir: &Path,
    env: &HashMap<String, String>,
) -> Result<()> {
    let mut created: Vec<CreatedFile> = Vec::new();
    for template in templates {
        let target = resolve_safe_path(root, &template.file_path).map_err(Error::failed)?;
        if target == root {
            return Err(Error::failed("template path is empty"));
        }
        let rendered = render_handlebars(&template.content, env).map_err(|e| {
            Error::failed(format!(
                "failed to render template {}: {}",
                template.file_path, e.message
            ))
        })?;
        let rel = to_project_relative(root, &target).unwrap_or_default();
        match fs::metadata(&target) {
            Ok(m) if m.is_dir() => {
                return Err(Error::failed(format!(
                    "template target is a folder: {}",
                    template.file_path
                )));
            }
            Ok(_) => {
                // An existing file: back it up so restore can put it back.
                let backup_path = backup_dir.join(&rel);
                if !contains_created(&created, &rel) && !backup_path.exists() {
                    // (a file created earlier in this run, or listed twice, is
                    // already covered)
                    if let Some(parent) = backup_path.parent() {
                        fs::create_dir_all(parent).map_err(failed_io)?;
                    }
                    let data = fs::read(&target).map_err(failed_io)?;
                    fs::write(&backup_path, data).map_err(failed_io)?;
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {
                // A new file: create it (and its folders) and record it so
                // restore removes it.
                if !contains_created(&created, &rel) {
                    let parent = target.parent().unwrap_or(root);
                    let first_dir = missing_ancestor(root, parent)?;
                    fs::create_dir_all(parent).map_err(failed_io)?;
                    created.push(CreatedFile {
                        path: rel.clone(),
                        dir: first_dir,
                    });
                    if let Err(e) = write_created(backup_dir, &created) {
                        let _ = fs::remove_file(&target);
                        return Err(e);
                    }
                }
            }
            Err(e) => return Err(failed_io(e)),
        }
        fs::write(&target, rendered).map_err(failed_io)?;
    }
    Ok(())
}

fn contains_created(created: &[CreatedFile], rel: &str) -> bool {
    created.iter().any(|c| c.path == rel)
}

/// The outermost folder between `root` and `folder` that does not exist yet
/// (relative to `root`, slash-separated), or "" when `folder` already exists.
fn missing_ancestor(root: &Path, folder: &Path) -> Result<String> {
    let mut missing: Option<PathBuf> = None;
    let mut current = folder.to_path_buf();
    while current != root {
        match fs::metadata(&current) {
            Ok(m) => {
                if !m.is_dir() {
                    return Err(Error::failed(format!(
                        "not a folder: {}",
                        current.display()
                    )));
                }
                break;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => missing = Some(current.clone()),
            Err(e) => return Err(failed_io(e)),
        }
        match current.parent() {
            Some(p) if p != current => current = p.to_path_buf(),
            _ => break,
        }
    }
    Ok(missing
        .and_then(|m| to_project_relative(root, &m))
        .unwrap_or_default())
}

fn write_created(backup_dir: &Path, created: &[CreatedFile]) -> Result<()> {
    let data = serde_json::to_vec(created).map_err(failed_io)?;
    fs::write(created_manifest(backup_dir), data).map_err(failed_io)
}

fn read_created(backup_dir: &Path) -> Vec<CreatedFile> {
    fs::read(created_manifest(backup_dir))
        .ok()
        .and_then(|d| serde_json::from_slice::<Option<Vec<CreatedFile>>>(&d).ok())
        .flatten()
        .unwrap_or_default()
}

/// Calls `f` for every file below `dir`.
fn walk_files(dir: &Path, f: &mut dyn FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => walk_files(&path, f),
            Ok(_) => f(&path),
            Err(_) => {}
        }
    }
}

/// Puts back the files [`apply_templates`] replaced in `dir` (the app's
/// project path when empty) and removes the files (and folders) it created.
pub fn restore_templates(
    db: &Db,
    app_id: i64,
    _set_id: i64,
    dir: &str,
    session_id: &str,
) -> Result<()> {
    let Ok(app) = db_call(db, |q| q.get_app_t(app_id)) else {
        return Ok(());
    };
    let dir = if dir.is_empty() {
        &app.project_path
    } else {
        dir
    };
    let root = abs(Path::new(dir)).map_err(Error::failed)?;
    let backup_dir = backup_root(db, app_id, session_id);
    let created = read_created(&backup_dir);
    let backup_exists = fs::metadata(&backup_dir).is_ok();
    if !backup_exists && created.is_empty() {
        return Ok(());
    }
    // Every file in the backup folder is an original, at its path relative to
    // dir. Walking the folder (rather than the current templates) restores a
    // file even when its template was deleted during the run.
    if backup_exists {
        walk_files(&backup_dir, &mut |path| {
            let Ok(rel) = path.strip_prefix(&backup_dir) else {
                return;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            let Ok(target) = resolve_safe_path(&root, &rel) else {
                return;
            };
            let Ok(data) = fs::read(path) else {
                return;
            };
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&target, data);
        });
    }
    for c in &created {
        let Ok(target) = resolve_safe_path(&root, &c.path) else {
            continue;
        };
        if target == root {
            continue;
        }
        let _ = fs::remove_file(&target);
        if c.dir.is_empty() {
            continue;
        }
        let Ok(stop) = resolve_safe_path(&root, &c.dir) else {
            continue;
        };
        if stop == root {
            continue;
        }
        // Remove the folders created for it, innermost first, while empty.
        let mut current = target.parent().map(Path::to_path_buf);
        while let Some(cur) = current {
            let s = cur.as_os_str().len();
            if fs::remove_dir(&cur).is_err() || cur == stop || s <= stop.as_os_str().len() {
                break;
            }
            current = cur.parent().map(Path::to_path_buf);
        }
    }
    let _ = fs::remove_file(created_manifest(&backup_dir));
    // The originals are back in place by now; the backup folder is only
    // clean-up. On Windows a scanner or indexer can hold a just-read file for
    // a moment, so retry briefly and otherwise leave the folder: a stale backup
    // is harmless and must not turn a manual stop into a failed run.
    remove_all_retry(&backup_dir);
    Ok(())
}

fn remove_all_retry(dir: &Path) {
    let mut delay = Duration::from_millis(50);
    for _ in 0..5 {
        match fs::remove_dir_all(dir) {
            Ok(()) => return,
            Err(e) if e.kind() == ErrorKind::NotFound => return,
            Err(_) => {}
        }
        std::thread::sleep(delay);
        delay *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use wm_db::queries::CreateTemplateParams;

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn basic_variable_substitution() {
        let got = render_handlebars(
            "PORT={{PORT}}\nHOST={{HOST}}",
            &env(&[("PORT", "3000"), ("HOST", "localhost")]),
        )
        .unwrap();
        assert_eq!(got, "PORT=3000\nHOST=localhost");
    }

    #[test]
    fn no_html_escaping_for_special_characters() {
        let url = "postgres://user:p&ss\"w'd@localhost:5432/db?sslmode=disable&foo=bar<baz>";
        let got = render_handlebars(
            "DATABASE_URL={{DATABASE_URL}}",
            &env(&[("DATABASE_URL", url)]),
        )
        .unwrap();
        assert_eq!(got, format!("DATABASE_URL={url}"));
    }

    #[test]
    fn conditionals_and_blocks() {
        let tpl = "{{#if ENABLE_FEATURE}}feature is on{{else}}feature is off{{/if}}";
        assert_eq!(
            render_handlebars(tpl, &env(&[("ENABLE_FEATURE", "true")])).unwrap(),
            "feature is on"
        );
        assert_eq!(render_handlebars(tpl, &env(&[])).unwrap(), "feature is off");
    }

    #[test]
    fn syntax_error_returns_error() {
        assert!(render_handlebars("{{#if UNCLOSED", &env(&[])).is_err());
    }

    /// Expected values come from running the Go implementation (raymond with
    /// `SafeString` values) over the same templates and this environment.
    #[test]
    fn golden_outputs_match_raymond() {
        let e = env(&[
            ("PORT", "3000"),
            ("HOST", "localhost"),
            ("EMPTY", ""),
            ("ZERO", "0"),
            ("FLAG", "true"),
            ("URL", "postgres://u:p&ss\"w'd@h/db?a=1&b=<x>"),
            ("name.with-dot", "dotted"),
            ("A", "a"),
            ("multi", "line1\nline2"),
            ("x y", "space"),
            ("unicode", "héllo ✓"),
            ("B", "b"),
        ]);
        let cases: &[(&str, Option<&str>)] = crate::templates_golden::GOLDEN;
        let mut bad = Vec::new();
        for (tpl, want) in cases {
            let got = render_handlebars(tpl, &e).ok();
            if got.as_deref() != *want {
                bad.push(format!("{tpl:?}: want {want:?}, got {got:?}"));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Where the handlebars crate and raymond still disagree (exotic syntax no
    /// env template is expected to use). The Rust results are pinned so a
    /// change shows up; raymond's are in the comments.
    #[test]
    fn known_differences_from_raymond() {
        let e = env(&[("PORT", "3000")]);
        let rust = |t: &str| render_handlebars(t, &e).ok();
        // raymond: "" for `..` at the root.
        assert_eq!(rust("{{../PORT}}").as_deref(), Some("3000"));
        // raymond: "3000" (a string literal looks the key up).
        assert_eq!(rust("{{\"PORT\"}}"), None);
        // raymond renders nothing for a raw block.
        assert_eq!(
            rust("{{{{raw}}}} {{PORT}} {{{{/raw}}}}").as_deref(),
            Some("{{PORT}} ")
        );
        // raymond: "inverse" (mustache inverse sections are not supported here).
        assert_eq!(rust("{{^MISSING}}inverse{{/MISSING}}"), None);
        // raymond: parse errors for a stray `}` and a malformed number.
        assert_eq!(rust("{{PORT}}}").as_deref(), Some("3000}"));
        assert_eq!(rust("{{1PORT}}").as_deref(), Some(""));
    }

    #[test]
    fn apply_templates_creates_missing_files() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app = db
            .with(|q| q.create_app_t(ws.id, "demo", &dir.path().to_string_lossy()))
            .unwrap();
        let set = db.with(|q| q.create_config_set_t(app.id, "local")).unwrap();
        db.with(|q| q.upsert_env_var_by_key(set.id, "PORT", "4000", true))
            .unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        let existing = dir.path().join("src").join("app.yml");
        fs::write(&existing, "original").unwrap();
        for (path, content) in [
            ("src/app.yml", "port: {{PORT}}"),
            ("src/application-local.yml", "local: {{PORT}}"),
            ("config/deep/extra.env", "PORT={{PORT}}"),
        ] {
            db.with(|q| {
                q.create_template(&CreateTemplateParams {
                    config_set_id: set.id,
                    file_path: path.into(),
                    content: content.into(),
                    private: 0,
                })
            })
            .unwrap();
        }

        apply_templates(db, app.id, set.id, "", "s1").unwrap();
        for (path, want) in [
            (existing.clone(), "port: 4000"),
            (
                dir.path().join("src").join("application-local.yml"),
                "local: 4000",
            ),
            (
                dir.path().join("config").join("deep").join("extra.env"),
                "PORT=4000",
            ),
        ] {
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                want,
                "{}",
                path.display()
            );
        }

        restore_templates(db, app.id, set.id, "", "s1").unwrap();
        assert_eq!(fs::read_to_string(&existing).unwrap(), "original");
        for gone in [
            dir.path().join("src").join("application-local.yml"),
            dir.path().join("config"),
        ] {
            assert!(
                !gone.exists(),
                "{} should have been removed",
                gone.display()
            );
        }
        assert!(
            dir.path().join("src").exists(),
            "pre-existing folder removed"
        );
    }

    #[test]
    fn apply_failure_restores_what_it_changed() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app = db
            .with(|q| q.create_app_t(ws.id, "demo", &dir.path().to_string_lossy()))
            .unwrap();
        let set = db.with(|q| q.resolve_active(app.id)).unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "original").unwrap();
        for (path, content) in [("a.txt", "changed"), ("../escape.txt", "x")] {
            db.with(|q| {
                q.create_template(&CreateTemplateParams {
                    config_set_id: set.id,
                    file_path: path.into(),
                    content: content.into(),
                    private: 0,
                })
            })
            .unwrap();
        }
        let err = apply_templates(db, app.id, set.id, "", "s2").unwrap_err();
        assert!(err.message.contains("escapes project directory"), "{err}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "original");
    }
}
