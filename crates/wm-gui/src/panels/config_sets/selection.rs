//! Which parts of a config set a copy takes (`config-sets/copy-selection.ts`,
//! and the selection rules of `category-picker.tsx`). Pure logic.

use serde_json::{Value, json};
use wm_api::types::CopyParts;

/// One category of the picker: everything, or a list of ids.
#[derive(Debug, Clone, PartialEq)]
pub struct CategorySel {
    pub all: bool,
    pub items: Vec<String>,
}

impl CategorySel {
    /// A new selection takes everything.
    pub fn everything() -> Self {
        Self {
            all: true,
            items: vec![],
        }
    }

    /// `allChecked` of the picker: the "Select all" box.
    pub fn all_checked(&self, count: usize) -> bool {
        count > 0 && (self.all || self.items.len() == count)
    }

    /// Clicking "Select all": all checked clears, otherwise takes all.
    pub fn toggle_all(&mut self, count: usize) {
        *self = if self.all_checked(count) {
            Self {
                all: false,
                items: vec![],
            }
        } else {
            Self::everything()
        };
    }

    pub fn has(&self, id: &str) -> bool {
        self.items.iter().any(|i| i == id)
    }

    /// Checking or unchecking one item; checking the last unchecked one
    /// turns into "all".
    pub fn set_item(&mut self, id: &str, checked: bool, count: usize) {
        let mut items = self.items.clone();
        if checked {
            if !items.iter().any(|i| i == id) {
                items.push(id.to_string());
            }
        } else {
            items.retain(|i| i != id);
        }
        *self = if items.len() == count {
            Self::everything()
        } else {
            Self { all: false, items }
        };
    }

    /// "All 3", "1 of 3" (the hint next to "Select all").
    pub fn summary(&self, count: usize) -> String {
        if count == 0 {
            "(none)".into()
        } else if self.all {
            format!("All {count}")
        } else {
            format!("{} of {count}", self.items.len())
        }
    }

    fn to_part(&self) -> Value {
        if self.all {
            json!(true)
        } else if !self.items.is_empty() {
            json!(self.items)
        } else {
            json!(false)
        }
    }
}

/// `CopySel`: one category each for env vars, templates and run configurations.
#[derive(Debug, Clone, PartialEq)]
pub struct CopySel {
    pub env: CategorySel,
    pub templates: CategorySel,
    pub run_configs: CategorySel,
}

impl Default for CopySel {
    fn default() -> Self {
        Self {
            env: CategorySel::everything(),
            templates: CategorySel::everything(),
            run_configs: CategorySel::everything(),
        }
    }
}

/// `selToParts`. The legacy per-kind selectors are always off.
pub fn sel_to_parts(sel: &CopySel) -> CopyParts {
    CopyParts {
        env: Some(sel.env.to_part()),
        templates: Some(sel.templates.to_part()),
        dev: Some(json!(false)),
        prod: Some(json!(false)),
        build: Some(json!(false)),
        setup: Some(json!(false)),
        run_configs: Some(sel.run_configs.to_part()),
    }
}

fn part_enabled(part: &Option<Value>) -> bool {
    match part {
        None => true,
        Some(Value::Bool(b)) => *b,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => false,
    }
}

/// `partsEnabled`: does the copy take anything at all.
pub fn parts_enabled(parts: &CopyParts) -> bool {
    part_enabled(&parts.env) || part_enabled(&parts.templates) || part_enabled(&parts.run_configs)
}

/// Parts for the compare dialog's "Replace" buttons: everything off except one.
pub fn only_parts(f: impl FnOnce(&mut CopyParts)) -> CopyParts {
    let off = Some(json!(false));
    let mut parts = CopyParts {
        env: off.clone(),
        templates: off.clone(),
        dev: off.clone(),
        prod: off.clone(),
        build: off.clone(),
        setup: off.clone(),
        run_configs: off,
    };
    f(&mut parts);
    parts
}

/// An item of a category list: id, shown title and a hint (tooltip).
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryItem {
    pub id: String,
    pub title: String,
    pub sub: Option<String>,
}

/// The search of the picker: title or hint contains the query (trimmed,
/// case-insensitive).
pub fn filter_items<'a>(items: &'a [CategoryItem], query: &str) -> Vec<&'a CategoryItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    items
        .iter()
        .filter(|i| {
            i.title.to_lowercase().contains(&q)
                || i.sub.as_deref().unwrap_or("").to_lowercase().contains(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_copies_everything() {
        let parts = sel_to_parts(&CopySel::default());
        assert_eq!(parts.env, Some(json!(true)));
        assert_eq!(parts.run_configs, Some(json!(true)));
        assert_eq!(parts.dev, Some(json!(false)));
        assert!(parts_enabled(&parts));
    }

    #[test]
    fn item_lists_and_empty_selections() {
        let sel = CopySel {
            env: CategorySel {
                all: false,
                items: vec!["A".into(), "B".into()],
            },
            templates: CategorySel {
                all: false,
                items: vec![],
            },
            ..Default::default()
        };
        let parts = sel_to_parts(&sel);
        assert_eq!(parts.env, Some(json!(["A", "B"])));
        assert_eq!(parts.templates, Some(json!(false)));
    }

    #[test]
    fn nothing_selected_is_not_enabled() {
        let none = CategorySel {
            all: false,
            items: vec![],
        };
        let sel = CopySel {
            env: none.clone(),
            templates: none.clone(),
            run_configs: none,
        };
        assert!(!parts_enabled(&sel_to_parts(&sel)));
        // An absent part counts as on (undefined in React).
        assert!(parts_enabled(&CopyParts::default()));
    }

    #[test]
    fn checking_every_item_becomes_all() {
        let mut c = CategorySel {
            all: false,
            items: vec![],
        };
        c.set_item("a", true, 2);
        assert_eq!(c.items, vec!["a"]);
        assert!(!c.all_checked(2));
        c.set_item("b", true, 2);
        assert!(c.all);
        assert!(c.items.is_empty());
        // Unchecking from "all" is handled by the picker as an item list; here
        // the select-all toggle clears it.
        c.toggle_all(2);
        assert!(!c.all && c.items.is_empty());
        c.toggle_all(2);
        assert!(c.all);
    }

    #[test]
    fn summary_text() {
        assert_eq!(CategorySel::everything().summary(0), "(none)");
        assert_eq!(CategorySel::everything().summary(3), "All 3");
        let c = CategorySel {
            all: false,
            items: vec!["x".into()],
        };
        assert_eq!(c.summary(3), "1 of 3");
    }

    #[test]
    fn filter_matches_title_or_hint() {
        let items = vec![
            CategoryItem {
                id: "PORT".into(),
                title: "PORT".into(),
                sub: Some("3000".into()),
            },
            CategoryItem {
                id: "HOST".into(),
                title: "HOST".into(),
                sub: None,
            },
        ];
        assert_eq!(filter_items(&items, "  ").len(), 2);
        assert_eq!(filter_items(&items, "port").len(), 1);
        assert_eq!(filter_items(&items, "3000").len(), 1);
        assert_eq!(filter_items(&items, "zzz").len(), 0);
    }

    #[test]
    fn only_parts_turns_the_rest_off() {
        let p = only_parts(|p| p.env = Some(json!(true)));
        assert_eq!(p.env, Some(json!(true)));
        assert_eq!(p.templates, Some(json!(false)));
        assert_eq!(p.run_configs, Some(json!(false)));
    }
}
