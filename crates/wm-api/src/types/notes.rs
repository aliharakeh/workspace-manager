use super::null_default;
use serde::{Deserialize, Serialize};

/// Preserves checklist completion for the GUI and agent clients.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteItem {
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    pub id: i64,
    pub app_id: i64,
    pub title: String,
    pub content: String,
    #[serde(deserialize_with = "null_default")]
    pub items: Vec<NoteItem>,
    pub image_path: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Replaces the title, content and checklist. Omitted `image_data` retains the
/// current image; an empty string removes it; base64 replaces it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteSaveInput {
    pub title: String,
    pub content: String,
    #[serde(deserialize_with = "null_default")]
    pub items: Vec<NoteItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_data: Option<String>,
}
