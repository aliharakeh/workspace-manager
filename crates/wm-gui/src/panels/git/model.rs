//! The Git panel's decisions, free of GPUI (the logic of `use-git-panel.ts`,
//! `worktree-links.ts` and the section components), so tests can drive it.

use wm_api::types::{GitLocalBranch, GitWorktree, StatusEvent, WorktreeLinkState};

/// Which toast level a result deserves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Success,
    /// `toast.warning` in React; the Rust toasts have no warning level.
    Warning,
    Error,
}

/// "linked", "not linked", ... for one link state (`LINK_STATE_LABELS`).
pub fn link_state_label(state: &str) -> &str {
    match state {
        "linked" => "linked",
        "missing" => "not linked",
        "exists" => "skipped, real copy present",
        "other_link" => "skipped, links elsewhere",
        "no_source" => "skipped, not in the app folder",
        "error" => "failed",
        other => other,
    }
}

/// One line per shared path, for the "Last git output" box.
pub fn format_link_states(states: &[WorktreeLinkState]) -> String {
    states
        .iter()
        .map(|s| {
            let msg = if s.message.is_empty() {
                String::new()
            } else {
                format!(" ({})", s.message)
            };
            format!("{}: {}{}", s.path, link_state_label(&s.state), msg)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The toast for the outcome of linking shared paths (`reportLinkStates`).
pub fn link_summary(states: &[WorktreeLinkState]) -> (Level, String) {
    let linked = states.iter().filter(|s| s.state == "linked").count();
    let failed = states.iter().filter(|s| s.state == "error").count();
    let message = format!("{linked} of {} shared paths linked", states.len());
    if failed > 0 {
        (Level::Error, format!("{message}, {failed} failed"))
    } else if linked < states.len() {
        (Level::Warning, format!("{message}, see the output"))
    } else {
        (Level::Success, message)
    }
}

/// A non-fast-forward push is the one failure a force can fix.
pub fn is_push_rejected(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("rejected") || m.contains("non-fast-forward") || m.contains("fetch first")
}

/// The lines of a "one path per line" box, trimmed, blanks dropped.
pub fn parse_paths(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// How a worktree is titled: its branch, `bare`, or `detached @ <sha7>`.
pub fn worktree_title(w: &GitWorktree) -> String {
    if !w.branch.is_empty() {
        w.branch.clone()
    } else if w.bare {
        "bare".into()
    } else {
        format!("detached @ {}", w.head.chars().take(7).collect::<String>())
    }
}

/// The name a worktree goes by in toasts: its branch, else its path.
pub fn worktree_label(w: &GitWorktree) -> String {
    if w.branch.is_empty() {
        w.path.clone()
    } else {
        w.branch.clone()
    }
}

/// The upstream badge of a branch: `origin/x · gone · ↑2 · ↓1`.
pub fn upstream_badge(b: &GitLocalBranch) -> Option<String> {
    if b.upstream.is_empty() {
        return None;
    }
    let mut s = b.upstream.clone();
    if b.gone {
        s.push_str(" · gone");
    }
    if b.ahead > 0 {
        s.push_str(&format!(" · ↑{}", b.ahead));
    }
    if b.behind > 0 {
        s.push_str(&format!(" · ↓{}", b.behind));
    }
    Some(s)
}

/// Whether the app's session is in worktree `w`: the app's own one when the
/// status names none.
pub fn running_in(status: Option<&StatusEvent>, w: &GitWorktree) -> bool {
    match status {
        Some(s) if s.running => {
            if s.worktree.is_empty() {
                w.current
            } else {
                s.worktree == w.path
            }
        }
        _ => false,
    }
}

/// What a bulk delete may touch: not the main or app worktree, and not one
/// running.
pub fn removable_worktrees<'a>(
    worktrees: &'a [GitWorktree],
    status: Option<&StatusEvent>,
) -> Vec<&'a GitWorktree> {
    worktrees
        .iter()
        .filter(|w| !w.main && !w.current && !running_in(status, w))
        .collect()
}

/// Branches that may be deleted: none that is checked out.
pub fn deletable_branches(branches: &[GitLocalBranch]) -> Vec<&GitLocalBranch> {
    branches.iter().filter(|b| b.worktree.is_empty()).collect()
}

/// The date-time range of the branch filter, in Unix seconds. Either end may
/// be open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateRange {
    pub from: Option<i64>,
    pub to: Option<i64>,
}

impl DateRange {
    pub fn is_active(&self) -> bool {
        self.from.is_some() || self.to.is_some()
    }

    /// Branches whose tip commit falls inside the range.
    pub fn apply(&self, branches: &[GitLocalBranch]) -> Vec<GitLocalBranch> {
        if !self.is_active() {
            return branches.to_vec();
        }
        branches
            .iter()
            .filter(|b| {
                self.from.is_none_or(|f| b.date >= f) && self.to.is_none_or(|t| b.date <= t)
            })
            .cloned()
            .collect()
    }
}

/// The branch filter's range from the date picker's value. A range that ends
/// at midnight means "through that day" (the React defaults: 00:00 to 23:59).
pub fn range_from_civil(
    start: Option<jiff::civil::DateTime>,
    end: Option<jiff::civil::DateTime>,
    tz: &jiff::tz::TimeZone,
) -> DateRange {
    let secs = |dt: jiff::civil::DateTime| tz.to_timestamp(dt).ok().map(|t| t.as_second());
    DateRange {
        from: start.and_then(secs),
        to: end.and_then(|e| {
            let e = if e.time() == jiff::civil::Time::midnight() {
                e.date().at(23, 59, 0, 0)
            } else {
                e
            };
            secs(e)
        }),
    }
}

/// The branches count badge
/// The badge of the branches title: `3` or `2 of 3` while filtering.
pub fn branches_count_label(shown: usize, all: usize, filtering: bool) -> String {
    if filtering {
        format!("{shown} of {all}")
    } else {
        shown.to_string()
    }
}

/// The toast for a finished bulk delete: `Deleted 2 worktrees`.
pub fn bulk_deleted_message(ok: usize, noun: &str) -> String {
    // React printed "branchs"; the plural is spelled properly here.
    let plural = match (ok, noun.ends_with("ch")) {
        (1, _) => "",
        (_, true) => "es",
        _ => "s",
    };
    format!("Deleted {ok} {noun}{plural}")
}

/// The toast for a pull that stopped on conflicts.
pub fn conflicts_message(branch: &str, n: usize) -> String {
    format!(
        "Pull of {branch} stopped on {n} conflicted file{}",
        if n == 1 { "" } else { "s" }
    )
}

/// The file shown relative to the worktree it conflicts in.
pub fn relative_to(root: &str, file: &str) -> String {
    if !root.is_empty()
        && let Some(rest) = file.strip_prefix(root)
    {
        return rest.trim_start_matches(['\\', '/']).to_string();
    }
    file.to_string()
}

/// What the row of a local branch offers (`BranchesSection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchActions {
    pub push: Option<String>,
    pub pull: Option<String>,
    /// The checkout button's tooltip; `None` when the branch is checked out.
    pub checkout: Option<String>,
    pub delete: String,
}

