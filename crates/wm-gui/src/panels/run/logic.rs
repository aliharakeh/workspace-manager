//! Pure logic of the run configuration editor (`command-config-panel.tsx`,
//! `run-configurations-panel.tsx`): the draft, its dirty check, validation,
//! what Save sends and what Add / Duplicate create.

use wm_api::types::{PackageScript, RunCommandInput, RunConfig, RunConfigSaveInput};

/// One command being edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftCommand {
    pub label: String,
    pub command: String,
}

/// The editable part of a run configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub detect_ready: bool,
    /// `"parallel"` or `"sequential"`.
    pub mode: String,
    pub commands: Vec<DraftCommand>,
}

impl Draft {
    /// The draft a stored configuration starts as (`acceptConfig`).
    pub fn from_config(c: &RunConfig) -> Self {
        Draft {
            name: if c.name.is_empty() {
                c.kind.clone()
            } else {
                c.name.clone()
            },
            detect_ready: c.detect_ready,
            mode: if c.mode == "sequential" {
                "sequential".into()
            } else {
                "parallel".into()
            },
            commands: c
                .commands
                .iter()
                .map(|cmd| DraftCommand {
                    label: cmd.label.clone().unwrap_or_default(),
                    command: cmd.command.clone(),
                })
                .collect(),
        }
    }

    /// What Save sends (`handleSave`): both texts trimmed, an empty label as
    /// `None`. Errors are the toasts of React.
    pub fn to_save_input(&self) -> Result<RunConfigSaveInput, &'static str> {
        if self.name.trim().is_empty() {
            return Err("Give the configuration a name");
        }
        if self.commands.iter().any(|c| c.command.trim().is_empty()) {
            return Err("Each process needs a command");
        }
        Ok(RunConfigSaveInput {
            name: Some(self.name.trim().to_string()),
            detect_ready: Some(self.detect_ready),
            mode: Some(self.mode.clone()),
            commands: Some(
                self.commands
                    .iter()
                    .map(|c| RunCommandInput {
                        label: Some(c.label.trim().to_string()).filter(|l| !l.is_empty()),
                        command: c.command.trim().to_string(),
                    })
                    .collect(),
            ),
        })
    }
}

/// The explanation under the mode toggle.
pub fn mode_hint(mode: &str) -> &'static str {
    if mode == "parallel" {
        "All commands start together."
    } else {
        "Commands run one after another; a non-zero exit stops the chain."
    }
}

/// Whether a command matches the search box (label or command, trimmed,
/// case-insensitive).
pub fn command_matches(cmd: &DraftCommand, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || cmd.label.to_lowercase().contains(&q) || cmd.command.to_lowercase().contains(&q)
}

/// Picking a package.json script for a command (`applyScript`): the command
/// becomes the script's command line and an empty label takes the script's name.
pub fn apply_script(cmd: &mut DraftCommand, script: &PackageScript) {
    cmd.command = script.command.clone();
    if cmd.label.trim().is_empty() {
        cmd.label = script.name.clone();
    }
}

/// The text of the remove confirmation (`pendingName`).
pub fn remove_description(cmd: &DraftCommand) -> String {
    let name = if !cmd.label.trim().is_empty() {
        cmd.label.trim()
    } else {
        cmd.command.trim()
    };
    if name.is_empty() {
        "This removes the command from the run config. Save to keep the change.".into()
    } else {
        format!("This removes “{name}” from the run config. Save to keep the change.")
    }
}

