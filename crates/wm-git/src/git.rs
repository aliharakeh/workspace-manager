//! The git plumbing (port of `gui/git/git.go`).

use std::path::{Path, PathBuf};

use wm_api::types::{GitInfo, GitLocalBranch, GitWorktree, GitWorktreeAddInput};
use wm_api::util::fs::clean;
use wm_api::util::worktreelinks::normalize_worktree_links;
use wm_api::{Error, Result};

use crate::links::{save_worktree_links_override, worktree_links_override};
use crate::paths::{clean_str, eval_symlinks, rel_inside, same_path};

/// Runs git in `dir` and returns its combined output. A non-zero exit becomes
/// an error carrying git's own message.
pub fn git(dir: impl AsRef<Path>, args: &[&str]) -> Result<String> {
    let mut cmd: Vec<String> = vec![
        "git".into(),
        "-C".into(),
        dir.as_ref().to_string_lossy().into_owned(),
    ];
    cmd.extend(args.iter().map(|a| a.to_string()));
    let res = wm_native::run(&cmd).map_err(|e| Error::failed(format!("git: {e}")))?;
    let out = format!("{}\n{}", res.stdout.trim(), res.stderr.trim());
    let out = out.trim().to_string();
    if res.code != 0 {
        if out.is_empty() {
            return Err(Error::failed(format!(
                "git {} exited with code {}",
                args.first().copied().unwrap_or(""),
                res.code
            )));
        }
        return Err(Error::failed(out));
    }
    Ok(out)
}

/// Like [`git`] but returns stdout only and keeps it untrimmed (diffs).
pub fn git_stdout(dir: impl AsRef<Path>, args: &[&str]) -> Result<String> {
    let mut cmd: Vec<String> = vec![
        "git".into(),
        "-C".into(),
        dir.as_ref().to_string_lossy().into_owned(),
    ];
    cmd.extend(args.iter().map(|a| a.to_string()));
    let res = wm_native::run(&cmd).map_err(|e| Error::failed(format!("git: {e}")))?;
    if res.code != 0 {
        let msg = res.stderr.trim().to_string();
        return Err(Error::failed(if msg.is_empty() {
            format!(
                "git {} exited with code {}",
                args.first().copied().unwrap_or(""),
                res.code
            )
        } else {
            msg
        }));
    }
    Ok(res.stdout)
}

fn lines(s: &str) -> impl Iterator<Item = &str> {
    s.split('\n').map(|l| l.trim_end_matches('\r'))
}

/// Reports whether `dir` is inside a git repository and, if so, its worktrees
/// and branches. It never fails for a folder that is not a repo.
pub fn git_info(dir: &str) -> Result<GitInfo> {
    let mut info = GitInfo::default();
    // One process answers both "is it a repo" and "which worktree is this".
    let Some(top) = repo_toplevel(dir) else {
        return Ok(info);
    };
    info.is_repo = true;
    // The worktree list and the refs are independent: read them in parallel.
    let (wts, refs) = std::thread::scope(|s| {
        let refs = s.spawn(|| {
            git(
                dir,
                &[
                    "for-each-ref",
                    &format!("--format={LOCAL_BRANCH_FORMAT}"),
                    "refs/heads",
                    "refs/remotes",
                ],
            )
        });
        let wts = git(dir, &["worktree", "list", "--porcelain"]);
        let refs = refs
            .join()
            .unwrap_or_else(|_| Err(Error::failed("git for-each-ref panicked")));
        (wts, refs)
    });
    let mut wts = mark_worktrees(parse_worktrees(&wts?), &top);
    for w in &mut wts {
        if !w.main && !w.bare {
            w.shared_links = worktree_links_override(&w.path).unwrap_or_default();
        }
    }
    let refs = refs?;
    info.branches = branches_from_refs(lines(&refs).map(|l| l.split('\t').next().unwrap_or("")));
    info.local_branches = local_branches_from(&refs, &wts);
    info.worktrees = wts;
    Ok(info)
}

