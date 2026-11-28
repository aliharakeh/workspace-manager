/// Cleans the shared paths an app's worktrees link to: relative to the app
/// folder, slash-separated, inside it, not under `.git`, without duplicates or
/// paths nested in another one. Blank entries are dropped.
pub fn normalize_worktree_links<S: AsRef<str>>(paths: &[S]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in paths {
        let raw = raw.as_ref();
        let p = raw.replace('\\', "/");
        let p = p.trim();
        if p.is_empty() {
            continue;
        }
        if p.starts_with('/') || has_drive(p) {
            return Err(format!("{raw}: use a path relative to the app folder"));
        }
        let p = clean_slash(p);
        if p == "." {
            continue;
        }
        if p == ".." || p.starts_with("../") {
            return Err(format!("{raw}: path must stay inside the app folder"));
        }
        let first = p.split('/').next().unwrap_or("");
        if first.eq_ignore_ascii_case(".git") {
            return Err(format!("{raw}: .git cannot be shared"));
        }
        for q in &out {
            if same_rel(&p, q) {
                return Err(format!("{p} is listed twice"));
            }
            if is_under(&p, q) {
                return Err(format!("{p} is inside {q}, which is already shared"));
            }
            if is_under(q, &p) {
                return Err(format!("{q} is inside {p}, which is already shared"));
            }
        }
        out.push(p);
    }
    Ok(out)
}

/// A Windows drive prefix such as `C:`; treated as absolute on every platform.
fn has_drive(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn same_rel(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.to_lowercase() == b.to_lowercase()
    } else {
        a == b
    }
}

/// Whether slash path `a` is strictly inside `b`.
fn is_under(a: &str, b: &str) -> bool {
    a.len() > b.len()
        && a.as_bytes()[b.len()] == b'/'
        && a.is_char_boundary(b.len())
        && same_rel(&a[..b.len()], b)
}

/// Equivalent of Go `path.Clean` for relative slash paths.
pub(crate) fn clean_slash(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_links() {
        let got =
            normalize_worktree_links(&[" node_modules/ ", "", "web\\node_modules", "./.env", "."])
                .unwrap();
        assert_eq!(got, ["node_modules", "web/node_modules", ".env"]);
        let bad: [&[&str]; 7] = [
            &["../x"],
            &["/abs"],
            &["C:/abs"],
            &[".git/hooks"],
            &["a", "a/"],
            &["a", "a/b"],
            &["a/b", "a"],
        ];
        for b in bad {
            assert!(
                normalize_worktree_links(b).is_err(),
                "{b:?}: expected an error"
            );
        }
    }

    #[test]
    fn clean() {
        assert_eq!(clean_slash("a/./b//c/../d"), "a/b/d");
        assert_eq!(clean_slash("../a"), "../a");
        assert_eq!(clean_slash("a/.."), ".");
    }
}
