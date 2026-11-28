//! Keyboard shortcuts (port of `frontend/lib/shortcuts.ts`).
//!
//! A shortcut is stored in the daemon's settings as text, exactly as the
//! React app writes it (`"ctrl+p"`, `"d"`, `"ctrl+shift+arrowup"`), so the Go
//! and Rust GUIs share the setting. This module parses and formats that text,
//! matches it against a GPUI [`Keystroke`] and turns it into a GPUI binding
//! for the actions below. [`apply_keymap`] (re)binds the configurable
//! actions whenever the settings change.

use std::collections::HashMap;

use gpui::{App, KeyBinding, Keystroke, NoAction, actions};

pub const SEARCH_SHORTCUT_KEY: &str = "shortcut.search";
pub const THEME_SHORTCUT_KEY: &str = "shortcut.theme";

pub const DEFAULT_SEARCH_SHORTCUT: &str = "ctrl+p";
pub const DEFAULT_THEME_SHORTCUT: &str = "d";

/// Default value of a shortcut setting, if `key` is one.
pub fn default_shortcut(key: &str) -> Option<&'static str> {
    match key {
        SEARCH_SHORTCUT_KEY => Some(DEFAULT_SEARCH_SHORTCUT),
        THEME_SHORTCUT_KEY => Some(DEFAULT_THEME_SHORTCUT),
        _ => None,
    }
}

