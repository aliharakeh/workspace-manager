//! Ports, ready-URL patterns, settings and file reads (port of the
//! `system()` half of `handlers/system.go`).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(PidArgs { pid: i64 = "pid" });
args!(IdArgs { id: i64 = "id" });
args!(UpdatePatternArgs {
    id: i64 = "id",
    body: t::ReadyUrlPatternUpdateInput = "body"
});
args!(ReadFileArgs {
    app_id: i64 = "appID",
    path: String = "path"
});

impl Registry<'_> {
    pub(crate) fn system(&self) {
        self.sync(m::PORTS_LIST, |o, _, _: serde_json::Value| o.ports_list());
        self.sync(m::PORTS_KILL, |o, _, a: PidArgs| o.ports_kill(a.pid));

        self.sync(m::READY_URL_PATTERNS_LIST, |o, _, _: serde_json::Value| {
            o.ready_url_patterns_list()
        });
        self.sync(
            m::READY_URL_PATTERNS_CREATE,
            |o, _, a: t::ReadyUrlPatternCreateInput| o.ready_url_patterns_create(a),
        );
        self.sync(
            m::READY_URL_PATTERNS_UPDATE,
            |o, _, a: UpdatePatternArgs| o.ready_url_patterns_update(a.id, a.body),
        );
        self.sync(m::READY_URL_PATTERNS_DELETE, |o, _, a: IdArgs| {
            o.ready_url_patterns_delete(a.id)
        });

        self.sync(m::SETTINGS_GET, |o, _, _: serde_json::Value| {
            o.settings_get()
        });
        self.sync(m::SETTINGS_SET, |o, _, a: t::SettingsSetInput| {
            o.settings_set(&a.key, &a.value)
        });

        self.sync(m::FS_READ_APP_FILE, |o, _, a: ReadFileArgs| {
            o.fs_read_app_file(a.app_id, &a.path)
        });
    }
}
