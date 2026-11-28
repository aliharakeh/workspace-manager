//! Method registry (port of `shared/api/methods.go`). The daemon refuses to
//! start when a method has no handler or a handler has no method.

pub const NOTES_LIST: &str = "notes.list";
pub const NOTES_SAVE: &str = "notes.save";
pub const NOTES_DELETE: &str = "notes.delete";
pub const NOTES_IMAGE: &str = "notes.image";
pub const ENV_PROVIDER_RUN: &str = "envProvider.run";
pub const ENV_PROVIDER_STOP: &str = "envProvider.stop";
pub const ENV_PROVIDER_GET: &str = "envProvider.get";
pub const ENV_PROVIDER_SAVE: &str = "envProvider.save";
pub const HELLO: &str = "hello";
pub const STOP: &str = "server.stop";
pub const SUBSCRIBE: &str = "events.subscribe";
pub const WORKSPACES_LIST: &str = "workspaces.list";
pub const WORKSPACES_CREATE: &str = "workspaces.create";
pub const WORKSPACES_UPDATE: &str = "workspaces.update";
pub const WORKSPACES_DELETE: &str = "workspaces.delete";
pub const WORKSPACES_LOGO: &str = "workspaces.logo";
pub const WORKSPACES_REORDER: &str = "workspaces.reorder";
pub const WORKSPACES_SET_PINNED: &str = "workspaces.setPinned";
pub const APPS_LIST: &str = "apps.list";
pub const APPS_GET: &str = "apps.get";
pub const APPS_CREATE: &str = "apps.create";
pub const APPS_UPDATE: &str = "apps.update";
pub const APPS_REORDER: &str = "apps.reorder";
pub const APPS_DELETE: &str = "apps.delete";
pub const APPS_OPEN_FOLDER: &str = "apps.openFolder";
pub const APPS_EDITORS: &str = "apps.editors";
pub const APPS_OPEN_IN_EDITOR: &str = "apps.openInEditor";
pub const CONFIG_SETS_LIST: &str = "configSets.list";
pub const CONFIG_SETS_DETAIL: &str = "configSets.detail";
pub const CONFIG_SETS_CREATE: &str = "configSets.create";
pub const CONFIG_SETS_UPDATE: &str = "configSets.update";
pub const CONFIG_SETS_DELETE: &str = "configSets.delete";
pub const CONFIG_SETS_ACTIVATE: &str = "configSets.activate";
pub const CONFIG_SETS_COPY_FROM: &str = "configSets.copyFrom";
pub const CONFIG_SETS_APPLY_CHANGES: &str = "configSets.applyChanges";
pub const CONFIG_SETS_COMPARE: &str = "configSets.compare";
pub const CONFIG_SETS_LINK_SHARED: &str = "configSets.linkShared";
pub const CONFIG_SETS_UNLINK_SHARED: &str = "configSets.unlinkShared";
pub const SHARED_LINKS_REFRESH: &str = "sharedLinks.refresh";
pub const SHARED_SETS_LIST: &str = "sharedSets.list";
pub const SHARED_SETS_GET: &str = "sharedSets.get";
pub const SHARED_SETS_CREATE: &str = "sharedSets.create";
pub const SHARED_SETS_RENAME: &str = "sharedSets.rename";
pub const SHARED_SETS_DELETE: &str = "sharedSets.delete";
pub const SHARED_VARS_CREATE: &str = "sharedVars.create";
pub const SHARED_VARS_UPDATE: &str = "sharedVars.update";
pub const SHARED_VARS_DELETE: &str = "sharedVars.delete";
pub const ENV_VARS_LIST: &str = "envVars.list";
pub const ENV_VARS_CREATE: &str = "envVars.create";
pub const ENV_VARS_UPDATE: &str = "envVars.update";
pub const ENV_VARS_DELETE: &str = "envVars.delete";
pub const ENV_VARS_IMPORT: &str = "envVars.import";
pub const TEMPLATES_LIST: &str = "templates.list";
pub const TEMPLATES_CREATE: &str = "templates.create";
pub const TEMPLATES_UPDATE: &str = "templates.update";
pub const TEMPLATES_DELETE: &str = "templates.delete";
pub const TEMPLATES_RENDER: &str = "templates.render";
pub const PACKAGE_SCRIPTS_LIST: &str = "packageScripts.list";
pub const RUN_CONFIG_LIST: &str = "runConfig.list";
pub const RUN_CONFIG_DELETE: &str = "runConfig.delete";
pub const RUNNER_START: &str = "runner.start";
pub const RUN_CONFIG_GET: &str = "runConfig.get";
pub const RUN_CONFIG_SAVE: &str = "runConfig.save";
pub const RUNNER_STATUS: &str = "runner.status";
pub const RUNNER_WORKSPACE_STATUS: &str = "runner.workspaceStatus";
pub const RUNNER_OUTPUT: &str = "runner.output";
pub const RUNNER_DIAGNOSTICS: &str = "runner.diagnostics";
pub const RUNNER_RESIZE: &str = "runner.resize";
pub const RUNNER_RUN: &str = "runner.run";
pub const RUNNER_DEV: &str = "runner.dev";
pub const RUNNER_PROD: &str = "runner.prod";
pub const RUNNER_BUILD: &str = "runner.build";
pub const RUNNER_SETUP: &str = "runner.setup";
pub const RUNNER_STOP: &str = "runner.stop";
pub const RUNNER_RELOAD: &str = "runner.reload";
pub const RUNNER_START_WORKSPACE: &str = "runner.startWorkspace";
pub const RUNNER_STOP_WORKSPACE: &str = "runner.stopWorkspace";
pub const WORKTREE_LINKS_GET: &str = "worktreeLinks.get";
pub const WORKTREE_LINKS_SAVE: &str = "worktreeLinks.save";
pub const RUNNER_START_IN: &str = "runner.startIn";
pub const PORTS_LIST: &str = "ports.list";
pub const PORTS_KILL: &str = "ports.kill";
pub const READY_URL_PATTERNS_LIST: &str = "readyUrlPatterns.list";
pub const READY_URL_PATTERNS_CREATE: &str = "readyUrlPatterns.create";
pub const READY_URL_PATTERNS_UPDATE: &str = "readyUrlPatterns.update";
pub const READY_URL_PATTERNS_DELETE: &str = "readyUrlPatterns.delete";
pub const SETTINGS_GET: &str = "settings.get";
pub const SETTINGS_SET: &str = "settings.set";
pub const FS_READ_APP_FILE: &str = "fs.readAppFile";
pub const BLUEPRINTS_LIST: &str = "blueprints.list";
pub const BLUEPRINTS_CREATE: &str = "blueprints.create";
pub const BLUEPRINTS_UPDATE: &str = "blueprints.update";
pub const BLUEPRINTS_DELETE: &str = "blueprints.delete";
pub const BLUEPRINTS_CREATE_APP: &str = "blueprints.createApp";
pub const BLUEPRINTS_RESOLVE: &str = "blueprints.resolve";
pub const BLUEPRINTS_SEND_INPUT: &str = "blueprints.sendInput";
pub const BLUEPRINTS_RESIZE: &str = "blueprints.resize";
pub const BLUEPRINTS_CANCEL: &str = "blueprints.cancel";
pub const WORKSPACES_EXPORT: &str = "workspaces.export";
pub const WORKSPACES_IMPORT: &str = "workspaces.import";

