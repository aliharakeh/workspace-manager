use super::fs::to_project_relative;
use regex::Regex;
use std::path::Path;
use std::process::Command;

const MAX_WALK_FILES: usize = 10_000;
const MAX_GLOB_HITS: usize = 200;

/// Translates a glob (`*`, `?`, `**`, `**/`) into an anchored regex.
fn glob_to_regex(pattern: &str) -> Result<Regex, regex::Error> {
    let mut b = String::from("^");
    let mut rest = pattern;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("**/") {
            b.push_str("(?:.*/)?");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("**") {
            b.push_str(".*");
            rest = r;
        } else {
            let ch = rest.chars().next().expect("non-empty");
            match ch {
                '*' => b.push_str("[^/]*"),
                '?' => b.push_str("[^/]"),
                c => b.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
            }
            rest = &rest[ch.len_utf8()..];
        }
    }
    b.push('$');
    Regex::new(&b)
}

/// Normalizes a glob pattern: slashes, no absolute paths, no `..`.
pub fn sanitize_glob_pattern(pattern: &str) -> Result<String, String> {
    let cleaned = pattern.trim().replace('\\', "/");
    if cleaned.is_empty() {
        return Err("pattern is required".into());
    }
    let b = cleaned.as_bytes();
    if cleaned.starts_with('/') || (b.len() >= 2 && b[1] == b':') {
        return Err("pattern must be relative to the app directory".into());
    }
    if cleaned.split('/').any(|p| p == "..") {
        return Err("pattern must not contain ..".into());
    }
    Ok(cleaned)
}

/// Tracked and untracked-but-not-ignored files, or `None` when git fails.
fn git_visible_files(root: &Path) -> Option<Vec<String>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-co", "--exclude-standard"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    Some(
        text.split('\n')
            .map(|l| l.trim().replace('\\', "/"))
            .filter(|l| !l.is_empty())
            .collect(),
    )
}

/// Pre-order walk in lexical order, skipping `.git` and `node_modules`
/// directories, stopping after `MAX_WALK_FILES` files.
fn walk_files(root: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if out.len() >= MAX_WALK_FILES {
                return;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                let name = e.file_name();
                if name == ".git" || name == "node_modules" {
                    continue;
                }
                walk(root, &path, out);
            } else if let Some(rel) = to_project_relative(root, &path) {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out
}

/// Globs under `root`, omitting gitignored files when git works. Returns the
/// matches (at most 200) and whether there were more.
pub fn search_project_files(root: &Path, pattern: &str) -> Result<(Vec<String>, bool), String> {
    let pat = sanitize_glob_pattern(pattern)?;
    let re = glob_to_regex(&pat).map_err(|e| e.to_string())?;
    let candidates = git_visible_files(root).unwrap_or_else(|| walk_files(root));
    let mut files = Vec::new();
    for f in candidates {
        if !re.is_match(&f) {
            continue;
        }
        files.push(f);
        if files.len() > MAX_GLOB_HITS {
            files.truncate(MAX_GLOB_HITS);
            return Ok((files, true));
        }
    }
    Ok((files, false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_to_regex_matches() {
        let re = glob_to_regex("**/*.env").unwrap();
        assert!(re.is_match(".env") && re.is_match("a/.env"));
        assert!(!re.is_match("a/env"));
        let re = glob_to_regex("src/?.ts").unwrap();
        assert!(re.is_match("src/a.ts") && !re.is_match("src/ab.ts") && !re.is_match("src//.ts"));
        assert!(glob_to_regex("a.b").unwrap().is_match("a.b"));
        assert!(!glob_to_regex("a.b").unwrap().is_match("axb"));
    }

    #[test]
    fn search_respects_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::write(p.join(".gitignore"), "secret.txt\n").unwrap();
        std::fs::create_dir(p.join("src")).unwrap();
        std::fs::write(p.join("keep.ts"), "a").unwrap();
        std::fs::write(p.join("secret.txt"), "no").unwrap();
        std::fs::write(p.join("src").join("app.ts"), "b").unwrap();
        let git = Command::new("git").arg("-C").arg(p).arg("init").output();
        if !git.is_ok_and(|o| o.status.success()) {
            eprintln!("git not available");
            return;
        }
        let (files, _) = search_project_files(p, "**/*.ts").unwrap();
        assert!(files.iter().any(|f| f == "keep.ts"), "{files:?}");
        assert!(files.iter().any(|f| f == "src/app.ts"), "{files:?}");
        let (all, _) = search_project_files(p, "*").unwrap();
        assert!(!all.iter().any(|f| f == "secret.txt"), "{all:?}");
    }

    #[test]
    fn search_without_git_walks() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        std::fs::create_dir_all(p.join("node_modules").join("x")).unwrap();
        std::fs::create_dir(p.join("src")).unwrap();
        std::fs::write(p.join("node_modules").join("x").join("a.ts"), "").unwrap();
        std::fs::write(p.join("src").join("b.ts"), "").unwrap();
        // The temp dir may sit inside a repository; the walk is tested directly.
        let files = walk_files(p);
        assert_eq!(files, ["src/b.ts"]);
    }

    #[test]
    fn sanitize() {
        assert!(sanitize_glob_pattern("../x").is_err());
        assert!(sanitize_glob_pattern("a/../x").is_err());
        assert!(sanitize_glob_pattern("/abs").is_err());
        assert!(sanitize_glob_pattern("C:\\x").is_err());
        assert!(sanitize_glob_pattern("  ").is_err());
        assert_eq!(sanitize_glob_pattern(" src\\*.ts ").unwrap(), "src/*.ts");
    }
}
