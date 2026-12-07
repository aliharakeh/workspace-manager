//! The app state widgets (`AppStatusDot` and `AppStateBadge` of
//! `app-run-controls.tsx`) and the workspace logo (`workspace-logo.tsx`).

use gpui::{
    AnyElement, App, InteractiveElement as _, IntoElement as _, ParentElement as _, Styled as _,
    img, px,
};
use wm_api::types::{StatusEvent, Workspace};

use crate::app_state::{AppVisualState, app_state_label, visual_state_of};
use crate::state::Stores;
use crate::ui::prelude::*;
use crate::ui::{Tone, status_dot, theme};

/// A dot for an app's state.
pub fn app_status_dot(status: Option<&StatusEvent>) -> impl gpui::IntoElement {
    let state = visual_state_of(status);
    let (running, kind, error) = match status {
        Some(s) => (s.running, s.kind.as_str(), s.error.as_str()),
        None => (false, "", ""),
    };
    let title = if state == AppVisualState::Failed {
        error.to_string()
    } else {
        app_state_label(running, kind).to_string()
    };
    let dot = gpui::div()
        .id("app-status-dot")
        .child(status_dot(Tone::from(state)));
    if title.is_empty() {
        dot.into_any_element()
    } else {
        tooltip_text(dot, title).into_any_element()
    }
}

/// A colored pill with a dot: the running configuration's name, Building,
/// Failed or Idle.
pub fn app_state_badge(status: Option<&StatusEvent>) -> impl gpui::IntoElement {
    let state = visual_state_of(status);
    let (running, kind, config, error) = match status {
        Some(s) => (
            s.running,
            s.kind.as_str(),
            s.config_name.as_str(),
            s.error.as_str(),
        ),
        None => (false, "", "", ""),
    };
    let mut label = match state {
        AppVisualState::Failed => "Failed".to_string(),
        AppVisualState::Running if !config.is_empty() => config.to_string(),
        _ => app_state_label(running, kind).to_string(),
    };
    let mut title = match state {
        AppVisualState::Failed => error.to_string(),
        AppVisualState::Running if !config.is_empty() => format!("Running {config}"),
        _ => label.clone(),
    };
    // A run an agent started with temporary changes (never stored).
    if let Some(s) = status.filter(|s| s.running && s.temporary) {
        label = format!("{label} \u{b7} temporary");
        title = temporary_run_title(&title, &s.overridden_keys);
    }
    let badge = gpui::div()
        .id("app-state-badge")
        .child(pill(label).tone(Tone::from(state)).with_dot());
    if title.is_empty() {
        badge.into_any_element()
    } else {
        tooltip_text(badge, title).into_any_element()
    }
}

/// The tooltip of a temporary run: what runs and the variables changed for
/// this run only.
fn temporary_run_title(title: &str, keys: &[String]) -> String {
    if keys.is_empty() {
        format!("{title} with temporary commands (not saved)")
    } else {
        format!(
            "{title} with temporary values (not saved): {}",
            keys.join(", ")
        )
    }
}

/// The workspace's logo, or a folder in the workspace's color when it has none
/// (or while it loads). `size` is the side in pixels.
pub fn workspace_logo(ws: &Workspace, size: f32, cx: &mut App) -> AnyElement {
    let stores = cx.global::<Stores>().clone();
    let image = stores.workspaces.update(cx, |w, cx| w.logo(ws, cx));
    match image {
        Some(image) => img(image)
            .size(px(size))
            .flex_shrink_0()
            .rounded(px(2.))
            .into_any_element(),
        None => {
            let mut icon = Icon::new(IconName::Folder).size(px(size)).flex_shrink_0();
            if let Some(color) = ws.color.as_deref().and_then(theme::workspace_color) {
                icon = icon.text_color(color);
            }
            icon.into_any_element()
        }
    }
}
