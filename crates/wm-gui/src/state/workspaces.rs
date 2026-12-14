//! `WorkspaceStore`: the workspace list, its load state and the logo images.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use gpui::{Context, Image, ImageFormat};
use wm_api::types::Workspace;

use crate::api::Api;

/// Moves the item at `from` to index `to` (dnd-kit's `arrayMove`).
pub fn array_move<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from >= list.len() || to >= list.len() || from == to {
        return;
    }
    let item = list.remove(from);
    list.insert(to, item);
}

/// Pinned workspaces first; each group keeps the daemon's saved order. This is
/// the one ordering rule: never sort by name.
pub fn pinned_first(list: &[Workspace]) -> Vec<Workspace> {
    list.iter()
        .filter(|w| w.pinned)
        .chain(list.iter().filter(|w| !w.pinned))
        .cloned()
        .collect()
}

/// Decodes a `data:image/...;base64,...` URL (what `workspaces.logo` returns).
pub fn parse_data_url(url: &str) -> Option<(ImageFormat, Vec<u8>)> {
    let rest = url.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    let format = match meta.trim_end_matches(";base64") {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/svg+xml" => ImageFormat::Svg,
        _ => return None,
    };
    let bytes = B64.decode(data.trim()).ok()?;
    Some((format, bytes))
}

/// The cache key of a workspace's current logo, or `None` without one. A new
/// upload gets a new file name, so id plus `logo_path` identifies an image.
pub fn logo_key(ws: &Workspace) -> Option<String> {
    if ws.logo_path.is_empty() {
        None
    } else {
        Some(format!("{}:{}", ws.id, ws.logo_path))
    }
}

enum LogoState {
    Loading,
    Ready(Arc<Image>),
    /// Unreadable: show the folder icon.
    Failed,
}

pub struct WorkspaceStore {
    api: Api,
    /// The daemon's order (`sort_order`); use [`ordered`](Self::ordered) for display.
    pub workspaces: Vec<Workspace>,
    /// True until the first load finishes (`loading` in `App.tsx`).
    pub loading: bool,
    /// Set when the first load failed (`serverError`).
    pub server_error: Option<String>,
    /// A retry is running (`connecting`).
    pub connecting: bool,
    /// Whether the link to the daemon is up.
    pub connected: bool,
    logos: HashMap<String, LogoState>,
}

impl WorkspaceStore {
    pub fn new(api: Api) -> Self {
        Self {
            api,
            workspaces: Vec::new(),
            loading: true,
            server_error: None,
            connecting: false,
            connected: false,
            logos: HashMap::new(),
        }
    }

    /// Pinned first, then the saved order.
    pub fn ordered(&self) -> Vec<Workspace> {
        pinned_first(&self.workspaces)
    }

    pub fn get(&self, id: i64) -> Option<&Workspace> {
        self.workspaces.iter().find(|w| w.id == id)
    }

    pub fn ids(&self) -> Vec<i64> {
        self.workspaces.iter().map(|w| w.id).collect()
    }

    pub fn set_all(&mut self, list: Vec<Workspace>, cx: &mut Context<Self>) {
        if self.workspaces == list {
            return;
        }
        self.workspaces = list;
        cx.notify();
    }

    /// Adds or replaces a workspace (after a save).
    pub fn upsert(&mut self, ws: Workspace, cx: &mut Context<Self>) {
        match self.workspaces.iter_mut().find(|w| w.id == ws.id) {
            Some(slot) => *slot = ws,
            None => self.workspaces.push(ws),
        }
        cx.notify();
    }

    pub fn remove(&mut self, id: i64, cx: &mut Context<Self>) {
        self.workspaces.retain(|w| w.id != id);
        cx.notify();
    }