/// The defaults of every shortcut setting (`DEFAULT_SHORTCUTS`).
pub fn default_shortcuts() -> HashMap<String, String> {
    [
        (SEARCH_SHORTCUT_KEY, DEFAULT_SEARCH_SHORTCUT),
        (THEME_SHORTCUT_KEY, DEFAULT_THEME_SHORTCUT),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

actions!(
    workspace_manager,
    [
        /// Opens the search palette (`shortcut.search`).
        OpenSearch,
        /// Switches between the light and dark theme (`shortcut.theme`).
        ToggleTheme,
        /// Opens the settings dialog.
        OpenSettings,
        /// Shows or hides the sidebar.
        ToggleSidebar,
        /// Quits the app (macOS convention).
        Quit,
    ]
);

/// A parsed shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    /// Normalized key: lowercase letter, "space", "f1", "arrowup", ...
    pub key: String,
}

/// Parses a stored shortcut like "ctrl+p". `None` when malformed.
pub fn parse_shortcut(raw: &str) -> Option<Shortcut> {
    if raw.is_empty() {
        return None;
    }
    let mut s = Shortcut {
        ctrl: false,
        alt: false,
        shift: false,
        meta: false,
        key: String::new(),
    };
    for part in raw.to_lowercase().split('+') {
        match part {
            "ctrl" | "control" => s.ctrl = true,
            "alt" | "option" => s.alt = true,
            "shift" => s.shift = true,
            "meta" | "cmd" | "command" | "super" | "win" | "windows" => s.meta = true,
            "" => {}
            other => s.key = other.to_string(),
        }
    }
    if s.key.is_empty() { None } else { Some(s) }
}

/// A shortcut is usable when it has at least one modifier plus a key.
pub fn is_valid_shortcut(raw: &str) -> bool {
    parse_shortcut(raw).is_some_and(|s| s.ctrl || s.alt || s.shift || s.meta)
}

const MODIFIER_KEYS: [&str; 4] = ["control", "alt", "shift", "meta"];

/// DOM-style key name (what the settings store) for a GPUI key name.
fn dom_key(gpui_key: &str) -> String {
    match gpui_key {
        "up" => "arrowup".into(),
        "down" => "arrowdown".into(),
        "left" => "arrowleft".into(),
        "right" => "arrowright".into(),
        other => other.to_lowercase(),
    }
}

/// GPUI key name for a stored key.
fn gpui_key(dom: &str) -> String {
    match dom {
        "arrowup" => "up".into(),
        "arrowdown" => "down".into(),
        "arrowleft" => "left".into(),
        "arrowright" => "right".into(),
        other => other.to_string(),
    }
}

/// Turns a recorded keystroke into the stored text (`eventToShortcut`).
/// `None` for a bare modifier or a combination without a modifier.
pub fn keystroke_to_shortcut(k: &Keystroke) -> Option<String> {
    let key = dom_key(&k.key);
    if MODIFIER_KEYS.contains(&key.as_str()) {
        return None;
    }
    let m = &k.modifiers;
    let mut parts = Vec::new();
    if m.control {
        parts.push("ctrl".to_string());
    }
    if m.platform {
        parts.push("meta".into());
    }
    if m.alt {
        parts.push("alt".into());
    }
    if m.shift {
        parts.push("shift".into());
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// Key chips for display, e.g. `["Ctrl", "P"]`, or `["⌘", "P"]` on macOS.
pub fn shortcut_parts(raw: &str) -> Vec<String> {
    shortcut_parts_for(raw, cfg!(target_os = "macos"))
}

fn shortcut_parts_for(raw: &str, mac: bool) -> Vec<String> {
    let Some(s) = parse_shortcut(raw) else {
        return Vec::new();
    };
    let display_key = if s.key.chars().count() == 1 {
        s.key.to_uppercase()
    } else {
        let mut c = s.key.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    };
    let mut parts = Vec::new();
    if mac {
        if s.meta {
            parts.push("⌘".to_string());
        }
        if s.ctrl {
            parts.push("⌃".into());
        }
        if s.alt {
            parts.push("⌥".into());
        }
        if s.shift {
            parts.push("⇧".into());
        }
    } else {
        if s.ctrl {
            parts.push("Ctrl".to_string());
        }
        if s.meta {
            parts.push("Meta".into());
        }
        if s.alt {
            parts.push("Alt".into());
        }
        if s.shift {
            parts.push("Shift".into());
        }
    }
    parts.push(display_key);
    parts
}

/// "Ctrl P" style text for tooltips.
pub fn format_shortcut(raw: &str) -> String {
    shortcut_parts(raw).join(" ")
}

/// Whether a keystroke is exactly this shortcut (`matchesShortcut`).
pub fn matches_shortcut(raw: &str, k: &Keystroke, is_held: bool) -> bool {
    if is_held {
        return false;
    }
    let Some(s) = parse_shortcut(raw) else {
        return false;
    };
    let m = &k.modifiers;
    m.control == s.ctrl
        && m.platform == s.meta
        && m.alt == s.alt
        && m.shift == s.shift
        && dom_key(&k.key) == s.key
}

/// The GPUI keystroke text of a stored shortcut (`"ctrl-p"`), or `None` when
/// it does not parse.
pub fn to_gpui_keystroke(raw: &str) -> Option<String> {
    let s = parse_shortcut(raw)?;
    let mut out = Vec::new();
    if s.ctrl {
        out.push("ctrl".to_string());
    }
    if s.alt {
        out.push("alt".into());
    }
    if s.shift {
        out.push("shift".into());
    }
    if s.meta {
        out.push("cmd".into());
    }
    out.push(gpui_key(&s.key));
    Some(out.join("-"))
}

/// What is currently bound for the configurable shortcuts, so a change can
/// unbind the old keys first (GPUI has no "remove binding": a `NoAction`
/// binding added later suppresses an earlier one).
#[derive(Default)]
pub struct Keymap {
    search: Option<String>,
    theme: Option<String>,
}

/// Context of the search shortcut: it works everywhere, inputs included.
const SEARCH_CONTEXT: Option<&str> = None;
/// Context of the theme shortcut: like React, it is ignored while typing.
const THEME_CONTEXT: Option<&str> = Some("!Input");

impl Keymap {
    /// Binds the fixed shortcuts once.
    pub fn bind_fixed(cx: &mut App) {
        if cfg!(target_os = "macos") {
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.bind_keys([KeyBinding::new("cmd-,", OpenSettings, None)]);
            cx.bind_keys([KeyBinding::new("cmd-b", ToggleSidebar, None)]);
        } else {
            cx.bind_keys([KeyBinding::new("ctrl-,", OpenSettings, None)]);
            // The sidebar's own shortcut in the web app.
            cx.bind_keys([KeyBinding::new("ctrl-b", ToggleSidebar, None)]);
        }
    }

    /// Rebinds the search and theme shortcuts from the settings (merged over
    /// the defaults). Malformed values fall back to the default, like a
    /// missing setting.
    pub fn apply(&mut self, settings: &HashMap<String, String>, cx: &mut App) {
        let pick = |key: &str| {
            let configured = settings
                .get(key)
                .map(String::as_str)
                .and_then(to_gpui_keystroke);
            configured.or_else(|| default_shortcut(key).and_then(to_gpui_keystroke))
        };
        let search = pick(SEARCH_SHORTCUT_KEY);
        let theme = pick(THEME_SHORTCUT_KEY);
        rebind(&mut self.search, search, SEARCH_CONTEXT, cx, OpenSearch);
        rebind(&mut self.theme, theme, THEME_CONTEXT, cx, ToggleTheme);
    }

    /// The bound keystrokes (for tests and tooltips): (search, theme).
    pub fn bound(&self) -> (Option<&str>, Option<&str>) {
        (self.search.as_deref(), self.theme.as_deref())
    }
}

fn rebind<A: gpui::Action + Clone>(
    slot: &mut Option<String>,
    next: Option<String>,
    context: Option<&str>,
    cx: &mut App,
    action: A,
) {
    if *slot == next {
        return;
    }
    let predicate = context
        .and_then(|c| gpui::KeyBindingContextPredicate::parse(c).ok())
        .map(std::rc::Rc::new);
    let bind = |keys: &str, action: Box<dyn gpui::Action>, cx: &mut App| match KeyBinding::load(
        keys,
        action,
        predicate.clone(),
        false,
        None,
        cx,
    ) {
        Ok(b) => cx.bind_keys([b]),
        Err(e) => tracing::warn!("cannot bind {keys}: {e}"),
    };
    if let Some(old) = slot.take() {
        bind(&old, Box::new(NoAction), cx);
    }
    if let Some(new) = &next {
        bind(new, Box::new(action), cx);
    }
    *slot = next;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &str) -> Keystroke {
        // `Keystroke::parse` wants a 'static string.
        Keystroke::parse(Box::leak(s.to_string().into_boxed_str())).unwrap()
    }

    #[test]
    fn parses_stored_text() {
        let s = parse_shortcut("Ctrl+Shift+ArrowUp").unwrap();
        assert!(s.ctrl && s.shift && !s.alt && !s.meta);
        assert_eq!(s.key, "arrowup");
        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("ctrl+").is_none());
        assert!(parse_shortcut("cmd+k").unwrap().meta);
        assert!(parse_shortcut("win+k").unwrap().meta);
        assert!(parse_shortcut("option+x").unwrap().alt);
    }

    #[test]
    fn valid_needs_a_modifier() {
        assert!(is_valid_shortcut("ctrl+p"));
        assert!(
            !is_valid_shortcut("d"),
            "the default theme key is not valid for recording"
        );
        assert!(!is_valid_shortcut("ctrl"));
    }

    #[test]
    fn matches_exact_modifiers_only() {
        assert!(matches_shortcut("ctrl+p", &ks("ctrl-p"), false));
        assert!(!matches_shortcut("ctrl+p", &ks("ctrl-shift-p"), false));
        assert!(!matches_shortcut("ctrl+p", &ks("p"), false));
        assert!(
            !matches_shortcut("ctrl+p", &ks("ctrl-p"), true),
            "held keys do not repeat"
        );
        assert!(matches_shortcut("d", &ks("d"), false));
        assert!(!matches_shortcut("d", &ks("ctrl-d"), false));
        assert!(matches_shortcut("ctrl+arrowup", &ks("ctrl-up"), false));
        assert!(matches_shortcut("alt+space", &ks("alt-space"), false));
    }

    #[test]
    fn records_keystrokes() {
        assert_eq!(
            keystroke_to_shortcut(&ks("ctrl-p")).as_deref(),
            Some("ctrl+p")
        );
        assert_eq!(
            keystroke_to_shortcut(&ks("ctrl-alt-shift-up")).as_deref(),
            Some("ctrl+alt+shift+arrowup")
        );
        assert_eq!(keystroke_to_shortcut(&ks("p")), None, "needs a modifier");
        assert_eq!(keystroke_to_shortcut(&ks("shift")), None);
    }

    #[test]
    fn formats_parts_per_platform() {
        assert_eq!(
            shortcut_parts_for("ctrl+shift+p", false),
            ["Ctrl", "Shift", "P"]
        );
        assert_eq!(shortcut_parts_for("meta+p", false), ["Meta", "P"]);
        assert_eq!(shortcut_parts_for("meta+p", true), ["⌘", "P"]);
        assert_eq!(
            shortcut_parts_for("ctrl+arrowup", false),
            ["Ctrl", "Arrowup"]
        );
        assert!(shortcut_parts_for("", false).is_empty());
    }

    #[test]
    fn converts_to_gpui_keystrokes() {
        assert_eq!(to_gpui_keystroke("ctrl+p").as_deref(), Some("ctrl-p"));
        assert_eq!(
            to_gpui_keystroke("ctrl+shift+arrowup").as_deref(),
            Some("ctrl-shift-up")
        );
        assert_eq!(to_gpui_keystroke("meta+k").as_deref(), Some("cmd-k"));
        assert_eq!(to_gpui_keystroke("d").as_deref(), Some("d"));
        assert_eq!(to_gpui_keystroke("ctrl+"), None);
        // Every converted keystroke must parse in GPUI.
        for raw in ["ctrl+p", "d", "alt+space", "ctrl+arrowleft", "shift+f5"] {
            let k: &'static str = Box::leak(to_gpui_keystroke(raw).unwrap().into_boxed_str());
            assert!(Keystroke::parse(k).is_ok(), "{raw}");
        }
    }

    #[test]
    fn defaults() {
        let d = default_shortcuts();
        assert_eq!(d[SEARCH_SHORTCUT_KEY], "ctrl+p");
        assert_eq!(d[THEME_SHORTCUT_KEY], "d");
    }
}
