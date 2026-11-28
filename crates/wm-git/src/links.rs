//! Shared worktree paths (port of `gui/git/worktreelinks.go`): links from a
//! worktree's app folder back to the app's own one (`node_modules`, `.env`).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use wm_api::types::WorktreeLinkState;
use wm_api::util::fs::clean;
use wm_api::util::worktreelinks::normalize_worktree_links;
use wm_api::{Error, Result};

use crate::git::git;
use crate::paths::{join_slash, rel_inside};

/// The worktree path points at the app's own copy.
pub const LINK_LINKED: &str = "linked";
/// Nothing in the worktree yet; linking creates it.
pub const LINK_MISSING: &str = "missing";
/// A real file/folder is there; it is left alone.
pub const LINK_EXISTS: &str = "exists";
/// A link to somewhere else is there; left alone.
pub const LINK_OTHER: &str = "other_link";
/// The app's own folder has nothing at that path.
pub const LINK_NO_SOURCE: &str = "no_source";
/// Creating the link failed.
pub const LINK_FAILED: &str = "error";

const EXCLUDE_HEADER: &str = "# workspace-manager: shared worktree links";
/// In a linked worktree's private git folder: the shared paths chosen for that
/// worktree when it was added (one per line).
const OVERRIDE_FILE: &str = "workspace-manager-links";

/// The private git folder (`.git/worktrees/<name>`) of the linked worktree at
/// `root`, read from its `.git` file. The main worktree has none.
fn worktree_admin_dir(root: &str) -> Result<PathBuf> {
    let data = fs::read_to_string(Path::new(root).join(".git"))
        .map_err(|e| Error::failed(format!("{root} is not a linked worktree: {e}")))?;
    let Some(gitdir) = data.trim().strip_prefix("gitdir:") else {
        return Err(Error::failed(format!("{root} is not a linked worktree")));
    };
    let gitdir = PathBuf::from(gitdir.trim().replace('/', std::path::MAIN_SEPARATOR_STR));
    let gitdir = if gitdir.is_absolute() {
        gitdir
    } else {
        Path::new(root).join(gitdir)
    };
    Ok(clean(&gitdir))
}

/// The shared paths chosen for the linked worktree at `root` when it was
/// added, if it has such a list. Without one it uses the app's list.
pub fn worktree_links_override(root: &str) -> Option<Vec<String>> {
    let admin = worktree_admin_dir(root).ok()?;
    let data = fs::read_to_string(admin.join(OVERRIDE_FILE)).ok()?;
    let lines: Vec<&str> = data.lines().collect();
    normalize_worktree_links(&lines).ok()
}

/// Gives the linked worktree at `root` its own shared paths in place of the
/// app's. Git deletes the list with the worktree.
pub fn save_worktree_links_override(root: &str, paths: &[String]) -> Result<()> {
    let admin = worktree_admin_dir(root)?;
    fs::write(admin.join(OVERRIDE_FILE), format!("{}\n", paths.join("\n")))
        .map_err(|e| Error::failed(e.to_string()))
}

/// For each shared path, how the worktree app folder `dst` relates to the
/// app's own folder `src`.
pub fn worktree_link_states(src: &str, dst: &str, paths: &[String]) -> Vec<WorktreeLinkState> {
    paths
        .iter()
        .map(|p| {
            let (state, message) = link_state(&join_slash(src, p), &join_slash(dst, p));
            WorktreeLinkState {
                path: p.clone(),
                state: state.to_string(),
                message,
            }
        })
        .collect()
}

/// Creates, in the worktree app folder `dst`, a link to each shared path of the
/// app's own folder `src` that is not there yet. Existing files and folders are
/// never replaced. Created links are added to the repository's `info/exclude`
/// (`root` is the worktree root) so git does not list them: a `node_modules/`
/// ignore rule does not match a symlink.
pub fn link_worktree(src: &str, dst: &str, root: &str, paths: &[String]) -> Vec<WorktreeLinkState> {
    let mut out = worktree_link_states(src, dst, paths);
    let mut linked: Vec<PathBuf> = Vec::new();
    for s in &mut out {
        if s.state == LINK_MISSING {
            let from = join_slash(src, &s.path);
            let to = join_slash(dst, &s.path);
            match create_link(&from, &to) {
                Ok(how) => {
                    s.state = LINK_LINKED.into();
                    s.message = format!("created ({how})");
                }
                Err(e) => {
                    s.state = LINK_FAILED.into();
                    s.message = e;
                    continue;
                }
            }
        }
        if s.state == LINK_LINKED {
            linked.push(join_slash(dst, &s.path));
        }
    }
    if !linked.is_empty()
        && let Err(e) = exclude_from_git(root, &linked)
    {
        for s in &mut out {
            if s.state == LINK_LINKED && s.message.is_empty() {
                s.message = format!("git may list it as untracked: {e}");
            }
        }
    }
    out
}

