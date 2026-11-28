//! Tests of `git.rs` (port of `gui/git/git_test.go`).

use std::fs;
use std::path::Path;

use wm_api::types::GitWorktreeAddInput;

use crate::git::*;
use crate::paths::same_path;
use crate::testutil::{git_available, init_repo};

#[test]
fn parses_worktree_list() {
    let out = "worktree C:/repo\nHEAD abc\nbranch refs/heads/main\n\nworktree C:/repo-feat\nHEAD def\ndetached\nlocked\n\n";
    let wts = parse_worktrees(out);
    assert_eq!(wts.len(), 2);
    assert_eq!(
        (wts[0].branch.as_str(), wts[0].head.as_str()),
        ("main", "abc")
    );
    assert!(wts[1].detached && wts[1].locked && wts[1].branch.is_empty());
}

#[test]
fn default_path_is_a_sibling() {
    let main = Path::new("x").join("repo");
    let want = Path::new("x").join("repo-feat-login");
    assert_eq!(
        default_worktree_path(main.to_str().unwrap(), "feat/login"),
        want.to_string_lossy()
    );
    assert_eq!(
        default_worktree_path(main.to_str().unwrap(), "//a b//"),
        Path::new("x").join("repo-a-b").to_string_lossy()
    );
}

#[test]
fn parses_local_branches() {
    let b = parse_local_branch(
        "refs/heads/feat/x\tabc1234\torigin/feat/x\t[ahead 2, behind 1]\tadd x\t1700000000",
    );
    assert_eq!(b.name, "feat/x");
    assert_eq!(b.head, "abc1234");
    assert_eq!(b.upstream, "origin/feat/x");
    assert_eq!((b.ahead, b.behind, b.gone), (2, 1, false));
    assert_eq!((b.subject.as_str(), b.date), ("add x", 1_700_000_000));
    let b = parse_local_branch("refs/heads/old\tdef\torigin/old\t[gone]\tmsg");
    assert!(b.gone && b.ahead == 0);
    let b = parse_local_branch("refs/heads/plain\tdef\t\t\tmsg");
    assert!(b.upstream.is_empty() && b.subject == "msg");
    assert!(
        parse_local_branch("refs/remotes/o/x\ta\t\t\tb")
            .name
            .is_empty()
    );
}

#[test]
fn worktree_add_remove() {
    let Some(repo) = init_repo() else { return };
    let dir = repo.dir();
    let info = git_info(dir).unwrap();
    assert!(info.is_repo && info.worktrees.len() == 1);
    assert!(info.worktrees[0].main && info.worktrees[0].current);

    let path = git_worktree_add(
        dir,
        GitWorktreeAddInput {
            branch: "feat/x".into(),
            new_branch: true,
            ..Default::default()
        },
    )
    .unwrap();
    let want = Path::new(dir).parent().unwrap().join("repo-feat-x");
    assert!(same_path(&path, want), "path = {path}");
    assert!(
        git_worktree_add(
            dir,
            GitWorktreeAddInput {
                branch: "feat/x".into(),
                path: "../other".into(),
                ..Default::default()
            }
        )
        .is_err(),
        "a branch that is already checked out should fail"
    );
    let wts = git_worktrees(dir).unwrap();
    assert!(wts.len() == 2 && wts[1].branch == "feat/x");
    assert!(
        git_worktree_remove(dir, dir, false).is_err(),
        "main cannot be removed"
    );
    git_worktree_remove(dir, &path, false).unwrap();
    assert_eq!(git_worktrees(dir).unwrap().len(), 1);
    assert_eq!(git_branches(dir).unwrap().len(), 2, "the branch is kept");
}

#[test]
fn not_a_repo() {
    if !git_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let info = git_info(tmp.path().to_str().unwrap()).unwrap();
    assert!(!info.is_repo);
}

#[test]
fn worktree_prune() {
    let Some(repo) = init_repo() else { return };
    let dir = repo.dir();
    let path = git_worktree_add(
        dir,
        GitWorktreeAddInput {
            branch: "gone".into(),
            new_branch: true,
            ..Default::default()
        },
    )
    .unwrap();
    fs::remove_dir_all(&path).unwrap();
    let wts = git_worktrees(dir).unwrap();
    assert!(wts.len() == 2 && wts[1].prunable, "{wts:?}");
    git_worktree_prune(dir).unwrap();
    assert_eq!(git_worktrees(dir).unwrap().len(), 1);
}

#[test]
fn branch_create_rename_delete() {
    let Some(repo) = init_repo() else { return };
    let dir = repo.dir();
    git_branch_create(dir, "feat/a", "").unwrap();
    assert!(git_branch_create(dir, "feat/a", "").is_err());
    assert!(git_branch_create(dir, "bad name", "").is_err());
    git_branch_rename(dir, "feat/a", "feat/b").unwrap();
    let wts = git_worktrees(dir).unwrap();
    let branches = git_local_branches(dir, &wts).unwrap();
    let find = |n: &str| branches.iter().find(|b| b.name == n);
    assert!(find("feat/a").is_none(), "old name still present");
    assert!(find("feat/b").is_some());
    assert!(!find("main").unwrap().worktree.is_empty());
    assert!(git_branch_delete(dir, "main", false).is_err());
    git_branch_delete(dir, "feat/b", false).unwrap();
}