/// A new custom configuration key (`custom-<uuid>` in React).
pub fn new_custom_key() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!(
        "custom-{:x}-{:x}-{:x}",
        nanos,
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

/// What Add configuration creates: an empty parallel configuration, or a
/// copy of `from` (mode, readiness and commands) when duplicating.
pub fn create_input(name: &str, from: Option<&RunConfig>) -> RunConfigSaveInput {
    RunConfigSaveInput {
        name: Some(name.trim().to_string()),
        mode: Some(from.map_or("parallel".into(), |c| c.mode.clone())),
        detect_ready: Some(from.is_some_and(|c| c.detect_ready)),
        commands: Some(
            from.map(|c| {
                c.commands
                    .iter()
                    .map(|cmd| RunCommandInput {
                        label: cmd.label.clone(),
                        command: cmd.command.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        ),
    }
}

/// The suggested name of a duplicate.
pub fn duplicate_name(name: &str) -> String {
    format!("{name} copy")
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_api::types::RunCommand;

    fn config() -> RunConfig {
        RunConfig {
            id: 1,
            config_set_id: 2,
            kind: "dev".into(),
            name: "Dev".into(),
            detect_ready: true,
            mode: "sequential".into(),
            commands: vec![
                RunCommand {
                    id: 10,
                    label: Some("api".into()),
                    command: "npm run api".into(),
                    ..Default::default()
                },
                RunCommand {
                    id: 11,
                    label: None,
                    command: "npm run web".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn draft_comes_from_the_stored_configuration() {
        let d = Draft::from_config(&config());
        assert_eq!(d.name, "Dev");
        assert!(d.detect_ready);
        assert_eq!(d.mode, "sequential");
        assert_eq!(d.commands[1].label, "");
        // A nameless legacy configuration shows its kind.
        let mut c = config();
        c.name.clear();
        assert_eq!(Draft::from_config(&c).name, "dev");
        c.mode = "weird".into();
        assert_eq!(Draft::from_config(&c).mode, "parallel");
    }

    #[test]
    fn untouched_draft_equals_the_original() {
        let a = Draft::from_config(&config());
        let mut b = a.clone();
        assert_eq!(a, b);
        b.commands[0].command.push('x');
        assert_ne!(a, b);
    }

    #[test]
    fn save_requires_a_name_and_commands() {
        let mut d = Draft::from_config(&config());
        d.name = "  ".into();
        assert_eq!(d.to_save_input(), Err("Give the configuration a name"));
        d.name = "Dev".into();
        d.commands[0].command = "   ".into();
        assert_eq!(d.to_save_input(), Err("Each process needs a command"));
    }

    #[test]
    fn save_trims_and_drops_empty_labels() {
        let mut d = Draft::from_config(&config());
        d.name = " Dev server ".into();
        d.commands[0].label = "  ".into();
        d.commands[1].command = " npm start ".into();
        d.commands[1].label = " web ".into();
        let s = d.to_save_input().unwrap();
        assert_eq!(s.name.as_deref(), Some("Dev server"));
        assert_eq!(s.detect_ready, Some(true));
        assert_eq!(s.mode.as_deref(), Some("sequential"));
        let cmds = s.commands.unwrap();
        assert_eq!(cmds[0].label, None);
        assert_eq!(cmds[1].label.as_deref(), Some("web"));
        assert_eq!(cmds[1].command, "npm start");
    }

    #[test]
    fn an_empty_command_list_is_saved_as_empty() {
        let mut d = Draft::from_config(&config());
        d.commands.clear();
        assert_eq!(d.to_save_input().unwrap().commands, Some(vec![]));
    }

    #[test]
    fn search_matches_label_or_command() {
        let c = DraftCommand {
            label: "API".into(),
            command: "npm run dev".into(),
        };
        assert!(command_matches(&c, ""));
        assert!(command_matches(&c, " api "));
        assert!(command_matches(&c, "RUN"));
        assert!(!command_matches(&c, "vite"));
    }

    #[test]
    fn a_script_fills_the_command_and_an_empty_label() {
        let script = PackageScript {
            name: "dev".into(),
            script: "vite".into(),
            command: "bun run dev".into(),
        };
        let mut a = DraftCommand {
            label: "".into(),
            command: "x".into(),
        };
        apply_script(&mut a, &script);
        assert_eq!(
            (a.label.as_str(), a.command.as_str()),
            ("dev", "bun run dev")
        );
        let mut b = DraftCommand {
            label: "mine".into(),
            command: "".into(),
        };
        apply_script(&mut b, &script);
        assert_eq!(
            (b.label.as_str(), b.command.as_str()),
            ("mine", "bun run dev")
        );
    }

    #[test]
    fn remove_text_names_the_command() {
        let mut c = DraftCommand {
            label: "api".into(),
            command: "npm run api".into(),
        };
        assert_eq!(
            remove_description(&c),
            "This removes “api” from the run config. Save to keep the change."
        );
        c.label.clear();
        assert!(remove_description(&c).contains("“npm run api”"));
        c.command.clear();
        assert_eq!(
            remove_description(&c),
            "This removes the command from the run config. Save to keep the change."
        );
    }

    #[test]
    fn custom_keys_are_unique_and_prefixed() {
        let a = new_custom_key();
        let b = new_custom_key();
        assert!(a.starts_with("custom-"));
        assert_ne!(a, b);
    }

    #[test]
    fn add_creates_an_empty_parallel_config() {
        let s = create_input("  Tests ", None);
        assert_eq!(s.name.as_deref(), Some("Tests"));
        assert_eq!(s.mode.as_deref(), Some("parallel"));
        assert_eq!(s.detect_ready, Some(false));
        assert_eq!(s.commands, Some(vec![]));
    }

    #[test]
    fn duplicate_copies_mode_readiness_and_commands() {
        let c = config();
        let s = create_input(&duplicate_name(&c.name), Some(&c));
        assert_eq!(s.name.as_deref(), Some("Dev copy"));
        assert_eq!(s.mode.as_deref(), Some("sequential"));
        assert_eq!(s.detect_ready, Some(true));
        let cmds = s.commands.unwrap();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].label.as_deref(), Some("api"));
        assert_eq!(cmds[1].label, None);
    }

    #[test]
    fn mode_hints() {
        assert_eq!(mode_hint("parallel"), "All commands start together.");
        assert!(mode_hint("sequential").contains("one after another"));
    }
}
