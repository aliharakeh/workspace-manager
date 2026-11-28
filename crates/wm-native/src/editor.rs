use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::{Error, Result};
use crate::run::{hide_window, spawn_detached};

/// A code editor the app can open a project in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editor {
    pub id: &'static str,
    pub name: &'static str,
}

struct EditorDef {
    editor: Editor,
    /// Looked up on PATH, in order.
    commands: &'static [&'static str],
    /// Application name for `open -a`.
    mac_app: &'static str,
    /// `%ENV%`-prefixed globs for installs that are not on PATH.
    win_globs: &'static [&'static str],
    unix_paths: &'static [&'static str],
}

const EDITOR_DEFS: &[EditorDef] = &[
    EditorDef {
        editor: Editor {
            id: "vscode",
            name: "VS Code",
        },
        commands: &["code"],
        mac_app: "Visual Studio Code",
        win_globs: &[r"%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd"],
        unix_paths: &[],
    },
    EditorDef {
        editor: Editor {
            id: "zed",
            name: "Zed",
        },
        commands: &["zed", "zeditor"],
        mac_app: "Zed",
        win_globs: &[
            r"%LOCALAPPDATA%\Programs\Zed\bin\zed.exe",
            r"%LOCALAPPDATA%\Programs\Zed\Zed.exe",
        ],
        unix_paths: &["~/.local/bin/zed"],
    },
    EditorDef {
        editor: Editor {
            id: "intellij",
            name: "IntelliJ IDEA",
        },
        commands: &[
            "idea",
            "idea64",
            "intellij-idea-ultimate",
            "intellij-idea-community",
        ],
        mac_app: "IntelliJ IDEA",
        win_globs: &[
            r"%LOCALAPPDATA%\JetBrains\Toolbox\scripts\idea.cmd",
            r"%LOCALAPPDATA%\JetBrains\Toolbox\apps\IDEA-*\ch-*\*\bin\idea64.exe",
            r"%LOCALAPPDATA%\Programs\IntelliJ IDEA*\bin\idea64.exe",
            r"%ProgramFiles%\JetBrains\IntelliJ IDEA*\bin\idea64.exe",
        ],
        unix_paths: &[
            "/snap/bin/intellij-idea-*",
            "~/.local/share/JetBrains/Toolbox/scripts/idea",
        ],
    },
];

/// Lists the editors found on this machine.
pub fn editors() -> Vec<Editor> {
    EDITOR_DEFS
        .iter()
        .filter(|d| d.launcher().is_some())
        .map(|d| d.editor)
        .collect()
}

/// Opens `path` in the editor with the given id.
pub fn open_in_editor(id: &str, path: &str) -> Result<()> {
    let Some(d) = EDITOR_DEFS.iter().find(|d| d.editor.id == id) else {
        return Err(Error::Msg(format!("unknown editor {id:?}")));
    };
    let Some(argv) = d.launcher() else {
        return Err(Error::Msg(format!(
            "{} is not installed (or its command line launcher was not found)",
            d.editor.name
        )));
    };
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..]).arg(path);
    // Only batch launchers need hiding; hiding a GUI exe hides its window.
    let ext = Path::new(&argv[0])
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase());
    if matches!(ext.as_deref(), Some("cmd" | "bat")) {
        hide_window(&mut c);
    }
    spawn_detached(&mut c)?;
    Ok(())
}

impl EditorDef {
    /// The command (without the path argument) that starts the editor.
    fn launcher(&self) -> Option<Vec<std::ffi::OsString>> {
        for name in self.commands {
            if let Ok(p) = which::which(name) {
                return Some(vec![p.into_os_string()]);
            }
        }
        let mut patterns: Vec<String> = Vec::new();
        if cfg!(windows) {
            for g in self.win_globs {
                patterns.push(expand_win_env(g));
            }
        } else if cfg!(target_os = "macos") {
            for dir in ["/Applications".to_string(), expand_home("~/Applications")] {
                if Path::new(&dir)
                    .join(format!("{}.app", self.mac_app))
                    .exists()
                {
                    return Some(vec!["open".into(), "-a".into(), self.mac_app.into()]);
                }
            }
        } else {
            for p in self.unix_paths {
                patterns.push(expand_home(p));
            }
        }
        patterns
            .iter()
            .find_map(|p| last_glob_match(p))
            .map(|p| vec![p.into_os_string()])
    }
}

/// The last (lexically greatest) match of a glob pattern.
fn last_glob_match(pattern: &str) -> Option<PathBuf> {
    glob::glob(pattern).ok()?.filter_map(|r| r.ok()).last()
}

fn expand_win_env(g: &str) -> String {
    let get = |k: &str| std::env::var(k).unwrap_or_default();
    g.replace("%LOCALAPPDATA%", &get("LOCALAPPDATA"))
        .replace("%ProgramFiles%", &get("ProgramFiles"))
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/")
        && let Some(home) = home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    p.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_in_editor_unknown() {
        assert!(open_in_editor("nope", ".").is_err());
    }

    #[test]
    fn unknown_editor_message() {
        let e = open_in_editor("nope", ".").unwrap_err();
        assert_eq!(e.to_string(), "unknown editor \"nope\"");
    }

    #[test]
    fn editors_are_known_ids() {
        for e in editors() {
            assert!(EDITOR_DEFS.iter().any(|d| d.editor == e));
        }
    }

    #[test]
    fn glob_picks_last_match() {
        let dir = tempfile::tempdir().unwrap();
        for v in ["IDEA-1", "IDEA-3", "IDEA-2"] {
            std::fs::create_dir_all(dir.path().join(v).join("bin")).unwrap();
            std::fs::write(dir.path().join(v).join("bin").join("idea64.exe"), "").unwrap();
        }
        let pattern = dir.path().join("IDEA-*").join("bin").join("idea64.exe");
        let got = last_glob_match(&pattern.to_string_lossy()).unwrap();
        assert!(got.to_string_lossy().contains("IDEA-3"));
        assert!(last_glob_match(&dir.path().join("none-*").to_string_lossy()).is_none());
    }

    #[test]
    fn home_expansion() {
        assert_eq!(expand_home("/abs/path"), "/abs/path");
        if home_dir().is_some() {
            assert!(!expand_home("~/x").starts_with('~'));
        }
    }
}
