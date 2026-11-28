//! Routing: the selection of workspace, app, tab and config set (port of
//! `frontend/lib/routes.ts`, `hooks/use-route.ts` and the "normalize the URL"
//! effect of `App.tsx`).
//!
//! There is no address bar here, but the React app's locations are kept as
//! the canonical text form of a [`Route`] (`/w/<slug>-<id>/a/<slug>-<id>/<tab>
//! ?set=<id>`), so the parse/format tests port one to one and a route can be
//! logged, stored or typed into a future "go to" box. Navigation itself is
//! the [`Route`] value held by [`crate::state::Nav`].

use wm_api::types::{App, Workspace};

/// The tabs of an app page, in the order the React app shows them. The URL
/// segment of each is [`AppTab::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppTab {
    Env,
    Templates,
    Run,
    Notes,
    Git,
    Logs,
}

impl AppTab {
    pub const ALL: [AppTab; 6] = [
        AppTab::Env,
        AppTab::Templates,
        AppTab::Run,
        AppTab::Notes,
        AppTab::Git,
        AppTab::Logs,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            AppTab::Env => "env",
            AppTab::Templates => "templates",
            AppTab::Run => "run",
            AppTab::Notes => "notes",
            AppTab::Git => "git",
            AppTab::Logs => "logs",
        }
    }

    pub fn parse(s: &str) -> Option<AppTab> {
        AppTab::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// What is open. `config_set_id` mirrors the selected app's active config set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Route {
    pub workspace_id: Option<i64>,
    pub app_id: Option<i64>,
    pub tab: Option<AppTab>,
    pub config_set_id: Option<i64>,
}

pub const HOME_ROUTE: Route = Route {
    workspace_id: None,
    app_id: None,
    tab: None,
    config_set_id: None,
};

impl Route {
    pub fn home() -> Route {
        HOME_ROUTE
    }

    /// A workspace page.
    pub fn workspace(id: i64) -> Route {
        Route {
            workspace_id: Some(id),
            ..HOME_ROUTE
        }
    }

    /// An app page on `tab`, with the app's active config set.
    pub fn app(workspace_id: i64, app: &App, tab: AppTab) -> Route {
        Route {
            workspace_id: Some(workspace_id),
            app_id: Some(app.id),
            tab: Some(tab),
            config_set_id: app.active_config_set_id,
        }
    }

    /// The tab shown for the app (`env` when none is set).
    pub fn tab_or_default(&self) -> AppTab {
        self.tab.unwrap_or(AppTab::Env)
    }
}

/// Human-readable path segment for a name, e.g. "My App" -> "my-app".
pub fn slugify(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    if out.is_empty() { "item".into() } else { out }
}

/// Parses a segment of the form "my-app-3": the slug is whatever precedes the
/// trailing "-<digits>".
fn parse_segment(segment: &str) -> Option<i64> {
    let (_, digits) = segment.rsplit_once('-')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn format_segment(name: &str, id: i64) -> String {
    format!("{}-{}", slugify(name), id)
}

/// Parses a location (path plus optional `?query`). Unknown or malformed
/// segments fall back to [`HOME_ROUTE`].
///
/// ```text
/// /w/<ws>-<wsId>                       workspace only
/// /w/<ws>-<wsId>/a/<app>-<appId>       app, env tab
/// /w/<ws>-<wsId>/a/<app>-<appId>/logs  app, logs tab
/// ...?set=<configSetId>                activated config set
/// ```
pub fn parse_route(location: &str) -> Route {
    let (pathname, search) = match location.split_once('?') {
        Some((p, s)) => (p, s),
        None => (location, ""),
    };
    let parts: Vec<&str> = pathname.split('/').filter(|p| !p.is_empty()).collect();
    if parts.first() != Some(&"w") || parts.len() < 2 {
        return HOME_ROUTE;
    }
    let Some(workspace_id) = parse_segment(parts[1]) else {
        return HOME_ROUTE;
    };
    let mut app_id = None;
    let mut tab = None;
    if parts.get(2) == Some(&"a")
        && parts.len() >= 4
        && let Some(id) = parse_segment(parts[3])
    {
        app_id = Some(id);
        // The old per-kind run tabs all map to the run tab.
        let raw = match parts.get(4).copied() {
            Some("setup" | "dev" | "build" | "prod") => Some("run"),
            other => other,
        };
        tab = raw.and_then(AppTab::parse);
    }
    let config_set_id = search
        .split('&')
        .find_map(|kv| kv.strip_prefix("set="))
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok());
    Route {
        workspace_id: Some(workspace_id),
        app_id,
        tab,
        config_set_id,
    }
}

