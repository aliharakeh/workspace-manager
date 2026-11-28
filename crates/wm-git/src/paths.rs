//! Path helpers (Go's `filepath` behaviour where the git code relies on it).

use std::path::{Path, PathBuf};

use wm_api::util::fs::clean;

/// Lexically cleaned path as a string (`filepath.Clean`).
pub fn clean_str(p: impl AsRef<Path>) -> String {
    clean(p.as_ref()).to_string_lossy().into_owned()
}

/// Reports whether two paths point at the same location; case-insensitive on
/// Windows (`SamePath`).
pub fn same_path(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    let (a, b) = (clean_str(a), clean_str(b));
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

fn same_component(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The path of `target` relative to `base` when `target` is `base` itself
/// (`.`) or inside it; `None` otherwise. Both are cleaned first.
pub fn rel_inside(base: impl AsRef<Path>, target: impl AsRef<Path>) -> Option<PathBuf> {
    let base = clean(base.as_ref());
    let target = clean(target.as_ref());
    let mut t = target.components();
    for b in base.components() {
        match t.next() {
            Some(x) if same_component(b.as_os_str(), x.as_os_str()) => {}
            _ => return None,
        }
    }
    let rest: PathBuf = t.collect();
    Some(if rest.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        rest
    })
}

/// `filepath.EvalSymlinks`: resolves links, without the `\\?\` prefix on
/// Windows. Falls back to the cleaned input when the path cannot be resolved.
pub fn eval_symlinks(p: impl AsRef<Path>) -> PathBuf {
    dunce::canonicalize(p.as_ref()).unwrap_or_else(|_| clean(p.as_ref()))
}

/// Reports whether `a` and `b` are the same folder once links and short names
/// are resolved (`SameDir`).
pub fn same_dir(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    same_path(eval_symlinks(a), eval_symlinks(b))
}

/// `filepath.Join` for a git-style (slash-separated) relative path.
pub fn join_slash(base: impl AsRef<Path>, rel: &str) -> PathBuf {
    clean(
        &base
            .as_ref()
            .join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_inside_works() {
        assert_eq!(rel_inside("/a/b", "/a/b/c/d"), Some(PathBuf::from("c/d")));
        assert_eq!(rel_inside("/a/b", "/a/b"), Some(PathBuf::from(".")));
        assert_eq!(rel_inside("/a/b", "/a/bc"), None);
        assert_eq!(rel_inside("/a/b", "/a"), None);
        assert_eq!(rel_inside("/a/b", "/a/b/../x"), None);
    }

    #[test]
    fn same_path_cleans() {
        assert!(same_path("/a/b/../b", "/a/b/"));
        assert!(!same_path("/a/b", "/a/c"));
    }

    #[test]
    fn slash_join() {
        assert_eq!(
            join_slash("/r", "x/y.txt"),
            clean(&PathBuf::from("/r").join("x").join("y.txt"))
        );
    }
}