/// Removes the shared-path links in the worktree app folder `dst`, leaving
/// their targets alone. Real files and folders are kept. It runs before a
/// worktree is deleted so the deletion never walks into the app's own folder.
pub fn unlink_worktree(dst: &str, paths: &[String]) -> Result<()> {
    let mut errs: Vec<String> = Vec::new();
    for p in paths {
        let to = join_slash(dst, p);
        if !is_link(&to) {
            continue;
        }
        if let Err(e) = remove_link(&to) {
            errs.push(e.to_string());
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::failed(errs.join("\n")))
    }
}

/// Removes a link without touching its target (a junction or directory
/// symlink on Windows is a directory entry and needs `remove_dir`).
fn remove_link(p: &Path) -> io::Result<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(_) => fs::remove_dir(p),
    }
}

fn link_state(src: &Path, dst: &Path) -> (&'static str, String) {
    if fs::metadata(src).is_err() {
        return (LINK_NO_SOURCE, "not found in the app folder".into());
    }
    match fs::symlink_metadata(dst) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (LINK_MISSING, String::new()),
        Err(e) => return (LINK_FAILED, e.to_string()),
        Ok(_) => {}
    }
    if fs::metadata(dst).is_ok() && same_file::is_same_file(src, dst).unwrap_or(false) {
        return (LINK_LINKED, String::new());
    }
    if is_link(dst) {
        let target = fs::read_link(dst)
            .map(|t| t.to_string_lossy().into_owned())
            .unwrap_or_default();
        return (LINK_OTHER, format!("links to {target}"));
    }
    (
        LINK_EXISTS,
        "a real copy is already there; delete it to share the app's one".into(),
    )
}

/// Reports whether `p` is a symlink or a Windows junction.
pub fn is_link(p: &Path) -> bool {
    fs::read_link(p).is_ok()
}

#[cfg(unix)]
fn symlink(from: &Path, to: &Path, _is_dir: bool) -> io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

#[cfg(windows)]
fn symlink(from: &Path, to: &Path, is_dir: bool) -> io::Result<()> {
    if is_dir {
        std::os::windows::fs::symlink_dir(from, to)
    } else {
        std::os::windows::fs::symlink_file(from, to)
    }
}

/// Links `to` at `from`. It tries a symlink first; on Windows, where that
/// needs Developer Mode or admin rights, a folder falls back to a junction and
/// a file to a hard link. It returns which kind it made.
pub fn create_link(from: &Path, to: &Path) -> std::result::Result<&'static str, String> {
    let meta = fs::metadata(from).map_err(|e| e.to_string())?;
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let sym_err = match symlink(from, to, meta.is_dir()) {
        Ok(()) => return Ok("symlink"),
        Err(e) => e,
    };
    if !cfg!(windows) {
        return Err(sym_err.to_string());
    }
    if meta.is_dir() {
        let cmd = [
            "cmd".to_string(),
            "/c".into(),
            "mklink".into(),
            "/J".into(),
            to.to_string_lossy().into_owned(),
            from.to_string_lossy().into_owned(),
        ];
        return match wm_native::run(&cmd) {
            Ok(res) if res.code == 0 => Ok("junction"),
            Ok(res) => Err(format!(
                "symlink: {sym_err}; junction: {}",
                format!("{} {}", res.stdout, res.stderr).trim()
            )),
            Err(e) => Err(format!("symlink: {sym_err}; junction: {e}")),
        };
    }
    fs::hard_link(from, to)
        .map(|_| "hard link")
        .map_err(|e| format!("symlink: {sym_err}; hard link: {e}"))
}

