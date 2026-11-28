//! Diffs for the panel's diff view: `git diff` output parsed into files and
//! numbered lines. New in the Rust app (the React panel had no diff view).

use std::path::Path;

use wm_api::{Error, Result};

use crate::git::{git, git_stdout};

/// Lines kept per file; the rest is dropped and the file marked truncated.
pub const MAX_LINES_PER_FILE: usize = 4000;
/// Untracked files larger than this are listed without content.
const MAX_UNTRACKED_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// `@@ -1,3 +1,4 @@ ...`
    Hunk,
    Context,
    Add,
    Del,
    /// `\ No newline at end of file`
    Note,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// The text without the leading `+`/`-`/space.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
}

impl FileStatus {
    pub fn letter(self) -> &'static str {
        match self {
            FileStatus::Modified => "M",
            FileStatus::Added => "A",
            FileStatus::Deleted => "D",
            FileStatus::Renamed => "R",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    pub path: String,
    /// The old path of a rename (same as `path` otherwise).
    pub old_path: String,
    pub status: FileStatus,
    pub binary: bool,
    pub truncated: bool,
    pub additions: usize,
    pub deletions: usize,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitDiff {
    pub files: Vec<FileDiff>,
}

impl GitDiff {
    pub fn additions(&self) -> usize {
        self.files.iter().map(|f| f.additions).sum()
    }
    pub fn deletions(&self) -> usize {
        self.files.iter().map(|f| f.deletions).sum()
    }
}

fn new_file(path: &str) -> FileDiff {
    FileDiff {
        path: path.to_string(),
        old_path: path.to_string(),
        status: FileStatus::Modified,
        binary: false,
        truncated: false,
        additions: 0,
        deletions: 0,
        lines: Vec::new(),
    }
}

/// Paths of `diff --git a/X b/Y` when both sides are the same path.
fn header_path(rest: &str) -> String {
    let n = rest.len();
    if n >= 5 && (n - 5).is_multiple_of(2) {
        let l = (n - 5) / 2;
        if rest.starts_with("a/") && rest.get(2 + l..5 + l) == Some(" b/") {
            return rest[2..2 + l].to_string();
        }
    }
    // Fall back to the `b/` side.
    rest.rsplit_once(" b/")
        .map(|(_, b)| b.to_string())
        .unwrap_or_else(|| rest.to_string())
}

fn strip_side(p: &str) -> &str {
    p.strip_prefix("a/")
        .or_else(|| p.strip_prefix("b/"))
        .unwrap_or(p)
}

/// Parses the output of `git diff` (unified format, no colors).
pub fn parse_diff(text: &str) -> GitDiff {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut in_hunk = false;
    let (mut old_no, mut new_no) = (0u32, 0u32);
    for raw in text.replace("\r\n", "\n").split('\n') {
        if let Some(rest) = raw.strip_prefix("diff --git ") {
            files.push(new_file(&header_path(rest)));
            in_hunk = false;
            continue;
        }
        let Some(f) = files.last_mut() else { continue };
        if raw.starts_with("@@") {
            in_hunk = true;
            // @@ -a,b +c,d @@ section
            let mut nums = raw.split_whitespace().skip(1);
            let parse = |s: Option<&str>, sign: char| -> u32 {
                s.and_then(|s| s.strip_prefix(sign))
                    .and_then(|s| s.split(',').next())
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1)
            };
            old_no = parse(nums.next(), '-');
            new_no = parse(nums.next(), '+');
            push(
                f,
                DiffLine {
                    kind: LineKind::Hunk,
                    old_no: None,
                    new_no: None,
                    text: raw.to_string(),
                },
            );
            continue;
        }
        if !in_hunk {
            if let Some(p) = raw.strip_prefix("rename from ") {
                f.old_path = p.to_string();
                f.status = FileStatus::Renamed;
            } else if let Some(p) = raw.strip_prefix("rename to ") {
                f.path = p.to_string();
                f.status = FileStatus::Renamed;
            } else if raw.starts_with("new file mode") {
                f.status = FileStatus::Added;
            } else if raw.starts_with("deleted file mode") {
                f.status = FileStatus::Deleted;
            } else if raw.starts_with("Binary files ") || raw.starts_with("GIT binary patch") {
                f.binary = true;
            } else if let Some(p) = raw.strip_prefix("+++ ") {
                if p != "/dev/null" {
                    f.path = strip_side(p).to_string();
                    if f.status != FileStatus::Renamed {
                        f.old_path = f.path.clone();
                    }
                }
            } else if let Some(p) = raw.strip_prefix("--- ")
                && p != "/dev/null"
                && f.status != FileStatus::Renamed
            {
                f.old_path = strip_side(p).to_string();
                if f.status == FileStatus::Deleted {
                    f.path = f.old_path.clone();
                }
            }
            continue;
        }
        let line = match raw.chars().next() {
            Some('+') => {
                f.additions += 1;
                let l = DiffLine {
                    kind: LineKind::Add,
                    old_no: None,
                    new_no: Some(new_no),
                    text: raw[1..].to_string(),
                };
                new_no += 1;
                l
            }
            Some('-') => {
                f.deletions += 1;
                let l = DiffLine {
                    kind: LineKind::Del,
                    old_no: Some(old_no),
                    new_no: None,
                    text: raw[1..].to_string(),
                };
                old_no += 1;
                l
            }
            Some('\\') => DiffLine {
                kind: LineKind::Note,
                old_no: None,
                new_no: None,
                text: raw.to_string(),
            },
            Some(' ') => {
                let l = DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(old_no),
                    new_no: Some(new_no),
                    text: raw[1..].to_string(),
                };
                old_no += 1;
                new_no += 1;
                l
            }
            // The empty string after the final newline, or anything unknown.
            _ => continue,
        };
        push(f, line);
    }
    GitDiff { files }
}