/// Whether `dir` is in a repo and, if so, the top of its worktree (empty in
/// a bare repo or inside `.git`): `rev-parse --git-dir --show-toplevel` in
/// one process, falling back to `--git-dir` alone where there is no
/// worktree.
pub(crate) fn repo_toplevel(dir: &str) -> Option<String> {
    match git_stdout(dir, &["rev-parse", "--git-dir", "--show-toplevel"]) {
        Ok(out) => Some(lines(&out).nth(1).unwrap_or("").trim().to_string()),
        Err(_) => git(dir, &["rev-parse", "--git-dir"])
            .ok()
            .map(|_| String::new()),
    }
}

/// Fetches every remote and prunes deleted remote branches.
pub fn git_fetch_all(dir: &str) -> Result<String> {
    let out = git(dir, &["fetch", "--all", "--prune"])?;
    Ok(if out.is_empty() {
        "Already up to date.".into()
    } else {
        out
    })
}

/// Lists the worktrees of the repo containing `dir`. The first one is the main
/// worktree; `current` marks the one `dir` is in.
pub fn git_worktrees(dir: &str) -> Result<Vec<GitWorktree>> {
    let out = git(dir, &["worktree", "list", "--porcelain"])?;
    let top = git(dir, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    Ok(mark_worktrees(parse_worktrees(&out), &top))
}

/// Marks the main worktree (the first) and the one at `top` (current).
fn mark_worktrees(mut wts: Vec<GitWorktree>, top: &str) -> Vec<GitWorktree> {
    for (i, w) in wts.iter_mut().enumerate() {
        w.main = i == 0;
        w.current = !top.is_empty() && same_path(&w.path, top);
    }
    wts
}

pub fn parse_worktrees(out: &str) -> Vec<GitWorktree> {
    let mut wts: Vec<GitWorktree> = Vec::new();
    for line in out.replace("\r\n", "\n").split('\n') {
        let (key, val) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            wts.push(GitWorktree {
                path: clean_str(val),
                ..Default::default()
            });
            continue;
        }
        let Some(cur) = wts.last_mut() else { continue };
        match key {
            "HEAD" => cur.head = val.to_string(),
            "branch" => cur.branch = val.strip_prefix("refs/heads/").unwrap_or(val).to_string(),
            "detached" => cur.detached = true,
            "bare" => cur.bare = true,
            "locked" => cur.locked = true,
            "prunable" => cur.prunable = true,
            _ => {}
        }
    }
    wts
}

/// Lists local branches, then remote-tracking ones (without the remote HEAD
/// symref).
pub fn git_branches(dir: &str) -> Result<Vec<String>> {
    // Full ref names: the short form of refs/remotes/origin/HEAD is just "origin".
    let out = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    Ok(branches_from_refs(out.split('\n')))
}

/// Branch names from full ref names: local ones, then remote-tracking ones,
/// in the given order, without the remote HEAD symrefs.
fn branches_from_refs<'a>(refs: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut branches = Vec::new();
    for r in refs {
        let r = r.trim();
        if r.is_empty() || r.ends_with("/HEAD") {
            continue;
        }
        if let Some(b) = r.strip_prefix("refs/heads/") {
            branches.push(b.to_string());
        } else if let Some(b) = r.strip_prefix("refs/remotes/") {
            branches.push(b.to_string());
        }
    }
    branches
}

const LOCAL_BRANCH_FORMAT: &str = "%(refname)%09%(objectname:short)%09%(upstream:short)%09%(upstream:track)%09%(contents:subject)%09%(committerdate:unix)";

/// Lists local branches with their upstream state and the worktree (from
/// `wts`) that has each checked out.
pub fn git_local_branches(dir: &str, wts: &[GitWorktree]) -> Result<Vec<GitLocalBranch>> {
    let out = git(
        dir,
        &[
            "for-each-ref",
            &format!("--format={LOCAL_BRANCH_FORMAT}"),
            "refs/heads",
        ],
    )?;
    Ok(local_branches_from(&out, wts))
}