    /// Applies a drag-and-drop order at once (`handleReorderWorkspaces`):
    /// workspaces not named keep their place after the named ones.
    pub fn apply_order(&mut self, ids: &[i64], cx: &mut Context<Self>) {
        let mut next: Vec<Workspace> = ids.iter().filter_map(|id| self.get(*id).cloned()).collect();
        for w in &self.workspaces {
            if !ids.contains(&w.id) {
                next.push(w.clone());
            }
        }
        self.workspaces = next;
        cx.notify();
    }

    /// Flips the pin locally before the call returns (`handleSetPinned`).
    pub fn set_pinned_local(&mut self, id: i64, pinned: bool, cx: &mut Context<Self>) {
        if let Some(w) = self.workspaces.iter_mut().find(|w| w.id == id) {
            w.pinned = pinned;
            cx.notify();
        }
    }

    /// The workspace's logo, if loaded; starts loading it when not. A
    /// workspace without a logo, or one that cannot be read, is `None` (the
    /// folder icon is shown).
    pub fn logo(&mut self, ws: &Workspace, cx: &mut Context<Self>) -> Option<Arc<Image>> {
        let key = logo_key(ws)?;
        match self.logos.get(&key) {
            Some(LogoState::Ready(img)) => return Some(img.clone()),
            Some(LogoState::Loading | LogoState::Failed) => return None,
            None => {}
        }
        self.logos.insert(key.clone(), LogoState::Loading);
        let api = self.api.clone();
        let id = ws.id;
        cx.spawn(async move |this, cx| {
            let src = api.workspaces().logo(id).await.unwrap_or_default();
            let state = match parse_data_url(&src) {
                Some((format, bytes)) => {
                    LogoState::Ready(Arc::new(Image::from_bytes(format, bytes)))
                }
                None => LogoState::Failed,
            };
            let _ = this.update(cx, |s, cx| {
                s.logos.insert(key, state);
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Drops cached logos that no workspace uses any more.
    pub fn prune_logos(&mut self) {
        let live: Vec<String> = self.workspaces.iter().filter_map(logo_key).collect();
        self.logos.retain(|k, _| live.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws(id: i64, pinned: bool) -> Workspace {
        Workspace {
            id,
            pinned,
            name: format!("w{id}"),
            ..Default::default()
        }
    }

    #[test]
    fn array_move_matches_dnd_kit() {
        let mut v = vec![1, 2, 3, 4];
        array_move(&mut v, 0, 2);
        assert_eq!(v, [2, 3, 1, 4]);
        array_move(&mut v, 3, 0);
        assert_eq!(v, [4, 2, 3, 1]);
        array_move(&mut v, 1, 1);
        array_move(&mut v, 9, 0);
        array_move(&mut v, 0, 9);
        assert_eq!(v, [4, 2, 3, 1]);
    }

    #[test]
    fn pinned_first_keeps_saved_order_and_ignores_names() {
        let mut list = vec![ws(1, false), ws(2, true), ws(3, false), ws(4, true)];
        list[0].name = "aaa".into();
        list[3].name = "zzz".into();
        let ids: Vec<i64> = pinned_first(&list).iter().map(|w| w.id).collect();
        assert_eq!(ids, [2, 4, 1, 3]);
    }

    #[test]
    fn data_urls() {
        let png = "data:image/png;base64,iVBORw0KGgo=";
        let (fmt, bytes) = parse_data_url(png).unwrap();
        assert_eq!(fmt, ImageFormat::Png);
        assert_eq!(bytes, [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        assert!(parse_data_url("").is_none());
        assert!(parse_data_url("data:text/plain;base64,AAAA").is_none());
        assert!(parse_data_url("data:image/png,AAAA").is_none());
        assert!(parse_data_url("data:image/gif;base64,!!!").is_none());
    }

    #[test]
    fn logo_keys_change_with_the_file() {
        let mut w = ws(3, false);
        assert_eq!(logo_key(&w), None);
        w.logo_path = "C:\\x\\logo-a.png".into();
        let a = logo_key(&w).unwrap();
        w.logo_path = "C:\\x\\logo-b.png".into();
        assert_ne!(logo_key(&w).unwrap(), a);
    }
}
