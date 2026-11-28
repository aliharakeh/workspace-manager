//! `configSets.compare` (port of `handlers/compare.go`). For an agent client
//! private env vars and templates come back as a status only (no values); the
//! GUI gets the values, as it does from `configSets.detail`.

use wm_api::methods as m;

use super::{CLIENT_AGENT, Registry};
use crate::args;

args!(CompareIn {
    left_id: i64 = "leftID",
    right_id: i64 = "rightID"
});

impl Registry<'_> {
    pub(crate) fn config_set_compare(&self) {
        self.sync(m::CONFIG_SETS_COMPARE, |o, ctx, i: CompareIn| {
            o.config_sets_compare(i.left_id, i.right_id, ctx.kind == CLIENT_AGENT)
        });
    }
}