/// The local branches among for-each-ref lines in [`LOCAL_BRANCH_FORMAT`]
/// (other refs are skipped).
fn local_branches_from(out: &str, wts: &[GitWorktree]) -> Vec<GitLocalBranch> {
    let mut branches = Vec::new();
    for line in lines(out) {
        if line.trim().is_empty() {
            continue;
        }
        let mut b = parse_local_branch(line);
        if b.name.is_empty() {
            continue;
        }
        if let Some(w) = wts.iter().find(|w| w.branch == b.name) {
            b.worktree = w.path.clone();
        }
        branches.push(b);
    }
    branches
}

/// Reads one line of the for-each-ref format used by [`git_local_branches`].
/// The track field looks like `[ahead 1, behind 2]`, `[gone]` or is empty.
pub fn parse_local_branch(line: &str) -> GitLocalBranch {
    let mut f: Vec<&str> = line.splitn(6, '\t').collect();
    while f.len() < 6 {
        f.push("");
    }
    let Some(name) = f[0].strip_prefix("refs/heads/") else {
        return GitLocalBranch::default();
    };
    let mut b = GitLocalBranch {
        name: name.to_string(),
        head: f[1].to_string(),
        upstream: f[2].to_string(),
        subject: f[4].to_string(),
        date: f[5].trim().parse().unwrap_or(0),
        ..Default::default()
    };
    let track = f[3].trim().trim_matches(|c| c == '[' || c == ']');
    for part in track.split(',') {
        let part = part.trim();
        if part == "gone" {
            b.gone = true;
        } else if let Some(n) = part.strip_prefix("ahead ") {
            b.ahead = n.parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            b.behind = n.parse().unwrap_or(0);
        }
    }
    b
}

/// Trims `name` and checks it with git's own rules.
fn valid_branch_name(dir: &str, name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::failed("branch name is required"));
    }
    if name.starts_with('-') {
        return Err(Error::failed("branch names cannot start with '-'"));
    }
    if git(dir, &["check-ref-format", "--branch", name]).is_err() {
        return Err(Error::failed(format!(
            "{name:?} is not a valid branch name"
        )));
    }
    Ok(name.to_string())
}

fn invalid_branch(name: &str) -> Error {
    Error::failed(format!("invalid branch {name:?}"))
}

/// Creates local branch `name` at `base` (default HEAD) without checking it out.
pub fn git_branch_create(dir: &str, name: &str, base: &str) -> Result<()> {
    let name = valid_branch_name(dir, name)?;
    let base = base.trim();
    if base.starts_with('-') {
        return Err(Error::failed("base cannot start with '-'"));
    }
    let mut args = vec!["branch", "--", name.as_str()];
    if !base.is_empty() {
        args.push(base);
    }
    git(dir, &args).map(|_| ())
}

/// Renames local branch `old` to `new`. Git moves the HEAD of any worktree
/// that has it checked out.
pub fn git_branch_rename(dir: &str, old: &str, new: &str) -> Result<()> {
    let old = old.trim();
    if old.is_empty() || old.starts_with('-') {
        return Err(invalid_branch(old));
    }
    let new = valid_branch_name(dir, new)?;
    if new == old {
        return Err(Error::failed("the new name is the same as the current one"));
    }
    git(dir, &["branch", "-m", "--", old, &new]).map(|_| ())
}

/// Switches the working tree of `dir` to local branch `name`. Git refuses when
/// uncommitted changes would be overwritten or when another worktree has the
/// branch checked out.
pub fn git_branch_checkout(dir: &str, name: &str) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') {
        return Err(invalid_branch(name));
    }
    // Only local branches: switch would otherwise create one from a remote.
    if git(
        dir,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{name}"),
        ],
    )
    .is_err()
    {
        return Err(Error::failed(format!("no local branch {name:?}")));
    }
    git(dir, &["switch", name]).map(|_| ())
}

