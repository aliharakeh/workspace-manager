//! The state an app shows (port of `frontend/lib/app-state.ts`).

use wm_api::types::StatusEvent;

/// True for a session that ends by itself (build, setup) rather than a run.
pub fn is_task_kind(kind: &str) -> bool {
    kind == "build" || kind == "setup"
}

/// The state shown for an app: its session kind while it is going, else idle.
pub fn app_state_label(running: bool, kind: &str) -> &'static str {
    if !running {
        return "Idle";
    }
    match kind {
        "build" => "Building",
        "setup" => "Setting up",
        "dev" => "Running dev",
        "prod" => "Running prod",
        _ => "Running",
    }
}

/// The visual state of an app: running (a run), task (build/setup going),
/// failed (stopped with an error from its last session) or idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppVisualState {
    Running,
    Task,
    Failed,
    Idle,
}

pub fn app_visual_state(running: bool, kind: &str, error: &str) -> AppVisualState {
    if running {
        return if is_task_kind(kind) {
            AppVisualState::Task
        } else {
            AppVisualState::Running
        };
    }
    if error.is_empty() {
        AppVisualState::Idle
    } else {
        AppVisualState::Failed
    }
}

/// [`app_visual_state`] of a status (idle without one).
pub fn visual_state_of(status: Option<&StatusEvent>) -> AppVisualState {
    match status {
        Some(s) => app_visual_state(s.running, &s.kind, &s.error),
        None => AppVisualState::Idle,
    }
}

/// The distinct ready URLs of a running session, in first-seen order.
pub fn ready_urls(status: Option<&StatusEvent>) -> Vec<String> {
    let Some(s) = status.filter(|s| s.running) else {
        return Vec::new();
    };
    let mut seen = Vec::new();
    for url in s.processes.iter().flat_map(|p| p.urls.iter()) {
        if !seen.contains(url) {
            seen.push(url.clone());
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_api::types::ProcessState;

    #[test]
    fn labels() {
        assert_eq!(app_state_label(false, "dev"), "Idle");
        assert_eq!(app_state_label(true, "build"), "Building");
        assert_eq!(app_state_label(true, "setup"), "Setting up");
        assert_eq!(app_state_label(true, "dev"), "Running dev");
        assert_eq!(app_state_label(true, "prod"), "Running prod");
        assert_eq!(app_state_label(true, "custom"), "Running");
    }

    #[test]
    fn visual_states() {
        use AppVisualState::*;
        assert_eq!(app_visual_state(true, "dev", ""), Running);
        assert_eq!(app_visual_state(true, "build", ""), Task);
        assert_eq!(app_visual_state(false, "dev", "boom"), Failed);
        assert_eq!(app_visual_state(false, "dev", ""), Idle);
        assert_eq!(
            app_visual_state(true, "dev", "ignored while running"),
            Running
        );
        assert_eq!(visual_state_of(None), Idle);
    }

    #[test]
    fn ready_urls_are_distinct_and_only_while_running() {
        let st = StatusEvent {
            running: true,
            processes: vec![
                ProcessState {
                    urls: vec!["http://a".into(), "http://b".into()],
                    ..Default::default()
                },
                ProcessState {
                    urls: vec!["http://a".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(ready_urls(Some(&st)), ["http://a", "http://b"]);
        let stopped = StatusEvent {
            running: false,
            ..st
        };
        assert!(ready_urls(Some(&stopped)).is_empty());
        assert!(ready_urls(None).is_empty());
    }
}
