//! Workspace logos (port of `logos.go`): files in `<data dir>/logos`;
//! `workspaces.icon` holds only the daemon-generated file name (`logo-*.png`),
//! like `notes.image`.
//!
//! Go read the data folder from a global; here every function takes it, so
//! tests and several data folders in one process stay independent.

use crate::error::{Error, Result};
use base64::Engine;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use rusqlite::Connection;
use std::path::{Component, Path, PathBuf};
use wm_api::errf;

/// Caps a workspace logo file. The GUI scales an upload down to a small square
/// first, so this is far above what it sends.
pub const MAX_LOGO: usize = 1024 * 1024;

const LOGO_PREFIX: &str = "logo-";

/// Go's `base64.StdEncoding`: padded, lenient about trailing bits.
const STD: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::RequireCanonical),
);

/// Joins and normalises separators like Go's `filepath.Join` (which cleans).
fn clean_join(base: &Path, name: &str) -> PathBuf {
    base.join(name).components().collect()
}

/// The folder that holds the workspace logos, next to the database.
pub fn logo_dir(data_dir: &Path) -> PathBuf {
    clean_join(data_dir, "logos")
}

/// Whether `name` is a file name the daemon generated, never a caller-supplied
/// path.
pub fn is_logo_name(name: &str) -> bool {
    if name.is_empty() || !name.starts_with(LOGO_PREFIX) {
        return false;
    }
    // filepath.Base(name) == name: a single, non-special path component.
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(c)) if c == name) && comps.next().is_none()
}

/// The full path of a stored logo, or "" for none.
pub fn logo_path(data_dir: &Path, name: Option<&str>) -> String {
    match name {
        Some(n) if is_logo_name(n) => clean_join(&logo_dir(data_dir), n)
            .to_string_lossy()
            .into_owned(),
        _ => String::new(),
    }
}

/// Accepts base64 image bytes, bare or as a data URL.
pub fn decode_logo_data(encoded: &str) -> Result<Vec<u8>> {
    let mut encoded = encoded;
    if encoded.starts_with("data:") {
        let Some(i) = encoded.find(";base64,") else {
            return Err(errf!(Invalid, "logo must be base64 image data").into());
        };
        encoded = &encoded[i + ";base64,".len()..];
    }
    if encoded.len() > MAX_LOGO.div_ceil(3) * 4 {
        return Err(errf!(Invalid, "logo must be {} KB or smaller", MAX_LOGO / 1024).into());
    }
    // Go's decoder ignores carriage returns and newlines.
    let cleaned: String = encoded
        .chars()
        .filter(|c| *c != '\r' && *c != '\n')
        .collect();
    match STD.decode(cleaned.as_bytes()) {
        Ok(d) if !d.is_empty() && d.len() <= MAX_LOGO => Ok(d),
        _ => Err(errf!(
            Invalid,
            "invalid base64 logo (maximum {} KB)",
            MAX_LOGO / 1024
        )
        .into()),
    }
}

/// Checks that `data` is a PNG, JPEG or GIF image and writes it to a new file
/// in the logo folder, returning the file name to keep in `workspaces.icon`.
pub fn store_logo(data_dir: &Path, data: &[u8]) -> Result<String> {
    use image::ImageFormat;
    let bad = || Error::from(errf!(Invalid, "logo must be a PNG, JPEG or GIF image"));
    let format = image::guess_format(data).map_err(|_| bad())?;
    let ext = match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
        ImageFormat::Gif => "gif",
        _ => return Err(bad()),
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    reader.no_limits();
    let (w, h) = reader.into_dimensions().map_err(|_| bad())?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 16_000_000 {
        return Err(bad());
    }
    image::load_from_memory_with_format(data, format)
        .map_err(|e| Error::from(errf!(Invalid, "invalid logo image: {e}")))?;

    let dir = logo_dir(data_dir);
    crate::schema::create_private_dir(&dir)?;
    let mut file = tempfile::Builder::new()
        .prefix(LOGO_PREFIX)
        .suffix(&format!(".{ext}"))
        .tempfile_in(&dir)?;
    let name = file
        .path()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    {
        use std::io::Write;
        if let Err(e) = file.write_all(data) {
            drop(file); // removes the partial file
            return Err(e.into());
        }
    }
    file.keep().map_err(|e| e.error)?;
    Ok(name)
}

/// Deletes a stored logo file; a missing one is not an error.
pub fn remove_logo(data_dir: &Path, name: &str) -> Result<()> {
    if name.is_empty() {
        return Ok(());
    }
    if !is_logo_name(name) {
        return Err(Error::msg("invalid managed logo name"));
    }
    match std::fs::remove_file(clean_join(&logo_dir(data_dir), name)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// A stored logo as a data URL, or "" for none.
pub fn read_logo_data_url(data_dir: &Path, name: Option<&str>) -> Result<String> {
    let path = logo_path(data_dir, name);
    if path.is_empty() {
        return Ok(String::new());
    }
    let data = std::fs::read(&path)?;
    let ext = Path::new(&path)
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(format!(
        "data:image/{ext};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(data)
    ))
}

/// Upgrades `workspaces.icon` values written before logos were files: a base64
/// data URL is written to the logo folder and replaced by its file name;
/// anything else that is not a stored logo's name is cleared.
pub fn move_workspace_logos_to_files(conn: &Connection, data_dir: &Path) -> Result<()> {
    let todo: Vec<(i64, String)> = {
        let mut st = conn.prepare("SELECT id, icon FROM workspaces WHERE icon IS NOT NULL")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, icon) = row?;
            if !is_logo_name(&icon) {
                out.push((id, icon));
            }
        }
        out
    };
    for (id, icon) in todo {
        let mut next: Option<String> = None;
        if icon.starts_with("data:image/")
            && let Ok(data) = decode_logo_data(&icon)
            && let Ok(name) = store_logo(data_dir, &data)
        {
            next = Some(name);
        }
        if let Err(e) = conn.execute("UPDATE workspaces SET icon = ? WHERE id = ?", (&next, id)) {
            if let Some(n) = &next {
                let _ = remove_logo(data_dir, n);
            }
            return Err(e.into());
        }
    }
    Ok(())
}