/// Pulls the upstream of local branch `name` into the worktree that has it
/// checked out. When git stops on merge conflicts it is not an error: the
/// result lists the conflicted files so the caller can open them.
pub fn git_branch_pull(dir: &str, name: &str) -> Result<wm_api::types::GitPullResult> {
    let mut res = wm_api::types::GitPullResult::default();
    let wts = git_worktrees(dir)?;
    let branches = git_local_branches(dir, &wts)?;
    let name_t = name.trim();
    let Some(b) = branches.iter().rfind(|b| b.name == name_t) else {
        return Err(Error::failed(format!("no local branch {name:?}")));
    };
    if b.worktree.is_empty() {
        return Err(Error::failed(format!(
            "check out {} first: a pull needs a worktree",
            b.name
        )));
    }
    if b.upstream.is_empty() || b.gone {
        return Err(Error::failed(format!(
            "{} has no upstream branch to pull from",
            b.name
        )));
    }
    res.path = b.worktree.clone();
    let mut args = vec!["pull", "--no-edit"];
    // Without a configured strategy git refuses a diverged pull.
    if git(&res.path, &["config", "pull.rebase"])
        .unwrap_or_default()
        .is_empty()
    {
        args.push("--no-rebase");
    }
    match git(&res.path, &args) {
        Ok(out) => {
            res.output = if out.is_empty() {
                "Already up to date.".into()
            } else {
                out
            };
            Ok(res)
        }
        Err(err) => {
            let conflicts =
                git(&res.path, &["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
            for f in lines(&conflicts) {
                let f = f.trim();
                if !f.is_empty() {
                    res.conflicts.push(
                        clean(
                            &Path::new(&res.path)
                                .join(f.replace('/', std::path::MAIN_SEPARATOR_STR)),
                        )
                        .to_string_lossy()
                        .into_owned(),
                    );
                }
            }
            if res.conflicts.is_empty() {
                return Err(err);
            }
            res.output = err.message;
            Ok(res)
        }
    }
}

/// Returns `file` (absolute, or relative to `dir`) cleaned, when it lies
/// inside one of the repo's worktrees.
pub fn find_worktree_file(dir: &str, file: &str) -> Result<String> {
    let file = file.trim();
    if file.is_empty() {
        return Err(Error::failed("file is required"));
    }
    let mut p = PathBuf::from(file);
    if !p.is_absolute() {
        p = Path::new(dir).join(file);
    }
    let p = clean(&p);
    let wts = git_worktrees(dir)?;
    for w in &wts {
        if let Some(rel) = rel_inside(&w.path, &p)
            && rel != Path::new(".")
        {
            return Ok(p.to_string_lossy().into_owned());
        }
    }
    Err(Error::failed(format!(
        "{} is not inside a worktree of this repository",
        p.display()
    )))
}

/// Pushes local branch `name` to its upstream, or when it has none publishes
/// it to origin (else the first remote) and sets that as its upstream. `force`
/// uses `--force-with-lease`. It needs no checkout: the refspec is explicit.
pub fn git_branch_push(dir: &str, name: &str, force: bool) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') {
        return Err(invalid_branch(name));
    }
    let local_ref = format!("refs/heads/{name}");
    if git(dir, &["show-ref", "--verify", "--quiet", &local_ref]).is_err() {
        return Err(Error::failed(format!("no local branch {name:?}")));
    }
    let up = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(upstream:remotename)%09%(upstream:remoteref)",
            &local_ref,
        ],
    )?;
    let (remote, remote_ref) = up.trim().split_once('\t').unwrap_or((up.trim(), ""));
    let (mut remote, mut remote_ref) = (remote.trim().to_string(), remote_ref.trim().to_string());
    let mut set_upstream = false;
    if remote.is_empty() || remote_ref.is_empty() {
        set_upstream = true;
        remote_ref = local_ref.clone();
        let remotes = git(dir, &["remote"])?;
        for r in remotes.split_whitespace() {
            if remote.is_empty() || r == "origin" {
                remote = r.to_string();
            }
        }
        if remote.is_empty() {
            return Err(Error::failed("this repository has no remote to push to"));
        }
    }
    let refspec = format!("{local_ref}:{remote_ref}");
    let mut args = vec!["push"];
    if set_upstream {
        args.push("--set-upstream");
    }
    if force {
        args.push("--force-with-lease");
    }
    args.push(&remote);
    args.push(&refspec);
    let out = git(dir, &args)?;
    Ok(if out.is_empty() {
        "Everything up-to-date.".into()
    } else {
        out
    })
}

