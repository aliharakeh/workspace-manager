//! Project path helpers. Errors are user-facing messages (`String`), as in Go.

use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Lexically cleans a path (Go `filepath.Clean`): drops `.`, resolves `..`
/// without touching the file system.
pub fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut depth = 0usize; // normal components pushed after the root/prefix
    let mut rooted = false;
    for c in path.components() {
        match c {
            Component::Prefix(_) => out.push(c.as_os_str()),
            Component::RootDir => {
                rooted = true;
                out.push(c.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth > 0 {
                    out.pop();
                    depth -= 1;
                } else if !rooted {
                    out.push("..");
                }
            }
            Component::Normal(s) => {
                out.push(s);
                depth += 1;
            }
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Go `filepath.Abs`: joins a relative path to the working directory and
/// cleans it.
pub fn abs(path: &Path) -> Result<PathBuf, String> {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(path)
    };
    Ok(clean(&full))
}

fn is_inside(root: &Path, full: &Path) -> bool {
    clean(full).starts_with(clean(root))
}

/// Path with `/` separators (Go `filepath.ToSlash`).
fn to_slash(p: &Path) -> String {
    p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
}

/// Checks that a project path is an existing directory. Returns its absolute
/// form.
pub fn validate_project_path(project_path: &str) -> Result<PathBuf, String> {
    let trimmed = project_path.trim();
    if trimmed.is_empty() {
        return Err("project_path is required".into());
    }
    let resolved = abs(Path::new(trimmed))?;
    match std::fs::metadata(&resolved) {
        Ok(m) if m.is_dir() => Ok(resolved),
        Ok(_) => Err(format!("Path is not a directory: {}", resolved.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Err(format!("Path does not exist: {}", resolved.display()))
        }
        Err(_) => Err(format!("Cannot access path: {}", resolved.display())),
    }
}

fn clean_relative(relative_path: &str) -> String {
    relative_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

/// Resolves an existing file inside the project; rejects paths that escape it.
pub fn resolve_project_file(project_path: &Path, relative_path: &str) -> Result<PathBuf, String> {
    let cleaned = clean_relative(relative_path);
    if cleaned.is_empty() {
        return Err("file path is required".into());
    }
    let root = abs(project_path)?;
    let full = abs(&root.join(&cleaned))?;
    if !is_inside(&root, &full) {
        return Err("Path escapes project directory".into());
    }
    match std::fs::metadata(&full) {
        Ok(m) if m.is_dir() => Err(format!("Not a file: {cleaned}")),
        Ok(_) => Ok(full),
        Err(e) if e.kind() == ErrorKind::NotFound => Err(format!("File not found: {cleaned}")),
        Err(_) => Err(format!("Cannot access file: {cleaned}")),
    }
}

/// Reads a project file. Returns the content (invalid UTF-8 is replaced) and
/// the slash-separated path relative to the project.
pub fn read_project_file(
    project_path: &Path,
    relative_path: &str,
) -> Result<(String, String), String> {
    let full = resolve_project_file(project_path, relative_path)?;
    let data = std::fs::read(&full).map_err(|e| e.to_string())?;
    let root = abs(project_path).unwrap_or_default();
    match to_project_relative(&root, &full) {
        Some(rel) => Ok((String::from_utf8_lossy(&data).into_owned(), rel)),
        None => Err("Path escapes project directory".into()),
    }
}

/// The slash-separated path of `absolute_path` relative to `root_dir`, when it
/// is inside it (`.` for the root itself).
pub fn to_project_relative(root_dir: &Path, absolute_path: &Path) -> Option<String> {
    let root = abs(root_dir).ok()?;
    let full = abs(absolute_path).ok()?;
    let rel = full.strip_prefix(&root).ok()?;
    let rel = to_slash(rel);
    Some(if rel.is_empty() { ".".into() } else { rel })
}

/// Resolves a template path under the project folder; rejects paths that
/// escape it. The file need not exist.
pub fn resolve_safe_path(project_path: &Path, relative_path: &str) -> Result<PathBuf, String> {
    let cleaned = relative_path.replace('\\', "/");
    let cleaned = cleaned.trim_start_matches('/');
    let root = abs(project_path)?;
    let full = abs(&root.join(cleaned))?;
    if !is_inside(&root, &full) {
        return Err(format!(
            "Template path escapes project directory: {relative_path}"
        ));
    }
    Ok(full)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_paths() {
        assert_eq!(clean(Path::new("a/./b/../c")), Path::new("a").join("c"));
        assert_eq!(clean(Path::new("")), Path::new("."));
        assert_eq!(clean(Path::new("../a")), Path::new("..").join("a"));
    }

    #[test]
    fn validates_project_path() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            validate_project_path("  ").unwrap_err(),
            "project_path is required"
        );
        let ok = validate_project_path(dir.path().to_str().unwrap()).unwrap();
        assert!(ok.is_absolute());
        let missing = dir.path().join("nope");
        let err = validate_project_path(missing.to_str().unwrap()).unwrap_err();
        assert!(err.starts_with("Path does not exist: "), "{err}");
        std::fs::write(dir.path().join("f"), "x").unwrap();
        let err = validate_project_path(dir.path().join("f").to_str().unwrap()).unwrap_err();
        assert!(err.starts_with("Path is not a directory: "), "{err}");
    }

    #[test]
    fn resolves_and_reads_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src").join("a.txt"), "hi").unwrap();

        let (content, rel) = read_project_file(dir.path(), "\\src\\a.txt").unwrap();
        assert_eq!((content.as_str(), rel.as_str()), ("hi", "src/a.txt"));
        assert_eq!(
            read_project_file(dir.path(), "../x").unwrap_err(),
            "Path escapes project directory"
        );
        assert_eq!(
            resolve_project_file(dir.path(), " ").unwrap_err(),
            "file path is required"
        );
        assert_eq!(
            resolve_project_file(dir.path(), "src").unwrap_err(),
            "Not a file: src"
        );
        assert_eq!(
            resolve_project_file(dir.path(), "nope").unwrap_err(),
            "File not found: nope"
        );
    }

    #[test]
    fn project_relative_and_safe_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(to_project_relative(root, root).as_deref(), Some("."));
        assert_eq!(
            to_project_relative(root, &root.join("a").join("b")).as_deref(),
            Some("a/b")
        );
        assert_eq!(to_project_relative(root, &root.join("..").join("x")), None);

        let ok = resolve_safe_path(root, "/conf/app.env").unwrap();
        assert!(ok.ends_with(Path::new("conf").join("app.env")));
        let err = resolve_safe_path(root, "../x").unwrap_err();
        assert_eq!(err, "Template path escapes project directory: ../x");
    }
}