/// Adds each link (absolute paths inside the worktree at `root`) to the
/// repository's shared `info/exclude` as an anchored pattern.
fn exclude_from_git(root: &str, links: &[PathBuf]) -> Result<()> {
    let common = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let file = clean(
        &PathBuf::from(common.trim().replace('/', std::path::MAIN_SEPARATOR_STR))
            .join("info")
            .join("exclude"),
    );
    let data = match fs::read_to_string(&file) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::failed(e.to_string())),
    };
    let mut have: HashSet<String> = data
        .replace("\r\n", "\n")
        .split('\n')
        .map(|l| l.trim().to_string())
        .collect();
    let mut add: Vec<String> = Vec::new();
    for l in links {
        let Some(rel) = rel_inside(root, l) else {
            continue;
        };
        let pattern = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
        if have.insert(pattern.clone()) {
            add.push(pattern);
        }
    }
    if add.is_empty() {
        return Ok(());
    }
    let mut text = data;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    if !have.contains(EXCLUDE_HEADER) {
        text.push_str(EXCLUDE_HEADER);
        text.push('\n');
    }
    text.push_str(&add.join("\n"));
    text.push('\n');
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| Error::failed(e.to_string()))?;
    }
    fs::write(&file, text).map_err(|e| Error::failed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{git_info, git_worktree_add, git_worktree_remove};
    use crate::testutil::init_repo;
    use std::collections::HashMap;
    use wm_api::types::GitWorktreeAddInput;

    fn state_map(states: &[WorktreeLinkState]) -> HashMap<String, String> {
        states
            .iter()
            .map(|s| (s.path.clone(), s.state.clone()))
            .collect()
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn link_worktree_links_and_unlinks() {
        let Some(repo) = init_repo() else { return };
        let dir = repo.dir();
        fs::create_dir_all(Path::new(dir).join("node_modules/pkg")).unwrap();
        fs::write(Path::new(dir).join("node_modules/pkg/index.js"), "x").unwrap();
        fs::write(Path::new(dir).join(".env"), "A=1").unwrap();
        fs::write(Path::new(dir).join(".gitignore"), "node_modules/\n.env\n").unwrap();
        git(dir, &["add", ".gitignore"]).unwrap();
        git(
            dir,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                "ignore",
            ],
        )
        .unwrap();
        let wt = git_worktree_add(
            dir,
            GitWorktreeAddInput {
                branch: "feat".into(),
                new_branch: true,
                ..Default::default()
            },
        )
        .unwrap();
        fs::create_dir_all(Path::new(&wt).join("dist")).unwrap();

        let links = s(&["node_modules", ".env", "dist", "missing"]);
        let before = state_map(&worktree_link_states(dir, &wt, &links));
        assert_eq!(before["node_modules"], LINK_MISSING);
        assert_eq!(before[".env"], LINK_MISSING);
        assert_eq!(before["missing"], LINK_NO_SOURCE);

        fs::create_dir_all(Path::new(dir).join("dist")).unwrap();
        let states = link_worktree(dir, &wt, &wt, &links);
        let got = state_map(&states);
        assert_eq!(got["node_modules"], LINK_LINKED, "{states:?}");
        assert_eq!(got[".env"], LINK_LINKED, "{states:?}");
        assert_eq!(got["dist"], LINK_EXISTS, "a real folder must be left alone");
        assert_eq!(
            fs::read_to_string(Path::new(&wt).join("node_modules/pkg/index.js")).unwrap(),
            "x"
        );
        // Linking again is a no-op.
        let again = state_map(&link_worktree(dir, &wt, &wt, &links));
        assert_eq!(again["node_modules"], LINK_LINKED);
        // git must not list the links as untracked.
        assert_eq!(git(&wt, &["status", "--porcelain"]).unwrap(), "");

        // Removing the worktree must not touch the app's own copies.
        unlink_worktree(&wt, &links).unwrap();
        assert!(fs::symlink_metadata(Path::new(&wt).join("node_modules")).is_err());
        assert!(Path::new(&wt).join("dist").exists());
        git_worktree_remove(dir, &wt, true).unwrap();
        assert!(Path::new(dir).join("node_modules/pkg/index.js").exists());
        assert!(Path::new(dir).join(".env").exists());
    }

    #[test]
    fn worktree_links_override_roundtrip() {
        let Some(repo) = init_repo() else { return };
        let dir = repo.dir();
        assert!(
            worktree_links_override(dir).is_none(),
            "main has no own list"
        );
        assert!(
            git_worktree_add(
                dir,
                GitWorktreeAddInput {
                    branch: "bad".into(),
                    new_branch: true,
                    links: s(&["../x"]),
                    ..Default::default()
                }
            )
            .is_err()
        );
        let plain = git_worktree_add(
            dir,
            GitWorktreeAddInput {
                branch: "plain".into(),
                new_branch: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(worktree_links_override(&plain).is_none());
        let wt = git_worktree_add(
            dir,
            GitWorktreeAddInput {
                branch: "own".into(),
                new_branch: true,
                links: s(&["node_modules/", "web\\.env"]),
                ..Default::default()
            },
        )
        .unwrap();
        let got = worktree_links_override(&wt).unwrap();
        assert_eq!(got.join(","), "node_modules,web/.env");
        let info = git_info(dir).unwrap();
        let w = info
            .worktrees
            .iter()
            .find(|w| crate::paths::same_path(&w.path, &wt))
            .unwrap();
        assert_eq!(w.shared_links.len(), 2);

        // An extra path from the override is linked and unlinked like the app's.
        fs::create_dir_all(Path::new(dir).join("node_modules/pkg")).unwrap();
        let st = state_map(&link_worktree(dir, &wt, &wt, &got));
        assert_eq!(st["node_modules"], LINK_LINKED);
        unlink_worktree(&wt, &got).unwrap();
        git_worktree_remove(dir, &wt, true).unwrap();
        assert!(Path::new(dir).join("node_modules/pkg").exists());
    }

    #[test]
    fn created_link_is_detected() {
        let src = tempfile::tempdir().unwrap();
        let dst = tempfile::tempdir().unwrap().keep().join("sub").join("link");
        let how = create_link(src.path(), &dst).unwrap();
        assert!(is_link(&dst), "{how} link not detected as a link");
        assert_eq!(link_state(src.path(), &dst).0, LINK_LINKED);
    }
}