/// Deletes local branch `name`. Without `force` git refuses a branch that is
/// not fully merged; it always refuses one checked out in a worktree.
pub fn git_branch_delete(dir: &str, name: &str, force: bool) -> Result<()> {
    let name = name.trim();
    if name.is_empty() || name.starts_with('-') {
        return Err(invalid_branch(name));
    }
    git(
        dir,
        &["branch", if force { "-D" } else { "-d" }, "--", name],
    )
    .map(|_| ())
}

/// Where a worktree for `branch` goes when no path is given: a sibling of the
/// main worktree named `<repo>-<branch>`.
pub fn default_worktree_path(main_path: &str, branch: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for c in branch.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
            if pending_dash {
                slug.push('-');
                pending_dash = false;
            }
            slug.push(c);
        } else {
            pending_dash = true;
        }
    }
    if pending_dash {
        slug.push('-');
    }
    let slug = slug.trim_matches('-');
    let main = Path::new(main_path);
    let base = main
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = main.parent().unwrap_or(Path::new(""));
    clean(&parent.join(format!("{base}-{slug}")))
        .to_string_lossy()
        .into_owned()
}

/// Validates `input` and fills in an absolute path. Relative paths are taken
/// from `dir`.
pub fn resolve_worktree_add(
    dir: &str,
    wts: &[GitWorktree],
    mut input: GitWorktreeAddInput,
) -> Result<GitWorktreeAddInput> {
    input.branch = input.branch.trim().to_string();
    input.base = input.base.trim().to_string();
    input.path = input.path.trim().to_string();
    if input.branch.is_empty() {
        return Err(Error::failed("branch is required"));
    }
    if input.branch.starts_with('-') || input.base.starts_with('-') {
        return Err(Error::failed("branch names cannot start with '-'"));
    }
    if !input.new_branch {
        input.base.clear();
    }
    if !input.links.is_empty() {
        input.links = normalize_worktree_links(&input.links).map_err(Error::failed)?;
    }
    if input.path.is_empty() {
        let Some(main) = wts.first() else {
            return Err(Error::failed("path is required"));
        };
        input.path = default_worktree_path(&main.path, &input.branch);
    } else if !Path::new(&input.path).is_absolute() {
        input.path = Path::new(dir)
            .join(&input.path)
            .to_string_lossy()
            .into_owned();
    }
    input.path = clean_str(&input.path);
    for w in wts {
        if same_path(&w.path, &input.path) {
            return Err(Error::failed(format!(
                "a worktree already exists at {}",
                input.path
            )));
        }
        if !input.new_branch && !w.branch.is_empty() && w.branch == input.branch {
            return Err(Error::failed(format!(
                "branch {} is already checked out at {}",
                input.branch, w.path
            )));
        }
    }
    Ok(input)
}

/// Creates a worktree. With `new_branch` it creates `branch` from `base` (or
/// HEAD); otherwise it checks out the existing `branch`. Returns the path.
pub fn git_worktree_add(dir: &str, input: GitWorktreeAddInput) -> Result<String> {
    git_worktree_add_in(dir, input).map(|(path, _)| path)
}

/// [`git_worktree_add`], also returning the top of the worktree `dir` is in
/// (empty if unknown), so a caller need not resolve it again.
pub(crate) fn git_worktree_add_in(
    dir: &str,
    input: GitWorktreeAddInput,
) -> Result<(String, String)> {
    let out = git(dir, &["worktree", "list", "--porcelain"])?;
    let top = git(dir, &["rev-parse", "--show-toplevel"]).unwrap_or_default();
    let wts = mark_worktrees(parse_worktrees(&out), &top);
    let input = resolve_worktree_add(dir, &wts, input)?;
    let mut args: Vec<&str> = vec!["worktree", "add"];
    if input.new_branch {
        args.extend(["-b", &input.branch, "--", &input.path]);
        if !input.base.is_empty() {
            args.push(&input.base);
        }
    } else {
        args.extend(["--", &input.path, &input.branch]);
    }
    git(dir, &args)?;
    if !input.links.is_empty()
        && let Err(e) = save_worktree_links_override(&input.path, &input.links)
    {
        return Err(Error::failed(format!(
            "worktree created at {}, but its shared paths were not saved: {}",
            input.path, e
        )));
    }
    Ok((input.path, top))
}

