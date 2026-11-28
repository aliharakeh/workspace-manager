//! Notes (port of `notes.go`).

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use wm_api::types as t;
use wm_api::{Error, Result, errf};
use wm_db::models::Note;
use wm_db::queries::{CreateNoteParams, UpdateNoteParams};

use super::{Ops, ok};

const MAX_NOTE_IMAGE: usize = 5 * 1024 * 1024;

fn note_images_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("images").join("notes")
}

fn note_image_path(data_dir: &Path, name: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    note_images_dir(data_dir)
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn note_from_row(data_dir: &Path, row: &Note) -> Result<t::Note> {
    let items: Vec<t::NoteItem> = serde_json::from_str::<Option<Vec<t::NoteItem>>>(&row.items)
        .map_err(|e| Error::failed(e.to_string()))?
        .unwrap_or_default();
    Ok(t::Note {
        id: row.id,
        app_id: row.app_id,
        title: row.title.clone(),
        content: row.content.clone(),
        items,
        image_path: note_image_path(data_dir, &row.image),
        created_at: row.created_at.clone(),
        updated_at: row.updated_at.clone(),
    })
}

/// Removes a managed note image; a missing file is not an error. Only
/// daemon-generated basenames may be used, never caller-supplied paths.
fn remove_note_image(data_dir: &Path, name: &str) -> Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    let base_ok = Path::new(name)
        .file_name()
        .is_some_and(|b| b.to_string_lossy() == name);
    if !base_ok || !name.starts_with("note-") {
        return Err(Error::failed("invalid managed image name"));
    }
    match std::fs::remove_file(note_images_dir(data_dir).join(name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::failed(e.to_string())),
    }
}

/// Removes every named image, reporting the errors joined by newlines.
pub(crate) fn remove_note_images(data_dir: &Path, names: &[String]) -> Result<()> {
    let errs: Vec<String> = names
        .iter()
        .filter_map(|n| remove_note_image(data_dir, n).err().map(|e| e.message))
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Error::failed(errs.join("\n")))
    }
}

fn store_note_image(data_dir: &Path, encoded: &str) -> Result<String> {
    use image::ImageFormat;
    if encoded.len() > MAX_NOTE_IMAGE.div_ceil(3) * 4 {
        return Err(Error::invalid("image must be 5 MB or smaller"));
    }
    // Go's decoder ignores carriage returns and newlines.
    let cleaned: String = encoded
        .chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .collect();
    let data = match STANDARD.decode(cleaned.as_bytes()) {
        Ok(d) if !d.is_empty() && d.len() <= MAX_NOTE_IMAGE => d,
        _ => return Err(Error::invalid("invalid base64 image (maximum 5 MB)")),
    };
    let bad = || Error::invalid("use a PNG, JPEG or GIF image up to 40 megapixels");
    let format = image::guess_format(&data).map_err(|_| bad())?;
    let ext = match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        _ => return Err(bad()),
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(&data), format);
    reader.no_limits();
    let (w, h) = reader.into_dimensions().map_err(|_| bad())?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(bad());
    }
    image::load_from_memory_with_format(&data, format)
        .map_err(|e| errf!(Invalid, "invalid image: {e}"))?;

    let dir = note_images_dir(data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| Error::failed(e.to_string()))?;
    let mut file = tempfile::Builder::new()
        .prefix("note-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(&dir)
        .map_err(|e| Error::failed(e.to_string()))?;
    let name = file
        .path()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    {
        use std::io::Write;
        file.write_all(&data)
            .map_err(|e| Error::failed(e.to_string()))?;
    }
    file.keep()
        .map_err(|e| Error::failed(e.error.to_string()))?;
    Ok(name)
}

fn not_found() -> Error {
    Error::not_found("note not found for this app")
}

impl Ops {
    pub fn notes_list(&self, app_id: i64) -> Result<Vec<t::Note>> {
        self.apps_get(app_id)?;
        let rows = self.db.with(|q| q.list_notes(app_id))?;
        rows.iter()
            .map(|r| note_from_row(self.db.data_dir(), r))
            .collect()
    }

