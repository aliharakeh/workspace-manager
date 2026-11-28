//! Notes methods (port of `handlers/notes.go`).

use wm_api::methods as m;
use wm_api::types as t;

use super::Registry;
use crate::args;

args!(ListArgs {
    app_id: i64 = "appID"
});
args!(SaveArgs {
    app_id: i64 = "appID",
    id: i64 = "id",
    body: t::NoteSaveInput = "body"
});
args!(NoteArgs {
    app_id: i64 = "appID",
    id: i64 = "id"
});

impl Registry<'_> {
    pub(crate) fn notes(&self) {
        self.sync(m::NOTES_LIST, |o, _, a: ListArgs| o.notes_list(a.app_id));
        self.sync(m::NOTES_SAVE, |o, _, a: SaveArgs| {
            o.notes_save(a.app_id, a.id, a.body)
        });
        self.sync(m::NOTES_DELETE, |o, _, a: NoteArgs| {
            o.notes_delete(a.app_id, a.id)
        });
        self.sync(m::NOTES_IMAGE, |o, _, a: NoteArgs| {
            o.notes_image(a.app_id, a.id)
        });
    }
}