fn push(f: &mut FileDiff, line: DiffLine) {
    if f.lines.len() >= MAX_LINES_PER_FILE {
        f.truncated = true;
        // Counts keep growing in the caller; only storage is capped.
        return;
    }
    f.lines.push(line);
}

/// A file git does not track yet, shown as all additions.
fn untracked_file(root: &Path, rel: &str) -> FileDiff {
    let mut f = new_file(rel);
    f.status = FileStatus::Added;
    let path = root.join(rel);
    let too_big = std::fs::metadata(&path)
        .map(|m| m.len() > MAX_UNTRACKED_BYTES)
        .unwrap_or(false);
    let Ok(data) = (if too_big {
        Err(())
    } else {
        std::fs::read(&path).map_err(|_| ())
    }) else {
        f.binary = true;
        return f;
    };
    if data.contains(&0) {
        f.binary = true;
        return f;
    }
    let text = String::from_utf8_lossy(&data);
    let body = text.strip_suffix('\n').unwrap_or(&text);
    if !body.is_empty() {
        f.lines.push(DiffLine {
            kind: LineKind::Hunk,
            old_no: None,
            new_no: None,
            text: format!("@@ -0,0 +1,{} @@", body.split('\n').count()),
        });
    }
    for (i, l) in body.split('\n').enumerate() {
        if body.is_empty() {
            break;
        }
        f.additions += 1;
        let line = DiffLine {
            kind: LineKind::Add,
            old_no: None,
            new_no: Some(i as u32 + 1),
            text: l.trim_end_matches('\r').to_string(),
        };
        push(&mut f, line);
    }
    f
}