#[test]
fn branch_checkout() {
    let Some(repo) = init_repo() else { return };
    let dir = repo.dir();
    git_branch_create(dir, "feat/c", "").unwrap();
    git_branch_checkout(dir, "feat/c").unwrap();
    assert_eq!(git(dir, &["branch", "--show-current"]).unwrap(), "feat/c");
    assert!(git_branch_checkout(dir, "nope").is_err());
    assert!(git_branch_checkout(dir, "-x").is_err());
}

fn run(dir: &str, args: &[&str]) {
    git(dir, args).unwrap();
}

fn commit(dir: &str, content: &str, msg: &str) {
    fs::write(Path::new(dir).join("f.txt"), content).unwrap();
    run(dir, &["add", "f.txt"]);
    run(dir, &["commit", "-m", msg]);
}

#[test]
fn branch_pull_and_conflicts() {
    let Some(repo) = init_repo() else { return };
    let a = repo.dir();
    let root = Path::new(a)
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let bare = Path::new(&root)
        .join("remote.git")
        .to_string_lossy()
        .into_owned();
    let b = Path::new(&root)
        .join("clone")
        .to_string_lossy()
        .into_owned();
    run(&root, &["init", "--bare", "-b", "main", &bare]);
    run(a, &["config", "user.email", "t@t"]);
    run(a, &["config", "user.name", "t"]);
    run(a, &["remote", "add", "origin", &bare]);
    commit(a, "base\n", "base");
    run(a, &["push", "-u", "origin", "main"]);
    run(&root, &["clone", &bare, &b]);
    run(&b, &["config", "user.email", "t@t"]);
    run(&b, &["config", "user.name", "t"]);

    // Clean pull: the remote moved ahead, the clone has nothing of its own.
    commit(a, "base\nremote\n", "remote 1");
    run(a, &["push"]);
    run(&b, &["fetch"]);
    let res = git_branch_pull(&b, "main").unwrap();
    assert!(res.conflicts.is_empty(), "{res:?}");

    // Conflict: both sides change the same line.
    commit(a, "remote edit\n", "remote 2");
    run(a, &["push"]);
    commit(&b, "local edit\n", "local");
    let res = git_branch_pull(&b, "main").unwrap();
    assert_eq!(res.conflicts.len(), 1, "{res:?}");
    assert!(same_path(&res.conflicts[0], Path::new(&b).join("f.txt")));
    assert!(find_worktree_file(&b, &res.conflicts[0]).is_ok());
    let elsewhere = Path::new(&root).join("elsewhere.txt");
    assert!(find_worktree_file(&b, elsewhere.to_str().unwrap()).is_err());
    assert!(git_branch_pull(&b, "nope").is_err());
}

#[test]
fn branch_push_publish_and_force() {
    let Some(repo) = init_repo() else { return };
    let a = repo.dir();
    let root = Path::new(a)
        .parent()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let bare = Path::new(&root)
        .join("remote.git")
        .to_string_lossy()
        .into_owned();
    run(&root, &["init", "--bare", "-b", "main", &bare]);
    assert!(git_branch_push(a, "main", false).is_err(), "no remote");
    run(a, &["remote", "add", "origin", &bare]);
    // No upstream: the push publishes the branch and sets its upstream.
    git_branch_push(a, "main", false).unwrap();
    assert_eq!(
        git(a, &["rev-parse", "--abbrev-ref", "main@{upstream}"]).unwrap(),
        "origin/main"
    );
    // A branch that is not checked out can be published too.
    git_branch_create(a, "feat/p", "").unwrap();
    git_branch_push(a, "feat/p", false).unwrap();
    assert!(
        git(&bare, &["branch", "--list", "feat/p"])
            .unwrap()
            .contains("feat/p")
    );

    // Rejected when the remote moved, forced with lease after a fetch.
    let b = Path::new(&root)
        .join("clone")
        .to_string_lossy()
        .into_owned();
    run(&root, &["clone", &bare, &b]);
    run(&b, &["config", "user.email", "t@t"]);
    run(&b, &["config", "user.name", "t"]);
    run(&b, &["commit", "--allow-empty", "-m", "remote"]);
    run(&b, &["push"]);
    run(
        a,
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-m",
            "local",
        ],
    );
    let err = git_branch_push(a, "main", false).unwrap_err();
    assert!(err.message.contains("rejected"), "{err}");
    // The lease fails too until a fetch shows the remote's new commit.
    let _ = git_branch_push(a, "main", true);
    run(a, &["fetch"]);
    git_branch_push(a, "main", true).unwrap();
}