/// One method and whether an agent client may call it as well as the GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Method {
    pub name: &'static str,
    pub agent: bool,
}

/// Every daemon method, in registry order.
pub const METHODS: &[Method] = &[
    Method {
        name: NOTES_LIST,
        agent: true,
    },
    Method {
        name: NOTES_SAVE,
        agent: true,
    },
    Method {
        name: NOTES_DELETE,
        agent: true,
    },
    Method {
        name: NOTES_IMAGE,
        agent: true,
    },
    Method {
        name: ENV_PROVIDER_RUN,
        agent: true,
    },
    Method {
        name: ENV_PROVIDER_STOP,
        agent: true,
    },
    Method {
        name: ENV_PROVIDER_GET,
        agent: true,
    },
    Method {
        name: ENV_PROVIDER_SAVE,
        agent: true,
    },
    Method {
        name: HELLO,
        agent: true,
    },
    Method {
        name: STOP,
        agent: true,
    },
    Method {
        name: SUBSCRIBE,
        agent: true,
    },
    Method {
        name: WORKSPACES_LIST,
        agent: true,
    },
    Method {
        name: WORKSPACES_CREATE,
        agent: true,
    },
    Method {
        name: WORKSPACES_UPDATE,
        agent: true,
    },
    Method {
        name: WORKSPACES_DELETE,
        agent: true,
    },
    Method {
        name: WORKSPACES_LOGO,
        agent: true,
    },
    Method {
        name: WORKSPACES_EXPORT,
        agent: true,
    },
    Method {
        name: WORKSPACES_IMPORT,
        agent: true,
    },
    Method {
        name: WORKSPACES_REORDER,
        agent: true,
    },
    Method {
        name: WORKSPACES_SET_PINNED,
        agent: true,
    },
    Method {
        name: APPS_LIST,
        agent: true,
    },
    Method {
        name: APPS_GET,
        agent: true,
    },
    Method {
        name: APPS_CREATE,
        agent: true,
    },
    Method {
        name: APPS_UPDATE,
        agent: true,
    },
    Method {
        name: APPS_REORDER,
        agent: true,
    },
    Method {
        name: APPS_DELETE,
        agent: true,
    },
    Method {
        name: APPS_OPEN_FOLDER,
        agent: true,
    },
    Method {
        name: APPS_EDITORS,
        agent: true,
    },
    Method {
        name: APPS_OPEN_IN_EDITOR,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_LIST,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_DETAIL,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_CREATE,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_UPDATE,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_DELETE,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_ACTIVATE,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_COPY_FROM,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_APPLY_CHANGES,
        agent: false,
    },
    Method {
        name: CONFIG_SETS_COMPARE,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_LINK_SHARED,
        agent: true,
    },
    Method {
        name: CONFIG_SETS_UNLINK_SHARED,
        agent: true,
    },
    Method {
        name: SHARED_LINKS_REFRESH,
        agent: true,
    },
    Method {
        name: SHARED_SETS_LIST,
        agent: true,
    },
    Method {
        name: SHARED_SETS_GET,
        agent: true,
    },
    Method {
        name: SHARED_SETS_CREATE,
        agent: true,
    },
    Method {
        name: SHARED_SETS_RENAME,
        agent: true,
    },
    Method {
        name: SHARED_SETS_DELETE,
        agent: true,
    },
    Method {
        name: SHARED_VARS_CREATE,
        agent: true,
    },
    Method {
        name: SHARED_VARS_UPDATE,
        agent: true,
    },
    Method {
        name: SHARED_VARS_DELETE,
        agent: true,
    },
    Method {
        name: ENV_VARS_LIST,
        agent: true,
    },
    Method {
        name: ENV_VARS_CREATE,
        agent: true,
    },
    Method {
        name: ENV_VARS_UPDATE,
        agent: true,
    },
    Method {
        name: ENV_VARS_DELETE,
        agent: true,
    },
    Method {
        name: ENV_VARS_IMPORT,
        agent: true,
    },
    Method {
        name: TEMPLATES_LIST,
        agent: true,
    },
    Method {
        name: TEMPLATES_CREATE,
        agent: true,
    },
    Method {
        name: TEMPLATES_UPDATE,
        agent: true,
    },
    Method {
        name: TEMPLATES_DELETE,
        agent: true,
    },
    Method {
        name: TEMPLATES_RENDER,
        agent: false,
    },
    Method {
        name: PACKAGE_SCRIPTS_LIST,
        agent: true,
    },
    Method {
        name: RUN_CONFIG_LIST,
        agent: true,
    },
    Method {
        name: RUN_CONFIG_DELETE,
        agent: true,
    },
    Method {
        name: RUNNER_START,
        agent: true,
    },
    Method {
        name: RUN_CONFIG_GET,
        agent: true,
    },
    Method {
        name: RUN_CONFIG_SAVE,
        agent: true,
    },
    Method {
        name: RUNNER_STATUS,
        agent: true,
    },
    Method {
        name: RUNNER_WORKSPACE_STATUS,
        agent: true,
    },
    Method {
        name: RUNNER_OUTPUT,
        agent: true,
    },
    Method {
        name: RUNNER_DIAGNOSTICS,
        agent: true,
    },
    Method {
        name: RUNNER_RESIZE,
        agent: false,
    },
    Method {
        name: RUNNER_RUN,
        agent: true,
    },
    Method {
        name: RUNNER_DEV,
        agent: true,
    },
    Method {
        name: RUNNER_PROD,
        agent: true,
    },
    Method {
        name: RUNNER_BUILD,
        agent: true,
    },
    Method {
        name: RUNNER_SETUP,
        agent: true,
    },
    Method {
        name: RUNNER_STOP,
        agent: true,
    },
    Method {
        name: RUNNER_RELOAD,
        agent: true,
    },
    Method {
        name: RUNNER_START_WORKSPACE,
        agent: true,
    },
    Method {
        name: RUNNER_STOP_WORKSPACE,
        agent: true,
    },
    Method {
        name: WORKTREE_LINKS_GET,
        agent: false,
    },
    Method {
        name: WORKTREE_LINKS_SAVE,
        agent: false,
    },
    Method {
        name: RUNNER_START_IN,
        agent: false,
    },
    Method {
        name: PORTS_LIST,
        agent: true,
    },
    Method {
        name: PORTS_KILL,
        agent: true,
    },
    Method {
        name: READY_URL_PATTERNS_LIST,
        agent: true,
    },
    Method {
        name: READY_URL_PATTERNS_CREATE,
        agent: true,
    },
    Method {
        name: READY_URL_PATTERNS_UPDATE,
        agent: true,
    },
    Method {
        name: READY_URL_PATTERNS_DELETE,
        agent: true,
    },
    Method {
        name: SETTINGS_GET,
        agent: false,
    },
    Method {
        name: SETTINGS_SET,
        agent: false,
    },
    Method {
        name: FS_READ_APP_FILE,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_LIST,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_CREATE,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_UPDATE,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_DELETE,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_CREATE_APP,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_RESOLVE,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_SEND_INPUT,
        agent: true,
    },
    Method {
        name: BLUEPRINTS_RESIZE,
        agent: false,
    },
    Method {
        name: BLUEPRINTS_CANCEL,
        agent: true,
    },
];

/// Methods an agent client may call, in registry order.
pub fn agent_methods() -> impl Iterator<Item = &'static Method> {
    METHODS.iter().filter(|m| m.agent)
}

pub fn find_method(name: &str) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_and_permissions() {
        let mut names: Vec<_> = METHODS.iter().map(|m| m.name).collect();
        names.sort();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len());
        assert_eq!(n, 100);
        assert!(!find_method(SETTINGS_GET).unwrap().agent);
        assert!(find_method(APPS_LIST).unwrap().agent);
    }
}
