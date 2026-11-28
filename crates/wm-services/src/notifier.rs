//! Notification setting keys and kinds (port of `notifier.go`).
//!
//! Settings are opt-out: a missing key means enabled, "0" disables it. Keep
//! these in sync with the frontend defaults (`frontend/lib/notifications.ts`).

use std::collections::HashMap;

pub const NOTIFY_KEY_ENABLED: &str = "notifications.enabled";
pub const NOTIFY_KEY_READY: &str = "notifications.on_ready";
pub const NOTIFY_KEY_FINISHED: &str = "notifications.on_finished";
pub const NOTIFY_KEY_ERROR: &str = "notifications.on_error";
pub const NOTIFY_KEY_IDLE: &str = "notifications.on_idle";
pub const NOTIFY_KEY_IDLE_SECS: &str = "notifications.idle_seconds";

pub const DEFAULT_IDLE_SECONDS: i64 = 15;

pub const NOTIFY_READY: &str = "ready";
pub const NOTIFY_FINISHED: &str = "finished";
pub const NOTIFY_ERROR: &str = "error";
pub const NOTIFY_IDLE: &str = "idle";

fn notify_key(kind: &str) -> &'static str {
    match kind {
        NOTIFY_READY => NOTIFY_KEY_READY,
        NOTIFY_FINISHED => NOTIFY_KEY_FINISHED,
        NOTIFY_ERROR => NOTIFY_KEY_ERROR,
        NOTIFY_IDLE => NOTIFY_KEY_IDLE,
        _ => "",
    }
}

fn setting<'a>(settings: &'a HashMap<String, String>, key: &str) -> &'a str {
    settings.get(key).map_or("", |v| v.trim())
}

/// Whether notifications of `kind` are on, given the settings map.
pub fn notify_enabled(settings: &HashMap<String, String>, kind: &str) -> bool {
    if setting(settings, NOTIFY_KEY_ENABLED) == "0" {
        return false;
    }
    let key = notify_key(kind);
    !key.is_empty() && setting(settings, key) != "0"
}

/// The delay before assuming a URL-less app is running.
pub fn idle_seconds(settings: &HashMap<String, String>) -> i64 {
    match setting(settings, NOTIFY_KEY_IDLE_SECS).parse::<i64>() {
        Ok(n) if n >= 1 => n.min(600),
        _ => DEFAULT_IDLE_SECONDS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [&str; 4] = [NOTIFY_READY, NOTIFY_FINISHED, NOTIFY_ERROR, NOTIFY_IDLE];

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn notify_enabled_defaults_on() {
        let settings = HashMap::new();
        for kind in KINDS {
            assert!(
                notify_enabled(&settings, kind),
                "{kind} should default to enabled"
            );
        }
    }

    #[test]
    fn notify_enabled_master_switch() {
        let settings = map(&[(NOTIFY_KEY_ENABLED, "0")]);
        for kind in KINDS {
            assert!(
                !notify_enabled(&settings, kind),
                "master switch off should disable {kind}"
            );
        }
    }

    #[test]
    fn notify_enabled_per_kind() {
        let settings = map(&[(NOTIFY_KEY_ERROR, "0")]);
        assert!(!notify_enabled(&settings, NOTIFY_ERROR));
        assert!(notify_enabled(&settings, NOTIFY_READY));
        assert!(!notify_enabled(&settings, "unknown"));
    }

    #[test]
    fn idle_seconds_cases() {
        for (raw, want) in [
            ("", DEFAULT_IDLE_SECONDS),
            ("0", DEFAULT_IDLE_SECONDS),
            ("-5", DEFAULT_IDLE_SECONDS),
            ("abc", DEFAULT_IDLE_SECONDS),
            ("30", 30),
            ("9999", 600),
        ] {
            assert_eq!(
                idle_seconds(&map(&[(NOTIFY_KEY_IDLE_SECS, raw)])),
                want,
                "{raw:?}"
            );
        }
    }

    /// The keys are stored in the user's database and mirrored by the GUI
    /// (`wm-gui/src/state/settings.rs`); they must never change.
    #[test]
    fn keys_are_stable() {
        assert_eq!(
            [
                NOTIFY_KEY_ENABLED,
                NOTIFY_KEY_READY,
                NOTIFY_KEY_FINISHED,
                NOTIFY_KEY_ERROR,
                NOTIFY_KEY_IDLE,
                NOTIFY_KEY_IDLE_SECS,
            ],
            [
                "notifications.enabled",
                "notifications.on_ready",
                "notifications.on_finished",
                "notifications.on_error",
                "notifications.on_idle",
                "notifications.idle_seconds",
            ]
        );
    }
}
