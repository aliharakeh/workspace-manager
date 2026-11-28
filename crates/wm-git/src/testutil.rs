//! Test helpers: throwaway git repositories.

use std::path::PathBuf;

use crate::git::git;

pub struct Repo {
    _root: tempfile::TempDir,
    dir: PathBuf,
}

impl Repo {
    pub fn dir(&self) -> &str {
        self.dir.to_str().unwrap()
    }
}

pub fn git_available() -> bool {
    wm_native::run(&["git", "--version"])
        .map(|r| r.code == 0)
        .unwrap_or(false)
}

/// A repository `<tmp>/repo` on `main` with one empty commit; `None` (skip the
/// test) when git is not installed.
pub fn init_repo() -> Option<Repo> {
    if !git_available() {
        return None;
    }
    let root = tempfile::tempdir().unwrap();
    // Resolve short names/links so paths compare with git's output.
    let base = crate::paths::eval_symlinks(root.path());
    let dir = base.join("repo");
    std::fs::create_dir(&dir).unwrap();
    for args in [
        &["init", "-b", "main"][..],
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-m",
            "init",
        ][..],
    ] {
        git(&dir, args).unwrap();
    }
    Some(Repo { _root: root, dir })
}
