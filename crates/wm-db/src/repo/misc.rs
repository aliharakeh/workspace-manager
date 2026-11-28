//! Ports of `repo_templates.go`, `repo_ready_urls.go`, `repo_settings.go`,
//! `repo_worktree_links.go` and `blueprints.go`.

use crate::db::{Q, bool_int};
use crate::error::{Error, Result};
use crate::gojson;
use crate::models::{self, ReadyUrlPattern};
use crate::queries::{CreateBlueprintParams, UpdateBlueprintParams};
use std::collections::HashMap;
use wm_api::types as t;

// ---- templates -------------------------------------------------------------

pub fn template_from(row: &models::Template) -> t::Template {
    t::Template {
        id: row.id,
        config_set_id: row.config_set_id,
        file_path: row.file_path.clone(),
        content: row.content.clone(),
        private: row.private != 0,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    }
}

// ---- ready URLs ------------------------------------------------------------

pub fn ready_url_from(row: ReadyUrlPattern) -> t::ReadyUrlPattern {
    t::ReadyUrlPattern {
        id: row.id,
        key: row.key,
        label: row.label,
        pattern: row.pattern,
        flags: row.flags,
        sort_order: row.sort_order,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

/// Trims the flags, defaults an empty set to `i` and rejects anything outside
/// `gimsuy`.
pub fn normalize_flags(flags: &str) -> Result<String> {
    let mut next = flags.trim().to_string();
    if next.is_empty() {
        next = "i".to_string();
    }
    if next.chars().any(|c| !"gimsuy".contains(c)) {
        return Err(Error::msg("Invalid regex flags"));
    }
    Ok(next)
}

// ---- blueprints ------------------------------------------------------------

pub fn blueprint_from(row: &models::Blueprint) -> Result<t::Blueprint> {
    let cmds: Vec<t::BlueprintCommand> =
        serde_json::from_str::<Option<Vec<t::BlueprintCommand>>>(&row.commands)
            .map_err(|e| Error::msg(format!("Blueprint commands are corrupt: {e}")))?
            .unwrap_or_default();
    Ok(t::Blueprint {
        id: row.id,
        name: row.name.clone(),
        description: row.description.clone(),
        sample_name: row.sample_name.clone(),
        create_folder: row.create_folder != 0,
        commands: cmds,
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    })
}

/// Trims fields and drops blank commands.
fn clean_blueprint(mut input: t::BlueprintInput) -> Result<t::BlueprintInput> {
    input.name = input.name.trim().to_string();
    if input.name.is_empty() {
        return Err(Error::msg("name is required"));
    }
    input.description = input.description.trim().to_string();
    input.sample_name = input.sample_name.trim().to_string();
    let mut cmds = Vec::with_capacity(input.commands.len());
    for mut c in std::mem::take(&mut input.commands) {
        c.command = c.command.trim().to_string();
        if c.command.is_empty() {
            continue;
        }
        if let Some(label) = c.label.take() {
            let label = label.trim();
            if !label.is_empty() {
                c.label = Some(label.to_string());
            }
        }
        cmds.push(c);
    }
    input.commands = cmds;
    Ok(input)
}

const BLUEPRINT_EXISTS: &str = "A blueprint with this name already exists";

impl Q<'_> {
    pub fn list_templates_t(&self, config_set_id: i64) -> Result<Vec<t::Template>> {
        Ok(self
            .list_templates_by_config_set(config_set_id)?
            .iter()
            .map(template_from)
            .collect())
    }

    pub fn list_ready_url_patterns_t(&self) -> Result<Vec<t::ReadyUrlPattern>> {
        self.ensure_ready_url_patterns_seeded()?;
        Ok(self
            .list_ready_url_patterns()?
            .into_iter()
            .map(ready_url_from)
            .collect())
    }

    pub fn settings_map(&self) -> Result<HashMap<String, String>> {
        Ok(self
            .list_settings()?
            .into_iter()
            .map(|r| (r.key, r.value))
            .collect())
    }

    /// The app's shared worktree paths in order.
    pub fn list_worktree_links_t(&self, app_id: i64) -> Result<Vec<String>> {
        self.list_worktree_links(app_id)
    }

    /// Replaces the app's shared worktree paths with `paths`, in order.
    pub fn set_worktree_links_t(&self, app_id: i64, paths: &[String]) -> Result<()> {
        self.atomic(|q| {
            q.delete_worktree_links(app_id)?;
            for (i, p) in paths.iter().enumerate() {
                q.create_worktree_link(app_id, p, i as i64)?;
            }
            Ok(())
        })
    }

    pub fn list_blueprints_t(&self) -> Result<Vec<t::Blueprint>> {
        self.list_blueprints()?.iter().map(blueprint_from).collect()
    }

    pub fn get_blueprint_t(&self, id: i64) -> Result<t::Blueprint> {
        let row = self
            .get_blueprint(id)?
            .ok_or_else(|| Error::msg("Blueprint not found"))?;
        blueprint_from(&row)
    }

    pub fn create_blueprint_t(&self, input: t::BlueprintInput) -> Result<t::Blueprint> {
        let input = clean_blueprint(input)?;
        let row = self
            .create_blueprint(&CreateBlueprintParams {
                name: input.name,
                description: input.description,
                sample_name: input.sample_name,
                create_folder: bool_int(input.create_folder),
                commands: gojson::to_string(&input.commands)?,
            })
            .map_err(|e| e.or_unique(BLUEPRINT_EXISTS))?;
        blueprint_from(&row)
    }

    pub fn update_blueprint_t(&self, id: i64, input: t::BlueprintInput) -> Result<t::Blueprint> {
        let input = clean_blueprint(input)?;
        let row = self
            .update_blueprint(&UpdateBlueprintParams {
                name: input.name,
                description: input.description,
                sample_name: input.sample_name,
                create_folder: bool_int(input.create_folder),
                commands: gojson::to_string(&input.commands)?,
                id,
            })
            .map_err(|e| e.or_unique(BLUEPRINT_EXISTS))?
            .ok_or_else(|| Error::msg("Blueprint not found"))?;
        blueprint_from(&row)
    }
}