    pub fn notes_save(&self, app_id: i64, id: i64, mut body: t::NoteSaveInput) -> Result<t::Note> {
        let _g = self.notes_mu.lock().unwrap();
        let data_dir = self.db.data_dir();
        self.apps_get(app_id)?;
        body.title = body.title.trim().to_string();
        if body.title.is_empty() || body.title.len() > 300 {
            return Err(Error::invalid("title is required (maximum 300 bytes)"));
        }
        if body.content.len() > 100000 || body.items.len() > 500 {
            return Err(Error::invalid(
                "note is too large (100,000 bytes or 500 checklist items)",
            ));
        }
        for item in &mut body.items {
            item.text = item.text.trim().to_string();
            if item.text.is_empty() || item.text.len() > 2000 {
                return Err(Error::invalid(
                    "checklist items need text (maximum 2,000 bytes)",
                ));
            }
        }
        let mut old_image = String::new();
        if id != 0 {
            let row = self
                .db
                .with(|q| q.get_note(id, app_id))
                .ok()
                .flatten()
                .ok_or_else(not_found)?;
            old_image = row.image;
        }
        let mut next_image = old_image.clone();
        if let Some(data) = &body.image_data {
            next_image = String::new();
            if !data.is_empty() {
                next_image = store_note_image(data_dir, data)?;
            }
        }
        let items = serde_json::to_string(&body.items).map_err(|e| Error::failed(e.to_string()))?;
        let res = self.db.with(|q| {
            if id == 0 {
                q.create_note(&CreateNoteParams {
                    app_id,
                    title: body.title.clone(),
                    content: body.content.clone(),
                    items: items.clone(),
                    image: next_image.clone(),
                })
            } else {
                q.update_note(&UpdateNoteParams {
                    id,
                    app_id,
                    title: body.title.clone(),
                    content: body.content.clone(),
                    items: items.clone(),
                    image: next_image.clone(),
                })?
                .ok_or(wm_db::Error::Sqlite(rusqlite::Error::QueryReturnedNoRows))
            }
        });
        let row = match res {
            Ok(r) => r,
            Err(e) => {
                let mut err: Error = e.into();
                if next_image != old_image
                    && let Err(e2) = remove_note_image(data_dir, &next_image)
                {
                    err.message = format!("{}\n{}", err.message, e2.message);
                }
                return Err(err);
            }
        };
        self.changed("note", &[app_id]);
        if old_image != next_image
            && let Err(e) = remove_note_image(data_dir, &old_image)
        {
            return Err(errf!(
                Failed,
                "note saved but old image cleanup failed: {}",
                e.message
            ));
        }
        note_from_row(data_dir, &row)
    }

    pub fn notes_delete(&self, app_id: i64, id: i64) -> Result<t::OkResult> {
        let _g = self.notes_mu.lock().unwrap();
        let row = self
            .db
            .with(|q| q.get_note(id, app_id))
            .ok()
            .flatten()
            .ok_or_else(not_found)?;
        self.db.with(|q| q.delete_note(id, app_id))?;
        self.changed("note", &[app_id]);
        if let Err(e) = remove_note_image(self.db.data_dir(), &row.image) {
            return Err(errf!(
                Failed,
                "note deleted but image cleanup failed: {}",
                e.message
            ));
        }
        Ok(ok())
    }

    /// Reads by note identity, never by an arbitrary file path.
    pub fn notes_image(&self, app_id: i64, id: i64) -> Result<String> {
        let _g = self.notes_mu.lock().unwrap();
        let row = self
            .db
            .with(|q| q.get_note(id, app_id))
            .ok()
            .flatten()
            .ok_or_else(not_found)?;
        if row.image.is_empty() {
            return Ok(String::new());
        }
        let data = std::fs::read(note_image_path(self.db.data_dir(), &row.image))
            .map_err(|e| Error::failed(e.to_string()))?;
        let ext = Path::new(&row.image)
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(format!("data:image/{ext};base64,{}", STANDARD.encode(data)))
    }

