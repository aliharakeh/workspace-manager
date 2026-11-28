//! Pushed events (port of `shared/api/events.go`).

use serde::{Deserialize, Deserializer, Serialize};

pub const EVENT_RUNNER: &str = "runnerEvent";
pub const EVENT_BLUEPRINT: &str = "blueprintEvent";
pub const EVENT_DATA_CHANGED: &str = "dataChanged";

/// A pushed notification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "appId", default, skip_serializing_if = "is_zero")]
    pub app: i64,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// Deserializes `null` as an empty vector (Go encodes nil slices as null).
pub fn null_vec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// Payload of `dataChanged`: the entity a write touched and the app ids
/// (workspace ids for a workspace) involved; empty means reload the entity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DataChanged {
    pub entity: String,
    #[serde(default, deserialize_with = "null_vec")]
    pub ids: Vec<i64>,
}

/// Filter for pushed events. Empty lists match everything.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SubscribeInput {
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_vec"
    )]
    pub types: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "null_vec"
    )]
    pub apps: Vec<i64>,
}

impl SubscribeInput {
    pub fn matches(&self, ev: &Event) -> bool {
        if !self.types.is_empty() && !self.types.contains(&ev.kind) {
            return false;
        }
        if !self.apps.is_empty() && ev.app != 0 && !self.apps.contains(&ev.app) {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter() {
        let ev = Event {
            kind: EVENT_RUNNER.into(),
            app: 3,
            data: serde_json::Value::Null,
        };
        assert!(SubscribeInput::default().matches(&ev));
        let by_type = SubscribeInput {
            types: vec![EVENT_DATA_CHANGED.into()],
            apps: vec![],
        };
        assert!(!by_type.matches(&ev));
        let by_app = SubscribeInput {
            types: vec![],
            apps: vec![4],
        };
        assert!(!by_app.matches(&ev));
        let global = Event { app: 0, ..ev };
        assert!(by_app.matches(&global));
    }

    #[test]
    fn data_changed_null_ids() {
        let d: DataChanged = serde_json::from_str(r#"{"entity":"app","ids":null}"#).unwrap();
        assert!(d.ids.is_empty());
    }
}
