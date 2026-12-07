//! Workspaces (create, edit, order, pin, export/import) and ready-URL
//! patterns for `wm_execute`.

use base64::Engine;
use serde_json::{Map, Value, json};
use wm_api::{Error, errf, methods};

use crate::daemon::*;

/// The logo to send: `logo` is an image file (PNG, JPEG or GIF) or `""` to
/// remove the logo; `logoData` is base64 or a data URL. `None` keeps it.
fn logo_arg(args: &Args) -> Res<Option<String>> {
    if let Some(data) = args.get("logoData").and_then(Value::as_str) {
        return Ok(Some(data.to_string()));
    }
    match args.get("logo").and_then(Value::as_str) {
        None => Ok(None),
        Some("") => Ok(Some(String::new())),
        Some(path) => {
            let path = abs_path(path);
            let bytes = std::fs::read(&path)
                .map_err(|e| errf!(NotFound, "cannot read logo {path}: {e}"))?;
            Ok(Some(
                base64::engine::general_purpose::STANDARD.encode(bytes),
            ))
        }
    }
}

pub(super) async fn handle(link: &DaemonLink, action: &str, args: &Args) -> Res<Value> {
    match action {
        "create" => {
            let name = need(args, "name", "the workspace name")?;
            let mut body = Map::new();
            body.insert("name".into(), json!(name));
            if let Some(color) = arg_opt(args, "color") {
                body.insert("color".into(), json!(color));
            }
            if let Some(logo) = logo_arg(args)? {
                body.insert("logo_data".into(), json!(logo));
            }
            link.call(methods::WORKSPACES_CREATE, Value::Object(body))
                .await
        }
        "update" => {
            let ws = resolve_workspace(link, arg_str(args, "workspace")).await?;
            let mut body = Map::new();
            if let Some(name) = arg_opt(args, "name") {
                body.insert("name".into(), json!(name));
            }
            if let Some(color) = args.get("color").and_then(Value::as_str) {
                body.insert("color".into(), json!(color));
            }
            if let Some(logo) = logo_arg(args)? {
                body.insert("logo_data".into(), json!(logo));
            }
            if body.is_empty() {
                return Err(Error::failed(
                    "nothing to update: pass name, color (\"\" clears) and/or logo (\"\" removes)",
                ));
            }
            link.call(
                methods::WORKSPACES_UPDATE,
                json!({"id": ws.id, "body": body}),
            )
            .await
        }
        "delete" => {
            let ws = resolve_workspace(link, arg_str(args, "workspace")).await?;
            link.call(methods::WORKSPACES_DELETE, json!({"id": ws.id}))
                .await
        }
        "reorder" => {
            let refs = arg_str_list(args, "ids");
            if refs.is_empty() {
                return Err(Error::failed(
                    "pass \"ids\": the workspace ids or names in order",
                ));
            }
            let mut ids = Vec::new();
            for r in &refs {
                ids.push(resolve_workspace(link, r).await?.id);
            }
            link.call(methods::WORKSPACES_REORDER, json!({"ids": ids}))
                .await
        }
        "pin" => {
            let ws = resolve_workspace(link, arg_str(args, "workspace")).await?;
            link.call(
                methods::WORKSPACES_SET_PINNED,
                json!({"id": ws.id, "pinned": arg_bool(args, "pinned", true)}),
            )
            .await
        }
        "export" => {
            let ws = resolve_workspace(link, arg_str(args, "workspace")).await?;
            let file = abs_path(need(args, "file", "the bundle file to write")?);
            // Agents get "placeholder" at most: private values never leave.
            let secrets = match arg_str(args, "secrets") {
                "" => "placeholder",
                s => s,
            };
            let bundle = link
                .call(
                    methods::WORKSPACES_EXPORT,
                    json!({"id": ws.id, "options": {"secrets": secrets}}),
                )
                .await?;
            let text = serde_json::to_string_pretty(&bundle).unwrap_or_default();
            std::fs::write(&file, text).map_err(|e| errf!(Failed, "cannot write {file}: {e}"))?;
            Ok(
                json!({"file": file, "workspace": ws.name, "secrets": bundle.get("secrets").cloned().unwrap_or(Value::Null)}),
            )
        }
        "import" => {
            let file = abs_path(need(args, "file", "the bundle file to read")?);
            let text = std::fs::read_to_string(&file)
                .map_err(|e| errf!(NotFound, "cannot read {file}: {e}"))?;
            let bundle: Value = serde_json::from_str(&text)
                .map_err(|e| errf!(Invalid, "{file} is not a workspace bundle: {e}"))?;
            let mut options = Map::new();
            if let Some(name) = arg_opt(args, "name") {
                options.insert("name".into(), json!(name));
            }
            if let Some(base) = arg_opt(args, "baseFolder") {
                options.insert("base_folder".into(), json!(abs_path(base)));
            }
            if let Some(folders) = args.get("folders").and_then(Value::as_object) {
                options.insert("folders".into(), Value::Object(folders.clone()));
            }
            if arg_bool(args, "preview", false) {
                options.insert("dry_run".into(), json!(true));
            }
            link.call(
                methods::WORKSPACES_IMPORT,
                json!({"bundle": bundle, "options": options}),
            )
            .await
        }
        other => Err(Error::failed(format!("unknown workspace action {other:?}"))),
    }
}

/// Ready-URL patterns: the regular expressions that find a served URL in
/// terminal output (global, not per app).
pub(super) async fn ready_url(link: &DaemonLink, action: &str, args: &Args) -> Res<Value> {
    let mut body = Map::new();
    for key in ["label", "pattern", "flags"] {
        if let Some(v) = args.get(key).and_then(Value::as_str) {
            body.insert(key.into(), json!(v));
        }
    }
    match action {
        "create" => {
            need(args, "label", "the pattern label")?;
            need(args, "pattern", "the regular expression")?;
            link.call(methods::READY_URL_PATTERNS_CREATE, Value::Object(body))
                .await
        }
        "update" | "delete" => {
            let id = match arg_num(args, "id") {
                Some(id) if id > 0 => id,
                _ => {
                    return Err(Error::failed(
                        "pass \"id\": the pattern id (wm_get readyUrls)",
                    ));
                }
            };
            if action == "delete" {
                return link
                    .call(methods::READY_URL_PATTERNS_DELETE, json!({"id": id}))
                    .await;
            }
            link.call(
                methods::READY_URL_PATTERNS_UPDATE,
                json!({"id": id, "body": body}),
            )
            .await
        }
        other => Err(Error::failed(format!("unknown readyUrl action {other:?}"))),
    }
}