    pub(crate) fn note_images_for_apps(&self, app_ids: &[i64]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for id in app_ids {
            let rows = self.db.with(|q| q.list_notes(*id))?;
            out.extend(
                rows.into_iter()
                    .filter(|r| !r.image.is_empty())
                    .map(|r| r.image),
            );
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testutil::{open_ops, setup};
    use wm_api::Kind;

    fn note_image() -> String {
        let mut buf = Vec::new();
        let img = image::RgbaImage::new(2, 2);
        img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        STANDARD.encode(buf)
    }

    fn require_removed(p: &str) {
        assert!(!Path::new(p).exists(), "image still exists at {p}");
    }

    fn item(text: &str, done: bool) -> t::NoteItem {
        t::NoteItem {
            text: text.into(),
            done,
        }
    }

    #[test]
    fn persistence_and_images() {
        let f = setup();
        let o = &f.o;
        let encoded = note_image();
        let mut input = t::NoteSaveInput {
            title: "  Release checklist  ".into(),
            content: "Context".into(),
            items: vec![item("Ship", true), item("Verify", false)],
            image_data: Some(encoded.clone()),
        };
        let n = o.notes_save(f.app_id, 0, input.clone()).unwrap();
        assert_eq!(n.title, "Release checklist");
        assert_eq!(n.content, "Context");
        assert!(n.items[0].done && !n.items[1].done);
        assert_eq!(f.rec.entities().last().unwrap(), "note");
        let dir = f.dir.path().join("images").join("notes");
        assert!(n.image_path.starts_with(&*dir.to_string_lossy()));
        let first = n.image_path.clone();
        assert!(Path::new(&first).exists());
        let url = o.notes_image(f.app_id, n.id).unwrap();
        assert_eq!(url, format!("data:image/png;base64,{encoded}"));

        // Closing and opening the database runs startup schema upgrades too.
        let app_id = f.app_id;
        drop(f.o);
        let (o, _rec) = open_ops(f.dir.path());
        let notes = o.notes_list(app_id).unwrap();
        assert!(notes.len() == 1 && notes[0].items[0].done);
        let raw = serde_json::to_string(&notes).unwrap();
        assert!(raw.contains(r#""done":true"#) && raw.contains(r#""done":false"#));

        // Omitting image_data keeps the original copy.
        input.image_data = None;
        input.items[1].done = true;
        let n = o.notes_save(app_id, n.id, input.clone()).unwrap();
        assert_eq!(n.image_path, first);
        input.image_data = Some(encoded.clone());
        let n = o.notes_save(app_id, n.id, input.clone()).unwrap();
        require_removed(&first);
        let second = n.image_path.clone();
        input.image_data = Some(String::new());
        let n = o.notes_save(app_id, n.id, input.clone()).unwrap();
        assert_eq!(n.image_path, "");
        require_removed(&second);
        input.image_data = Some(encoded);
        let n = o.notes_save(app_id, n.id, input).unwrap();
        o.notes_delete(app_id, n.id).unwrap();
        require_removed(&n.image_path);
        assert!(o.notes_list(app_id).unwrap().is_empty());
    }

    #[test]
    fn validation_and_app_isolation() {
        let f = setup();
        let o = &f.o;
        let inputs = vec![
            t::NoteSaveInput {
                title: " ".into(),
                ..Default::default()
            },
            t::NoteSaveInput {
                title: "valid".into(),
                items: vec![item(" ", false)],
                ..Default::default()
            },
            t::NoteSaveInput {
                title: "valid".into(),
                items: vec![t::NoteItem::default(); 501],
                ..Default::default()
            },
            t::NoteSaveInput {
                title: "valid".into(),
                content: "a".repeat(100001),
                ..Default::default()
            },
        ];
        for input in inputs {
            let e = o.notes_save(f.app_id, 0, input).unwrap_err();
            assert_eq!(e.kind, Kind::Invalid, "invalid note accepted");
        }
        let too_big = "a".repeat((5usize * 1024 * 1024).div_ceil(3) * 4 + 1);
        for encoded in ["not base64".to_string(), STANDARD.encode("<svg/>"), too_big] {
            let e = o
                .notes_save(
                    f.app_id,
                    0,
                    t::NoteSaveInput {
                        title: "image".into(),
                        image_data: Some(encoded),
                        ..Default::default()
                    },
                )
                .unwrap_err();
            assert_eq!(e.kind, Kind::Invalid, "invalid image accepted");
        }
        let n = o
            .notes_save(
                f.app_id,
                0,
                t::NoteSaveInput {
                    title: "Owned".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let app = o.apps_get(f.app_id).unwrap();
        let other_dir = tempfile::tempdir().unwrap();
        let other = o
            .apps_create(
                app.workspace_id,
                t::AppCreateInput {
                    name: "other".into(),
                    project_path: other_dir.path().to_string_lossy().into_owned(),
                },
            )
            .unwrap();
        let e = o
            .notes_save(
                other.id,
                n.id,
                t::NoteSaveInput {
                    title: "overwrite".into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(e.kind, Kind::NotFound);
        assert_eq!(
            o.notes_delete(other.id, n.id).unwrap_err().kind,
            Kind::NotFound
        );
        assert_eq!(
            o.notes_image(other.id, n.id).unwrap_err().kind,
            Kind::NotFound
        );
        assert!(o.notes_list(other.id).unwrap().is_empty());
        assert!(
            o.notes_save(
                999999,
                0,
                t::NoteSaveInput {
                    title: "orphan".into(),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn images_cleaned_on_app_and_workspace_deletion() {
        for workspace in [false, true] {
            let f = setup();
            let o = &f.o;
            let n = o
                .notes_save(
                    f.app_id,
                    0,
                    t::NoteSaveInput {
                        title: "image".into(),
                        image_data: Some(note_image()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let app = o.apps_get(f.app_id).unwrap();
            if workspace {
                o.workspaces_delete(app.workspace_id).unwrap();
            } else {
                o.apps_delete(f.app_id).unwrap();
            }
            require_removed(&n.image_path);
            let count: i64 = o
                .db
                .with_conn(|c| Ok(c.query_row("SELECT count(*) FROM notes", [], |r| r.get(0))?))
                .unwrap();
            assert_eq!(count, 0);
        }
    }
}
