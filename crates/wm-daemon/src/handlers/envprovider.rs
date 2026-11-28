//! Env provider handlers (port of `handlers/envprovider.go`): get and save.
//! The daemon owner adds `envProvider.run` and `envProvider.stop` to
//! `env_provider` (they need the services).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(ProvIn {
    shared: bool = "shared",
    id: i64 = "id"
});
args!(ProvSaveIn {
    shared: bool = "shared",
    id: i64 = "id",
    body: t::EnvProvider = "body"
});

impl Registry<'_> {
    pub(crate) fn env_provider(&self) {
        self.sync(m::ENV_PROVIDER_GET, |o, _, i: ProvIn| {
            o.env_provider_get(i.shared, i.id)
        });
        self.sync(m::ENV_PROVIDER_SAVE, |o, _, i: ProvSaveIn| {
            o.env_provider_save(i.shared, i.id, i.body)
        });
    }
}