/// Builds the location of a route. Names only affect the slug; resolution
/// always uses ids.
pub fn format_route(route: &Route, workspace_name: Option<&str>, app_name: Option<&str>) -> String {
    let Some(ws) = route.workspace_id else {
        return "/".into();
    };
    let ws_name = workspace_name
        .map(str::to_owned)
        .unwrap_or_else(|| format!("w{ws}"));
    let mut path = format!("/w/{}", format_segment(&ws_name, ws));
    if let Some(app) = route.app_id {
        let name = app_name
            .map(str::to_owned)
            .unwrap_or_else(|| format!("a{app}"));
        path.push_str(&format!("/a/{}", format_segment(&name, app)));
        if let Some(tab) = route.tab {
            path.push('/');
            path.push_str(tab.as_str());
        }
        if let Some(set) = route.config_set_id {
            path.push_str(&format!("?set={set}"));
        }
    }
    path
}

/// The "normalize the URL" effect of `App.tsx`: once data is loaded, a route
/// never points at a missing workspace or app. Returns the route to go to, or
/// `None` when the current one is fine.
///
/// * no workspace selected: the first workspace (in the daemon's order, as
///   React does), when there is one;
/// * unknown workspace: home;
/// * unknown app: its workspace page;
/// * the route's config set differs from the app's active one: the same app
///   page with the active set (keeping the tab, `env` by default).
pub fn normalize_route(
    route: &Route,
    loading: bool,
    workspaces: &[Workspace],
    apps_of: impl Fn(i64) -> Vec<App>,
) -> Option<Route> {
    if loading {
        return None;
    }
    let Some(ws_id) = route.workspace_id else {
        return workspaces.first().map(|w| Route::workspace(w.id));
    };
    if !workspaces.iter().any(|w| w.id == ws_id) {
        return Some(HOME_ROUTE);
    }
    let app_id = route.app_id?;
    match apps_of(ws_id).into_iter().find(|a| a.id == app_id) {
        None => Some(Route::workspace(ws_id)),
        Some(app) if route.config_set_id != app.active_config_set_id => {
            Some(Route::app(ws_id, &app, route.tab_or_default()))
        }
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: i64, name: &str) -> Workspace {
        Workspace {
            id,
            name: name.into(),
            ..Default::default()
        }
    }

    fn app(id: i64, ws: i64, set: Option<i64>) -> App {
        App {
            id,
            workspace_id: ws,
            name: format!("app{id}"),
            active_config_set_id: set,
            ..Default::default()
        }
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("My App"), "my-app");
        assert_eq!(slugify("  --Weird__Name!!  "), "weird-name");
        assert_eq!(slugify("***"), "item");
        assert_eq!(slugify(""), "item");
    }

    #[test]
    fn parses_and_formats_each_shape() {
        assert_eq!(parse_route("/"), HOME_ROUTE);
        assert_eq!(parse_route("/nope"), HOME_ROUTE);
        assert_eq!(parse_route("/w/demo"), HOME_ROUTE, "no id");
        assert_eq!(parse_route("/w/demo-4"), Route::workspace(4));
        let r = parse_route("/w/demo-4/a/web-9/logs?set=12");
        assert_eq!(
            r,
            Route {
                workspace_id: Some(4),
                app_id: Some(9),
                tab: Some(AppTab::Logs),
                config_set_id: Some(12)
            }
        );
        assert_eq!(
            format_route(&r, Some("Demo"), Some("Web")),
            "/w/demo-4/a/web-9/logs?set=12"
        );
        assert_eq!(
            format_route(&Route::workspace(4), Some("Demo"), None),
            "/w/demo-4"
        );
        assert_eq!(format_route(&HOME_ROUTE, None, None), "/");
        assert_eq!(
            format_route(&Route::workspace(4), None, None),
            "/w/w4-4",
            "no name falls back to w<id>"
        );
    }

    #[test]
    fn legacy_run_kinds_and_bad_values() {
        for kind in ["setup", "dev", "build", "prod"] {
            let r = parse_route(&format!("/w/a-1/a/b-2/{kind}"));
            assert_eq!(r.tab, Some(AppTab::Run), "{kind}");
        }
        assert_eq!(parse_route("/w/a-1/a/b-2/bogus").tab, None);
        assert_eq!(parse_route("/w/a-1/a/b-2?set=x").config_set_id, None);
        assert_eq!(parse_route("/w/a-1/a/b").app_id, None);
        assert_eq!(parse_route("/w/a-1/a/b-2?x=1&set=7").config_set_id, Some(7));
    }

    #[test]
    fn format_parse_round_trip() {
        let r = Route {
            workspace_id: Some(1),
            app_id: Some(2),
            tab: Some(AppTab::Notes),
            config_set_id: Some(3),
        };
        assert_eq!(parse_route(&format_route(&r, Some("A b"), Some("c D"))), r);
    }

    #[test]
    fn tabs_round_trip() {
        for t in AppTab::ALL {
            assert_eq!(AppTab::parse(t.as_str()), Some(t));
        }
        assert_eq!(AppTab::parse("nope"), None);
    }

    #[test]
    fn normalize_waits_for_data_then_picks_first_workspace() {
        let list = vec![ws(5, "a"), ws(6, "b")];
        assert_eq!(normalize_route(&HOME_ROUTE, true, &list, |_| vec![]), None);
        assert_eq!(
            normalize_route(&HOME_ROUTE, false, &list, |_| vec![]),
            Some(Route::workspace(5))
        );
        assert_eq!(normalize_route(&HOME_ROUTE, false, &[], |_| vec![]), None);
    }

    #[test]
    fn normalize_drops_missing_entities() {
        let list = vec![ws(5, "a")];
        let apps = |_| vec![app(1, 5, Some(10))];
        assert_eq!(
            normalize_route(&Route::workspace(99), false, &list, apps),
            Some(HOME_ROUTE)
        );
        let gone = Route {
            workspace_id: Some(5),
            app_id: Some(42),
            tab: Some(AppTab::Git),
            config_set_id: None,
        };
        assert_eq!(
            normalize_route(&gone, false, &list, apps),
            Some(Route::workspace(5))
        );
    }

    #[test]
    fn normalize_follows_the_active_config_set() {
        let list = vec![ws(5, "a")];
        let apps = |_| vec![app(1, 5, Some(10))];
        let stale = Route {
            workspace_id: Some(5),
            app_id: Some(1),
            tab: None,
            config_set_id: Some(3),
        };
        let fixed = normalize_route(&stale, false, &list, apps).unwrap();
        assert_eq!(fixed.config_set_id, Some(10));
        assert_eq!(fixed.tab, Some(AppTab::Env), "tab defaults to env");
        assert_eq!(normalize_route(&fixed, false, &list, apps), None);
        let keep_tab = Route {
            tab: Some(AppTab::Run),
            ..stale
        };
        assert_eq!(
            normalize_route(&keep_tab, false, &list, apps).unwrap().tab,
            Some(AppTab::Run)
        );
    }
}