pub fn branch_actions(b: &GitLocalBranch, running: bool) -> BranchActions {
    let has_upstream = !b.upstream.is_empty() && !b.gone;
    let push = if b.upstream.is_empty() || b.gone || b.ahead > 0 {
        Some(if has_upstream {
            format!(
                "Push {} commit{} to {}",
                b.ahead,
                if b.ahead == 1 { "" } else { "s" },
                b.upstream
            )
        } else {
            "Publish branch to a remote".to_string()
        })
    } else {
        None
    };
    let pull = (!b.worktree.is_empty() && has_upstream).then(|| {
        if running {
            "Stop the app to pull".to_string()
        } else {
            format!("Pull {} into {}", b.upstream, b.name)
        }
    });
    let checkout = b.worktree.is_empty().then(|| {
        if running {
            "Stop the app to switch branches".to_string()
        } else {
            "Check out in this app's folder".to_string()
        }
    });
    let delete = if b.worktree.is_empty() {
        "Delete branch"
    } else {
        "Checked out in a worktree: cannot delete"
    }
    .to_string();
    BranchActions {
        push,
        pull,
        checkout,
        delete,
    }
}

/// The result of a bulk delete.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct BulkOutcome {
    pub ok: usize,
    pub failed: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(path: &str, st: &str, msg: &str) -> WorktreeLinkState {
        WorktreeLinkState {
            path: path.into(),
            state: st.into(),
            message: msg.into(),
        }
    }

    fn branch(name: &str) -> GitLocalBranch {
        GitLocalBranch {
            name: name.into(),
            ..Default::default()
        }
    }

    fn wt(path: &str) -> GitWorktree {
        GitWorktree {
            path: path.into(),
            ..Default::default()
        }
    }

    #[test]
    fn link_states_are_formatted_and_summarised() {
        let states = vec![
            state("node_modules", "linked", "created (junction)"),
            state(".env", "exists", ""),
            state("dist", "error", "boom"),
        ];
        assert_eq!(
            format_link_states(&states),
            "node_modules: linked (created (junction))\n.env: skipped, real copy present\ndist: failed (boom)"
        );
        assert_eq!(
            link_summary(&states),
            (Level::Error, "1 of 3 shared paths linked, 1 failed".into())
        );
        assert_eq!(
            link_summary(&states[..2]),
            (
                Level::Warning,
                "1 of 2 shared paths linked, see the output".into()
            )
        );
        assert_eq!(
            link_summary(&states[..1]),
            (Level::Success, "1 of 1 shared paths linked".into())
        );
    }

    #[test]
    fn rejected_pushes_are_recognised() {
        assert!(is_push_rejected("! [rejected] main -> main (fetch first)"));
        assert!(is_push_rejected("Updates were REJECTED because"));
        assert!(is_push_rejected("non-fast-forward"));
        assert!(!is_push_rejected("fatal: unable to access remote"));
    }

    #[test]
    fn paths_are_trimmed() {
        assert_eq!(
            parse_paths(" node_modules \n\n.env\r\n"),
            vec!["node_modules", ".env"]
        );
    }

    #[test]
    fn worktree_titles() {
        let mut w = wt("/r");
        w.branch = "main".into();
        assert_eq!(worktree_title(&w), "main");
        w.branch.clear();
        w.head = "0123456789".into();
        assert_eq!(worktree_title(&w), "detached @ 0123456");
        w.bare = true;
        assert_eq!(worktree_title(&w), "bare");
        assert_eq!(worktree_label(&w), "/r");
    }

    #[test]
    fn upstream_badges() {
        let mut b = branch("x");
        assert_eq!(upstream_badge(&b), None);
        b.upstream = "origin/x".into();
        assert_eq!(upstream_badge(&b).unwrap(), "origin/x");
        b.gone = true;
        b.ahead = 2;
        b.behind = 1;
        assert_eq!(upstream_badge(&b).unwrap(), "origin/x · gone · ↑2 · ↓1");
    }

    #[test]
    fn main_and_own_and_running_worktrees_are_not_removable() {
        let mut main = wt("/r");
        main.main = true;
        main.current = true;
        let own = {
            let mut w = wt("/own");
            w.current = true;
            w
        };
        let a = wt("/a");
        let b = wt("/b");
        let all = vec![main, own, a, b];
        let paths = |v: Vec<&GitWorktree>| v.iter().map(|w| w.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(removable_worktrees(&all, None)), vec!["/a", "/b"]);
        let running = StatusEvent {
            running: true,
            worktree: "/a".into(),
            ..Default::default()
        };
        assert_eq!(paths(removable_worktrees(&all, Some(&running))), vec!["/b"]);
        // No worktree named: the app's own one runs.
        let own_running = StatusEvent {
            running: true,
            ..Default::default()
        };
        assert!(running_in(Some(&own_running), &all[1]));
        assert!(!running_in(Some(&own_running), &all[2]));
        assert!(!running_in(None, &all[1]));
    }

    #[test]
    fn checked_out_branches_cannot_be_deleted() {
        let mut a = branch("a");
        a.worktree = "/wt".into();
        let b = branch("b");
        let all = vec![a, b];
        let names: Vec<_> = deletable_branches(&all)
            .iter()
            .map(|b| b.name.clone())
            .collect();
        assert_eq!(names, vec!["b"]);
    }

    #[test]
    fn date_range_filters_by_tip_commit() {
        let mut a = branch("a");
        a.date = 100;
        let mut b = branch("b");
        b.date = 200;
        let mut c = branch("c");
        c.date = 300;
        let all = vec![a, b, c];
        let names = |r: DateRange| {
            r.apply(&all)
                .iter()
                .map(|b| b.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(DateRange::default()), vec!["a", "b", "c"]);
        assert_eq!(
            names(DateRange {
                from: Some(150),
                to: None
            }),
            vec!["b", "c"]
        );
        assert_eq!(
            names(DateRange {
                from: None,
                to: Some(200)
            }),
            vec!["a", "b"]
        );
        assert_eq!(
            names(DateRange {
                from: Some(150),
                to: Some(250)
            }),
            vec!["b"]
        );
        assert_eq!(branches_count_label(1, 3, true), "1 of 3");
        assert_eq!(branches_count_label(3, 3, false), "3");
    }

    #[test]
    fn picker_values_become_unix_ranges() {
        use jiff::civil::date;
        let utc = jiff::tz::TimeZone::UTC;
        let day = date(2024, 3, 5);
        let r = range_from_civil(Some(day.at(0, 0, 0, 0)), Some(day.at(0, 0, 0, 0)), &utc);
        assert_eq!(r.from, Some(1_709_596_800));
        // An end at midnight covers the whole day.
        assert_eq!(r.to, Some(1_709_596_800 + 23 * 3600 + 59 * 60));
        let r = range_from_civil(None, Some(day.at(12, 30, 0, 0)), &utc);
        assert_eq!(
            (r.from, r.to),
            (None, Some(1_709_596_800 + 12 * 3600 + 30 * 60))
        );
        assert_eq!(range_from_civil(None, None, &utc), DateRange::default());
    }

    #[test]
    fn branch_actions_follow_the_row_rules() {
        let mut b = branch("feat");
        // Not published: publish, checkout, no pull.
        let a = branch_actions(&b, false);
        assert_eq!(a.push.as_deref(), Some("Publish branch to a remote"));
        assert_eq!(a.pull, None);
        assert_eq!(
            a.checkout.as_deref(),
            Some("Check out in this app's folder")
        );
        assert_eq!(a.delete, "Delete branch");
        // Published, in sync, checked out: pull only.
        b.upstream = "origin/feat".into();
        b.worktree = "/wt".into();
        let a = branch_actions(&b, false);
        assert_eq!(a.push, None);
        assert_eq!(a.pull.as_deref(), Some("Pull origin/feat into feat"));
        assert_eq!(a.checkout, None);
        assert_eq!(a.delete, "Checked out in a worktree: cannot delete");
        // Ahead: push with a count.
        b.ahead = 1;
        assert_eq!(
            branch_actions(&b, false).push.as_deref(),
            Some("Push 1 commit to origin/feat")
        );
        b.ahead = 3;
        assert_eq!(
            branch_actions(&b, true).pull.as_deref(),
            Some("Stop the app to pull")
        );
        // Gone upstream: publish again, nothing to pull.
        b.gone = true;
        let a = branch_actions(&b, false);
        assert_eq!(a.push.as_deref(), Some("Publish branch to a remote"));
        assert_eq!(a.pull, None);
        b.worktree.clear();
        assert_eq!(
            branch_actions(&b, true).checkout.as_deref(),
            Some("Stop the app to switch branches")
        );
    }

    #[test]
    fn messages() {
        assert_eq!(bulk_deleted_message(1, "worktree"), "Deleted 1 worktree");
        assert_eq!(bulk_deleted_message(2, "branch"), "Deleted 2 branches");
        assert_eq!(
            conflicts_message("main", 1),
            "Pull of main stopped on 1 conflicted file"
        );
        assert_eq!(
            conflicts_message("main", 2),
            "Pull of main stopped on 2 conflicted files"
        );
        assert_eq!(relative_to("/r", "/r/a/b.txt"), "a/b.txt");
        assert_eq!(relative_to("", "/r/a"), "/r/a");
    }
}
