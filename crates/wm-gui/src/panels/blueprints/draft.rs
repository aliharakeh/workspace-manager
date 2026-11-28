//! The pure parts of the blueprint panels: the editor's input, ordering, the
//! placeholder preview of the new-app dialog and the path rules.
//!
//! The placeholders must match the daemon's runner
//! (`wm-services` blueprints): `{{app_name}}`, `{{folder_name}}`, `{{app_dir}}`.

use wm_api::types::{Blueprint, BlueprintCommand, BlueprintInput};

/// Name order of the list (`localeCompare`: case-insensitive first).
pub fn sort_by_name(list: &mut [Blueprint]) {
    list.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// "0 commands", "1 command", "3 commands".
pub fn count_label(n: usize) -> String {
    format!("{n} command{}", if n == 1 { "" } else { "s" })
}

/// The save request. A blank label is `null`; commands are sent as typed.
pub fn to_input(
    name: &str,
    description: &str,
    sample_name: &str,
    create_folder: bool,
    rows: &[(String, String)],
) -> BlueprintInput {
    BlueprintInput {
        name: name.to_string(),
        description: description.to_string(),
        sample_name: sample_name.to_string(),
        create_folder,
        commands: rows
            .iter()
            .map(|(label, command)| BlueprintCommand {
                label: Some(label.trim().to_string()).filter(|l| !l.is_empty()),
                command: command.clone(),
            })
            .collect(),
    }
}

/// `handleSave`'s only client-side check.
pub fn validate(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        Err("Name is required")
    } else {
        Ok(())
    }
}

/// The index a row moves to, or `None` at the ends.
pub fn move_target(len: usize, index: usize, delta: isize) -> Option<usize> {
    let target = index as isize + delta;
    (target >= 0 && (target as usize) < len).then_some(target as usize)
}

/// The rows a blueprint opens with: its commands, or one empty row.
pub fn initial_rows(b: Option<&Blueprint>) -> Vec<(String, String)> {
    let rows: Vec<(String, String)> = b
        .map(|b| {
            b.commands
                .iter()
                .map(|c| (c.label.clone().unwrap_or_default(), c.command.clone()))
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        vec![(String::new(), String::new())]
    } else {
        rows
    }
}

// ------------------------------------------------------- new-app preview

/// Parent folder and folder name joined with the parent's own separator.
pub fn join_path(parent: &str, folder: &str) -> String {
    let sep = if parent.contains('\\') { '\\' } else { '/' };
    format!("{}{sep}{folder}", parent.trim_end_matches(['\\', '/']))
}

/// The values of the placeholders.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Vars {
    pub app_name: String,
    pub folder_name: String,
    pub app_dir: String,
}

