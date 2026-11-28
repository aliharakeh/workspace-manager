//! `SettingsStore` (`settings-provider.tsx`): the daemon's settings merged
//! over their defaults, and the notification setting keys
//! (`frontend/lib/notifications.ts`; keep them in sync with the daemon's
//! `services/notifier`).

use std::collections::HashMap;

use gpui::{Context, EventEmitter};

use crate::api::Api;
use crate::shortcuts::default_shortcuts;
use crate::state::Notices;

pub const NOTIFY_ENABLED_KEY: &str = "notifications.enabled";
pub const NOTIFY_ON_READY_KEY: &str = "notifications.on_ready";
pub const NOTIFY_ON_FINISHED_KEY: &str = "notifications.on_finished";
pub const NOTIFY_ON_ERROR_KEY: &str = "notifications.on_error";
pub const NOTIFY_ON_IDLE_KEY: &str = "notifications.on_idle";
pub const NOTIFY_IDLE_SECONDS_KEY: &str = "notifications.idle_seconds";

/// Defaults of the notification settings: the backend is opt-out (a missing
/// key means on, "0" off).
pub fn default_notifications() -> HashMap<String, String> {
    [
        (NOTIFY_ENABLED_KEY, "1"),
        (NOTIFY_ON_READY_KEY, "1"),
        (NOTIFY_ON_FINISHED_KEY, "1"),
        (NOTIFY_ON_ERROR_KEY, "1"),
        (NOTIFY_ON_IDLE_KEY, "1"),
        (NOTIFY_IDLE_SECONDS_KEY, "15"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

/// Settings store booleans as "1"/"0"; anything but "0" counts as on.
pub fn setting_on(value: Option<&str>) -> bool {
    value != Some("0")
}

/// The default of any setting that has one.
pub fn default_setting(key: &str) -> Option<String> {
    default_shortcuts()
        .remove(key)
        .or_else(|| default_notifications().remove(key))
}

pub struct SettingsStore {
    api: Api,
    notices: gpui::Entity<Notices>,
    /// All settings merged over their defaults.
    pub settings: HashMap<String, String>,
    /// True once the daemon's settings have been loaded.
    pub ready: bool,
}

/// Emitted whenever a setting changes (also when a save is rolled back).
pub struct SettingsChanged;

impl EventEmitter<SettingsChanged> for SettingsStore {}

impl SettingsStore {
    pub fn new(api: Api, notices: gpui::Entity<Notices>) -> Self {
        let mut settings = default_shortcuts();
        settings.extend(default_notifications());
        Self {
            api,
            notices,
            settings,
            ready: false,
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }

    /// The value, or `fallback` when unset.
    pub fn get_or<'a>(&'a self, key: &str, fallback: &'a str) -> &'a str {
        self.get(key).unwrap_or(fallback)
    }

    pub fn is_on(&self, key: &str) -> bool {
        setting_on(self.get(key))
    }

    /// Loads the daemon's settings over the defaults.
    pub fn load(&mut self, cx: &mut Context<Self>) {
        let api = self.api.clone();
        cx.spawn(async move |this, cx| {
            let result = api.settings().get().await;
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(server) => s.settings.extend(server),
                    Err(e) => {
                        let msg = if e.message.is_empty() {
                            "Failed to load settings".to_string()
                        } else {
                            e.message
                        };
                        s.notices.update(cx, |n, cx| n.error(msg, cx));
                    }
                }
                s.ready = true;
                cx.emit(SettingsChanged);
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves a setting; applied at once, restored if the daemon refuses.
    pub fn set(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        let previous = self.settings.clone();
        self.settings.insert(key.to_string(), value.to_string());
        cx.emit(SettingsChanged);
        cx.notify();
        let api = self.api.clone();
        let (key, value) = (key.to_string(), value.to_string());
        cx.spawn(async move |this, cx| {
            if let Err(e) = api.settings().set(&key, &value).await {
                let _ = this.update(cx, |s, cx| {
                    s.settings = previous;
                    let msg = if e.message.is_empty() {
                        "Failed to save setting".to_string()
                    } else {
                        e.message
                    };
                    s.notices.update(cx, |n, cx| n.error(msg, cx));
                    cx.emit(SettingsChanged);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Restores a setting to its default.
    pub fn reset(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(d) = default_setting(key) {
            self.set(key, &d, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_out_semantics() {
        assert!(setting_on(None));
        assert!(setting_on(Some("1")));
        assert!(!setting_on(Some("0")));
        assert!(setting_on(Some("whatever")));
    }

    #[test]
    fn defaults_cover_shortcuts_and_notifications() {
        assert_eq!(
            default_setting("shortcut.search").as_deref(),
            Some("ctrl+p")
        );
        assert_eq!(
            default_setting("notifications.idle_seconds").as_deref(),
            Some("15")
        );
        assert_eq!(default_setting("nope"), None);
    }
}