/// The uncommitted changes of the worktree at `root` against HEAD, plus its
/// untracked files.
pub fn working_diff(root: &Path) -> Result<GitDiff> {
    let tracked = match git_stdout(root, &["diff", "HEAD", "--no-color", "--no-ext-diff", "-M"]) {
        Ok(t) => t,
        // A repository without commits has no HEAD: show what is staged.
        Err(_) => git_stdout(root, &["diff", "--cached", "--no-color", "--no-ext-diff"])?,
    };
    let mut diff = parse_diff(&tracked);
    let others = git_stdout(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for rel in others.split('\0').filter(|p| !p.is_empty()) {
        diff.files.push(untracked_file(root, rel));
    }
    diff.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(diff)
}

/// What local branch `name` changed since it diverged from HEAD of `dir`.
pub fn branch_diff(dir: &Path, name: &str) -> Result<GitDiff> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') {
        return Err(Error::failed(format!("invalid branch {name:?}")));
    }
    git(
        dir,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ],
    )
    .map_err(|_| Error::failed(format!("no local branch {name:?}")))?;
    let range = format!("HEAD...{name}");
    let text = git_stdout(
        dir,
        &["diff", "--no-color", "--no-ext-diff", "-M", &range, "--"],
    )?;
    Ok(parse_diff(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::init_repo;

    const SAMPLE: &str = "diff --git a/src/a.txt b/src/a.txt\nindex 111..222 100644\n--- a/src/a.txt\n+++ b/src/a.txt\n@@ -1,3 +1,4 @@ fn x\n keep\n-old\n+new\n+extra\n tail\n\\ No newline at end of file\ndiff --git a/new.txt b/new.txt\nnew file mode 100644\nindex 000..333\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hello\ndiff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\nindex 444..000\n--- a/gone.txt\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\ndiff --git a/old name.txt b/new name.txt\nsimilarity index 100%\nrename from old name.txt\nrename to new name.txt\ndiff --git a/img.png b/img.png\nindex 1..2 100644\nBinary files a/img.png and b/img.png differ\n";

    #[test]
    fn parses_files_hunks_and_numbers() {
        let d = parse_diff(SAMPLE);
        assert_eq!(d.files.len(), 5);
        let a = &d.files[0];
        assert_eq!(
            (a.path.as_str(), a.status),
            ("src/a.txt", FileStatus::Modified)
        );
        assert_eq!((a.additions, a.deletions), (2, 1));
        assert_eq!(a.lines[0].kind, LineKind::Hunk);
        assert_eq!((a.lines[1].old_no, a.lines[1].new_no), (Some(1), Some(1)));
        assert_eq!(
            (a.lines[2].kind, a.lines[2].old_no, a.lines[2].new_no),
            (LineKind::Del, Some(2), None)
        );
        assert_eq!(
            (a.lines[3].kind, a.lines[3].new_no),
            (LineKind::Add, Some(2))
        );
        assert_eq!((a.lines[5].old_no, a.lines[5].new_no), (Some(3), Some(4)));
        assert_eq!(a.lines[6].kind, LineKind::Note);
        assert_eq!(d.files[1].status, FileStatus::Added);
        assert_eq!(d.files[1].path, "new.txt");
        assert_eq!(d.files[2].status, FileStatus::Deleted);
        assert_eq!(d.files[2].path, "gone.txt");
        let r = &d.files[3];
        assert_eq!(r.status, FileStatus::Renamed);
        assert_eq!(
            (r.old_path.as_str(), r.path.as_str()),
            ("old name.txt", "new name.txt")
        );
        assert!(d.files[4].binary);
        assert_eq!((d.additions(), d.deletions()), (3, 2));
    }

    #[test]
    fn header_path_handles_spaces() {
        assert_eq!(header_path("a/my file.txt b/my file.txt"), "my file.txt");
    }

    #[test]
    fn working_diff_includes_untracked() {
        let Some(repo) = init_repo() else { return };
        let root = Path::new(repo.dir());
        std::fs::write(root.join("t.txt"), "one\ntwo\n").unwrap();
        git(root, &["add", "t.txt"]).unwrap();
        git(
            root,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                "t",
            ],
        )
        .unwrap();
        std::fs::write(root.join("t.txt"), "one\nTWO\n").unwrap();
        std::fs::write(root.join("u.txt"), "fresh\n").unwrap();
        let d = working_diff(root).unwrap();
        let names: Vec<&str> = d.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, vec!["t.txt", "u.txt"]);
        assert_eq!((d.files[0].additions, d.files[0].deletions), (1, 1));
        assert_eq!(d.files[1].status, FileStatus::Added);
        assert_eq!(d.files[1].additions, 1);
        assert_eq!(d.files[1].lines.last().unwrap().text, "fresh");
    }

    #[test]
    fn branch_diff_shows_the_branch_commits() {
        let Some(repo) = init_repo() else { return };
        let root = Path::new(repo.dir());
        git(root, &["switch", "-c", "feat"]).unwrap();
        std::fs::write(root.join("f.txt"), "x\n").unwrap();
        git(root, &["add", "f.txt"]).unwrap();
        git(
            root,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                "f",
            ],
        )
        .unwrap();
        git(root, &["switch", "main"]).unwrap();
        let d = branch_diff(root, "feat").unwrap();
        assert_eq!(d.files.len(), 1);
        assert_eq!(d.files[0].path, "f.txt");
        assert!(branch_diff(root, "-x").is_err());
        assert!(branch_diff(root, "nope").is_err());
    }
}