/// Returns the worktree at `path`, refusing the main one and the app's own.
pub fn find_removable_worktree(dir: &str, wts: &[GitWorktree], path: &str) -> Result<GitWorktree> {
    let path = path.trim();
    if path.is_empty() {
        return Err(Error::failed("path is required"));
    }
    let full = if Path::new(path).is_absolute() {
        path.to_string()
    } else {
        Path::new(dir).join(path).to_string_lossy().into_owned()
    };
    for w in wts {
        if !same_path(&w.path, &full) {
            continue;
        }
        if w.main {
            return Err(Error::failed("the main worktree cannot be removed"));
        }
        if w.current {
            return Err(Error::failed("this app's own worktree cannot be removed"));
        }
        return Ok(w.clone());
    }
    Err(Error::failed(format!("no worktree at {full}")))
}

/// Deletes a linked worktree. `force` also removes one with uncommitted
/// changes. The branch is kept.
pub fn git_worktree_remove(dir: &str, path: &str, force: bool) -> Result<()> {
    let wts = git_worktrees(dir)?;
    let w = find_removable_worktree(dir, &wts, path)?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push("--");
    args.push(&w.path);
    git(dir, &args).map(|_| ())
}

/// Drops git's records of worktrees whose folder is gone.
pub fn git_worktree_prune(dir: &str) -> Result<String> {
    let out = git(dir, &["worktree", "prune", "--verbose"])?;
    Ok(if out.is_empty() {
        "Nothing to prune.".into()
    } else {
        out
    })
}

/// Maps the app's project path `dir` into the worktree at `path`: for an app in
/// a subfolder of the repo it is the same subfolder of the worktree. Returns
/// that folder and the worktree's root.
pub fn worktree_app_dir(dir: &str, path: &str) -> Result<(String, String)> {
    let out = git(dir, &["worktree", "list", "--porcelain"])?;
    let top = git(dir, &["rev-parse", "--show-toplevel"]);
    let wts = mark_worktrees(parse_worktrees(&out), top.as_deref().unwrap_or(""));
    worktree_app_dir_from(dir, wts, top.as_deref().map_err(Clone::clone), path)
}

/// [`worktree_app_dir`] with the repo's top already known (from
/// [`git_worktree_add_in`]): only the worktree list is read again.
pub(crate) fn worktree_app_dir_in(dir: &str, top: &str, path: &str) -> Result<(String, String)> {
    if top.is_empty() {
        return worktree_app_dir(dir, path);
    }
    let out = git(dir, &["worktree", "list", "--porcelain"])?;
    worktree_app_dir_from(
        dir,
        mark_worktrees(parse_worktrees(&out), top),
        Ok(top),
        path,
    )
}

fn worktree_app_dir_from(
    dir: &str,
    wts: Vec<GitWorktree>,
    top: Result<&str>,
    path: &str,
) -> Result<(String, String)> {
    let Some(w) = wts.iter().find(|w| same_path(&w.path, path)) else {
        return Err(Error::failed(format!("no worktree at {path}")));
    };
    if w.bare || w.prunable {
        return Err(Error::failed(format!(
            "worktree {} has no checked-out folder",
            w.path
        )));
    }
    let top = top?;
    // --show-toplevel resolves symlinks/short names; resolve dir the same way.
    let abs_dir = eval_symlinks(dir);
    let rel = rel_inside(top, &abs_dir).unwrap_or_else(|| PathBuf::from("."));
    let app_dir = clean(&Path::new(&w.path).join(rel));
    if !app_dir.is_dir() {
        return Err(Error::failed(format!(
            "folder {} does not exist in the worktree",
            app_dir.display()
        )));
    }
    Ok((app_dir.to_string_lossy().into_owned(), w.path.clone()))
}
