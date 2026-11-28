use super::{EnvVarOption, null_default};
use serde::{Deserialize, Serialize};

/// A config set a workspace owns. App config sets link to one and take chosen
/// variables from it as read-only, live copies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedSet {
    pub id: i64,
    pub workspace_id: i64,
    pub name: String,
    pub created_at: String,
    pub updated_at: String,
}

/// One app config set that uses a shared variable.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedUsage {
    pub app_id: i64,
    pub app_name: String,
    pub config_set_id: i64,
    pub config_set_name: String,
}

/// A variable of a shared set: the same value, hidden flag and options as an
/// app's `EnvVar`, plus the app config sets that use it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedEnvVar {
    pub id: i64,
    pub set_id: i64,
    pub key: String,
    pub value: String,
    pub private: bool,
    #[serde(deserialize_with = "null_default")]
    pub options: Vec<EnvVarOption>,
    pub selected: String,
    #[serde(deserialize_with = "null_default")]
    pub used_by: Vec<SharedUsage>,
    pub created_at: String,
    pub updated_at: String,
}

/// A shared set with its variables.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedSetDetail {
    #[serde(flatten)]
    pub set: SharedSet,
    #[serde(deserialize_with = "null_default")]
    pub vars: Vec<SharedEnvVar>,
}

/// Links an app config set to a shared set; it takes all of the set's
/// variables, including ones added later. `replace` lets a shared variable
/// overwrite an own variable with the same key; without it such a clash is a
/// conflict.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SharedLinkInput {
    pub shared_set_id: i64,
    pub replace: bool,
}