/// Replaces `{{ app_name }}`, `{{folder_name}}` and `{{app_dir}}` (spaces
/// allowed inside the braces); anything else stays as written.
pub fn render_command(command: &str, vars: &Vars) -> String {
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let replaced = after.find("}}").and_then(|end| {
            let value = match after[..end].trim() {
                "app_name" => &vars.app_name,
                "folder_name" => &vars.folder_name,
                "app_dir" => &vars.app_dir,
                _ => return None,
            };
            Some((value, end + 2))
        });
        match replaced {
            Some((value, used)) => {
                out.push_str(value);
                rest = &after[used..];
            }
            None => {
                // Not a placeholder: keep one brace and look again after it,
                // so "{{{app_name}}}" still finds the inner one.
                out.push('{');
                rest = &rest[start + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// What the new-app dialog shows and sends, from its fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub parent: String,
    pub folder: String,
    pub app_dir: String,
    /// Where the commands run.
    pub cwd: String,
    pub commands: Vec<String>,
}

pub fn plan(
    blueprint: Option<&Blueprint>,
    name: &str,
    folder_name: &str,
    parent_path: &str,
    create_folder: bool,
) -> Plan {
    let parent = parent_path.trim().to_string();
    let folder = folder_name.trim().to_string();
    let app_dir = if !parent.is_empty() && !folder.is_empty() {
        join_path(&parent, &folder)
    } else {
        String::new()
    };
    let cwd = if create_folder {
        app_dir.clone()
    } else {
        parent.clone()
    };
    let vars = Vars {
        app_name: name.trim().to_string(),
        folder_name: folder.clone(),
        app_dir: app_dir.clone(),
    };
    let commands = blueprint
        .map(|b| {
            b.commands
                .iter()
                .map(|c| render_command(&c.command, &vars))
                .collect()
        })
        .unwrap_or_default();
    Plan {
        parent,
        folder,
        app_dir,
        cwd,
        commands,
    }
}

/// `canRun` of the dialog.
pub fn can_run(has_blueprint: bool, name: &str, plan: &Plan, browsing: bool) -> bool {
    has_blueprint
        && !name.trim().is_empty()
        && !plan.folder.is_empty()
        && !plan.parent.is_empty()
        && !browsing
}

/// Slug of an app name for the folder field; empty for a blank name.
pub fn folder_for(name: &str) -> String {
    if name.trim().is_empty() {
        String::new()
    } else {
        crate::route::slugify(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(commands: &[(&str, &str)]) -> Blueprint {
        Blueprint {
            id: 1,
            name: "Vite".into(),
            create_folder: true,
            commands: commands
                .iter()
                .map(|(l, c)| BlueprintCommand {
                    label: Some(l.to_string()).filter(|l| !l.is_empty()),
                    command: c.to_string(),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn placeholders_are_replaced_with_optional_spaces() {
        let vars = Vars {
            app_name: "My App".into(),
            folder_name: "my-app".into(),
            app_dir: "C:\\p\\my-app".into(),
        };
        assert_eq!(
            render_command(
                "bun create vite {{folder_name}} && cd {{ app_dir }} # {{app_name}}",
                &vars
            ),
            "bun create vite my-app && cd C:\\p\\my-app # My App"
        );
    }

    #[test]
    fn unknown_or_broken_placeholders_stay() {
        let vars = Vars::default();
        assert_eq!(
            render_command("{{other}} {{app_name", &vars),
            "{{other}} {{app_name"
        );
        assert_eq!(
            render_command(
                "{{{app_name}}}",
                &Vars {
                    app_name: "x".into(),
                    ..Default::default()
                }
            ),
            "{x}"
        );
        assert_eq!(render_command("plain", &vars), "plain");
        assert_eq!(render_command("{{app_name}}", &vars), "");
    }

    #[test]
    fn paths_join_with_the_parents_separator() {
        assert_eq!(join_path("C:\\Projects\\", "app"), "C:\\Projects\\app");
        assert_eq!(join_path("/home/me", "app"), "/home/me/app");
        assert_eq!(join_path("/home/me//", "app"), "/home/me/app");
    }

    #[test]
    fn plan_runs_in_the_app_folder_or_the_parent() {
        let b = bp(&[("", "echo {{app_dir}}")]);
        let p = plan(Some(&b), " Api ", " api ", " C:\\P ", true);
        assert_eq!(p.app_dir, "C:\\P\\api");
        assert_eq!(p.cwd, "C:\\P\\api");
        assert_eq!(p.commands, vec!["echo C:\\P\\api"]);
        let p = plan(Some(&b), "Api", "api", "C:\\P", false);
        assert_eq!(p.cwd, "C:\\P");
        let p = plan(Some(&b), "Api", "", "C:\\P", true);
        assert_eq!(p.app_dir, "");
        assert!(!can_run(true, "Api", &p, false));
    }

    #[test]
    fn can_run_needs_everything_and_no_open_picker() {
        let p = plan(None, "a", "a", "/p", true);
        assert!(can_run(true, "a", &p, false));
        assert!(!can_run(false, "a", &p, false));
        assert!(!can_run(true, " ", &p, false));
        assert!(!can_run(true, "a", &p, true));
    }

    #[test]
    fn folder_follows_the_name() {
        assert_eq!(folder_for("My API Server"), "my-api-server");
        assert_eq!(folder_for("  "), "");
    }

    #[test]
    fn save_input_nulls_blank_labels_and_keeps_commands() {
        let input = to_input(
            "N",
            "d",
            "s",
            false,
            &[(" ".into(), "bun i".into()), (" Build ".into(), "".into())],
        );
        assert_eq!(input.commands[0].label, None);
        assert_eq!(input.commands[1].label.as_deref(), Some("Build"));
        assert_eq!(input.commands[1].command, "");
        assert!(!input.create_folder);
    }

    #[test]
    fn rows_move_inside_the_list_only() {
        assert_eq!(move_target(3, 0, -1), None);
        assert_eq!(move_target(3, 0, 1), Some(1));
        assert_eq!(move_target(3, 2, 1), None);
        assert_eq!(move_target(3, 2, -1), Some(1));
    }

    #[test]
    fn a_blueprint_without_commands_opens_one_empty_row() {
        assert_eq!(initial_rows(None), vec![(String::new(), String::new())]);
        assert_eq!(initial_rows(Some(&bp(&[]))).len(), 1);
        assert_eq!(
            initial_rows(Some(&bp(&[("L", "c")]))),
            vec![("L".to_string(), "c".to_string())]
        );
    }

    #[test]
    fn list_is_sorted_by_name_ignoring_case_and_labels_count() {
        let mut list: Vec<Blueprint> = ["beta", "Alpha", "alpha2"]
            .iter()
            .map(|n| Blueprint {
                name: n.to_string(),
                ..Default::default()
            })
            .collect();
        sort_by_name(&mut list);
        assert_eq!(
            list.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
            ["Alpha", "alpha2", "beta"]
        );
        assert_eq!(count_label(1), "1 command");
        assert_eq!(count_label(0), "0 commands");
        assert_eq!(validate(" "), Err("Name is required"));
    }
}
