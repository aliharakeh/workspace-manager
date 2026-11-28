//! `runConfig.*` handlers (the `scripts` part of `handlers/runner.go`).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(RcListIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID"
});
args!(RcKindIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    kind: String = "kind"
});
args!(RcSaveIn {
    app_id: i64 = "appID",
    config_set_id: i64 = "configSetID",
    kind: String = "kind",
    body: t::RunConfigSaveInput = "body",
});

impl Registry<'_> {
    pub(crate) fn run_configs(&self) {
        self.sync(m::RUN_CONFIG_LIST, |o, _, i: RcListIn| {
            o.run_config_list(i.app_id, i.config_set_id)
        });
        self.sync(m::RUN_CONFIG_DELETE, |o, _, i: RcKindIn| {
            o.run_config_delete(i.app_id, i.config_set_id, &i.kind)
        });
        self.sync(m::RUN_CONFIG_GET, |o, _, i: RcKindIn| {
            o.run_config_get(i.app_id, i.config_set_id, &i.kind)
        });
        self.sync(m::RUN_CONFIG_SAVE, |o, _, i: RcSaveIn| {
            o.run_config_save(i.app_id, i.config_set_id, &i.kind, i.body)
        });
    }
}
