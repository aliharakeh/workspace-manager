//! Pure decisions of the Env panel: ordering, filtering, what a row sends,
//! the options draft and its validation, import toast texts. No GPUI here, so
//! all of it is unit tested.

use std::cmp::Ordering;

use wm_api::types::{EnvVar, EnvVarOption, EnvVarUpdateInput, ImportEnvResult};

use crate::state::Level;

/// `a.key.localeCompare(b.key)`: case-insensitive first, lowercase before
/// uppercase on a tie.
pub fn compare_keys(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| b.cmp(a))
}

pub fn sort_vars(vars: &mut [EnvVar]) {
    vars.sort_by(|a, b| compare_keys(&a.key, &b.key));
}

/// Inserts or replaces `updated` (by id) and keeps the list sorted by key.
pub fn upsert_var(vars: &mut Vec<EnvVar>, updated: EnvVar) {
    match vars.iter_mut().find(|v| v.id == updated.id) {
        Some(slot) => *slot = updated,
        None => vars.push(updated),
    }
    sort_vars(vars);
}

/// Splits into (the app's own variables, rows mirroring a shared variable).
pub fn split_shared(vars: &[EnvVar]) -> (Vec<EnvVar>, Vec<EnvVar>) {
    let (shared, own): (Vec<_>, Vec<_>) = vars
        .iter()
        .cloned()
        .partition(|v| v.shared_var_id.is_some());
    (own, shared)
}

/// The search of the panel: key, value or any option label/value.
pub fn matches_query(v: &EnvVar, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty()
        || v.key.to_lowercase().contains(&q)
        || v.value.to_lowercase().contains(&q)
        || v.options
            .iter()
            .any(|o| o.label.to_lowercase().contains(&q) || o.value.to_lowercase().contains(&q))
}

pub fn filter_vars(vars: &[EnvVar], query: &str) -> Vec<EnvVar> {
    vars.iter()
        .filter(|v| matches_query(v, query))
        .cloned()
        .collect()
}

/// A variable with options is a choice: its value is picked, not typed.
pub fn is_choice(item: &EnvVar) -> bool {
    !item.options.is_empty()
}

/// Whether a row has unsaved edits.
pub fn row_dirty(item: &EnvVar, key: &str, value: &str) -> bool {
    key.trim() != item.key || (!is_choice(item) && value != item.value)
}

/// The body of a row's Save: a choice only renames, a plain value sends both.
pub fn save_body(item: &EnvVar, key: &str, value: &str) -> EnvVarUpdateInput {
    let key = Some(key.trim().to_string());
    if is_choice(item) {
        EnvVarUpdateInput {
            key,
            ..Default::default()
        }
    } else {
        EnvVarUpdateInput {
            key,
            value: Some(value.to_string()),
            ..Default::default()
        }
    }
}

/// Whether the row's inputs must be reset from the refetched item
/// (`useEffect` on `[item.id, item.key, item.value]`): only when what the
/// daemon holds changed, so unsaved edits survive an unrelated reload.
pub fn needs_reset(old: &EnvVar, new: &EnvVar) -> bool {
    old.id != new.id || old.key != new.key || old.value != new.value
}

/// "3 of 10" / the empty-list texts.
pub fn count_label(shown: usize, total: usize) -> String {
    format!("{shown} of {total}")
}

pub fn no_match_text(own_empty: bool, query: &str, what: &str) -> String {
    if own_empty {
        match what {
            "shared" => "No shared variables taken yet.".into(),
            _ => "No app variables.".into(),
        }
    } else if what == "shared" {
        format!("No shared variables match “{}”.", query.trim())
    } else {
        format!("No env vars match “{}”.", query.trim())
    }
}

pub fn unlink_description(count: usize, set_name: &str) -> String {
    format!(
        "{count} variable{} from “{set_name}” stop following the workspace. Keep them as this config set's own variables, or delete them.",
        if count == 1 { "" } else { "s" }
    )
}

/// The toasts after an import (`handleImport`). A cancelled pick has none.
pub fn import_messages(res: &ImportEnvResult) -> Vec<(Level, String)> {
    if res.cancelled {
        return vec![];
    }
    let path = if res.path.is_empty() {
        "file"
    } else {
        res.path.as_str()
    };
    let mut out = vec![(
        Level::Success,
        format!("Imported {} variable(s) from {path}", res.imported),
    )];
    match &res.template {
        Some(t) => out.push((
            Level::Success,
            format!(
                "Template {} for {} with {{{{KEY}}}} placeholders",
                if t.created { "added" } else { "updated" },
                t.file_path
            ),
        )),
        None => out.push((
            Level::Warning,
            "Template was not created for the imported file".into(),
        )),
    }
    out
}

// ------------------------------------------------------------------ options

/// One editable option row of the options dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    /// Stable id for the row's inputs (labels can be edited).
    pub key: usize,
    pub label: String,
    pub value: String,
}

/// The dialog's starting point: a plain variable becomes a choice whose first
/// option is its current value.
pub fn seed(item: &EnvVar) -> (Vec<Draft>, usize) {
    if item.options.is_empty() {
        return (
            vec![Draft {
                key: 0,
                label: "default".into(),
                value: item.value.clone(),
            }],
            0,
        );
    }
    let rows = item
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| Draft {
            key: i,
            label: o.label.clone(),
            value: o.value.clone(),
        })
        .collect();
    let selected = item
        .options
        .iter()
        .position(|o| o.label == item.selected)
        .unwrap_or(0);
    (rows, selected)
}

/// The selected index after removing row `index` (`remove` in the dialog).
pub fn selected_after_remove(selected: usize, index: usize) -> usize {
    if index < selected {
        selected - 1
    } else if selected == index {
        0
    } else {
        selected
    }
}

/// Validates the drafts and returns the options and the selected label, or the
/// toast to show.
pub fn validate_options(
    rows: &[(String, String)],
    selected: usize,
) -> Result<(Vec<EnvVarOption>, String), &'static str> {
    let options: Vec<EnvVarOption> = rows
        .iter()
        .map(|(l, v)| EnvVarOption {
            label: l.trim().to_string(),
            value: v.clone(),
        })
        .collect();
    if options.is_empty() {
        return Err("Add at least one option");
    }
    if options.iter().any(|o| o.label.is_empty()) {
        return Err("Every option needs a label");
    }
    let mut labels: Vec<&str> = options.iter().map(|o| o.label.as_str()).collect();
    labels.sort_unstable();
    labels.dedup();
    if labels.len() != options.len() {
        return Err("Option labels must be different");
    }
    let label = options[selected.min(options.len() - 1)].label.clone();
    Ok((options, label))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wm_api::types::ImportTemplateResult;

    fn var(id: i64, key: &str, value: &str) -> EnvVar {
        EnvVar {
            id,
            key: key.into(),
            value: value.into(),
            ..Default::default()
        }
    }

    fn choice(id: i64, key: &str, selected: &str, opts: &[(&str, &str)]) -> EnvVar {
        EnvVar {
            options: opts
                .iter()
                .map(|(l, v)| EnvVarOption {
                    label: l.to_string(),
                    value: v.to_string(),
                })
                .collect(),
            selected: selected.into(),
            ..var(id, key, "")
        }
    }

    #[test]
    fn keys_sort_like_locale_compare() {
        let mut v = vec![
            var(1, "b", ""),
            var(2, "A", ""),
            var(3, "a", ""),
            var(4, "C", ""),
        ];
        sort_vars(&mut v);
        let keys: Vec<_> = v.iter().map(|v| v.key.as_str()).collect();
        assert_eq!(keys, ["a", "A", "b", "C"]);
    }

    #[test]
    fn upsert_replaces_or_adds_and_sorts() {
        let mut v = vec![var(1, "B", "1"), var(2, "C", "2")];
        upsert_var(&mut v, var(1, "Z", "9"));
        upsert_var(&mut v, var(3, "A", "3"));
        let keys: Vec<_> = v.iter().map(|v| v.key.as_str()).collect();
        assert_eq!(keys, ["A", "C", "Z"]);
        assert_eq!(v[2].value, "9");
    }

    #[test]
    fn shared_rows_are_split_off() {
        let mut s = var(2, "S", "");
        s.shared_var_id = Some(7);
        let (own, shared) = split_shared(&[var(1, "A", ""), s]);
        assert_eq!(own.len(), 1);
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].key, "S");
    }

    #[test]
    fn search_covers_key_value_and_options() {
        let c = choice(
            1,
            "MODE",
            "dev",
            &[("dev", "http://localhost"), ("prod", "https://x")],
        );
        assert!(matches_query(&c, ""));
        assert!(matches_query(&c, "  mode "));
        assert!(matches_query(&c, "PROD"));
        assert!(matches_query(&c, "localhost"));
        assert!(!matches_query(&c, "staging"));
        assert!(matches_query(&var(1, "A", "Hello"), "hell"));
        assert_eq!(
            filter_vars(&[var(1, "A", "x"), var(2, "B", "y")], "b").len(),
            1
        );
    }

    #[test]
    fn dirty_and_save_body_follow_the_choice_rule() {
        let plain = var(1, "KEY", "v");
        assert!(!row_dirty(&plain, "KEY", "v"));
        assert!(!row_dirty(&plain, " KEY ", "v"));
        assert!(row_dirty(&plain, "KEY", "w"));
        assert!(row_dirty(&plain, "KEY2", "v"));
        let b = save_body(&plain, " K ", "w");
        assert_eq!(b.key.as_deref(), Some("K"));
        assert_eq!(b.value.as_deref(), Some("w"));

        let c = choice(2, "KEY", "a", &[("a", "1")]);
        // A choice's value is edited in the dialog, never in the row.
        assert!(!row_dirty(&c, "KEY", "typed"));
        assert!(row_dirty(&c, "OTHER", ""));
        let b = save_body(&c, "OTHER", "typed");
        assert_eq!(b.key.as_deref(), Some("OTHER"));
        assert!(b.value.is_none());
    }

    #[test]
    fn a_reload_keeps_edits_unless_the_daemon_value_changed() {
        let a = var(1, "K", "v");
        assert!(!needs_reset(&a, &a.clone()));
        assert!(needs_reset(&a, &var(1, "K", "other")));
        assert!(needs_reset(&a, &var(1, "K2", "v")));
        // Private or options changes do not clobber the typed text.
        let mut p = a.clone();
        p.private = true;
        assert!(!needs_reset(&a, &p));
    }

    #[test]
    fn seed_of_a_plain_variable_is_one_default_option() {
        let (rows, sel) = seed(&var(1, "K", "val"));
        assert_eq!(sel, 0);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].label.as_str(), rows[0].value.as_str()),
            ("default", "val")
        );
    }

    #[test]
    fn seed_selects_the_current_label() {
        let c = choice(1, "K", "b", &[("a", "1"), ("b", "2")]);
        let (rows, sel) = seed(&c);
        assert_eq!(rows.len(), 2);
        assert_eq!(sel, 1);
        let gone = choice(1, "K", "zzz", &[("a", "1")]);
        assert_eq!(seed(&gone).1, 0);
    }

    #[test]
    fn removing_a_row_moves_the_selection() {
        assert_eq!(selected_after_remove(2, 0), 1);
        assert_eq!(selected_after_remove(1, 1), 0);
        assert_eq!(selected_after_remove(0, 2), 0);
        assert_eq!(selected_after_remove(1, 2), 1);
    }

    fn rows(r: &[(&str, &str)]) -> Vec<(String, String)> {
        r.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn option_validation_messages() {
        assert_eq!(validate_options(&[], 0), Err("Add at least one option"));
        assert_eq!(
            validate_options(&rows(&[("a", "1"), ("  ", "2")]), 0),
            Err("Every option needs a label")
        );
        assert_eq!(
            validate_options(&rows(&[("a", "1"), (" a ", "2")]), 0),
            Err("Option labels must be different")
        );
    }

    #[test]
    fn valid_options_are_trimmed_and_select_by_label() {
        let (opts, sel) = validate_options(&rows(&[(" a ", " 1"), ("b", "2")]), 1).unwrap();
        assert_eq!(opts[0].label, "a");
        assert_eq!(opts[0].value, " 1");
        assert_eq!(sel, "b");
        // A selection past the end clamps to the last row.
        let (_, sel) = validate_options(&rows(&[("a", "1")]), 5).unwrap();
        assert_eq!(sel, "a");
    }

    #[test]
    fn import_toasts() {
        assert!(
            import_messages(&ImportEnvResult {
                cancelled: true,
                ..Default::default()
            })
            .is_empty()
        );
        let mut r = ImportEnvResult {
            path: "C:\\x\\.env".into(),
            imported: 3,
            ..Default::default()
        };
        let m = import_messages(&r);
        assert_eq!(m[0].1, "Imported 3 variable(s) from C:\\x\\.env");
        assert_eq!(
            m[1],
            (
                Level::Warning,
                "Template was not created for the imported file".into()
            )
        );
        r.template = Some(ImportTemplateResult {
            created: true,
            file_path: ".env".into(),
            ..Default::default()
        });
        assert_eq!(
            import_messages(&r)[1].1,
            "Template added for .env with {{KEY}} placeholders"
        );
    }

    #[test]
    fn texts() {
        assert_eq!(count_label(2, 5), "2 of 5");
        assert_eq!(no_match_text(true, "", "own"), "No app variables.");
        assert_eq!(no_match_text(false, " q ", "own"), "No env vars match “q”.");
        assert_eq!(
            no_match_text(true, "", "shared"),
            "No shared variables taken yet."
        );
        assert_eq!(
            no_match_text(false, "q", "shared"),
            "No shared variables match “q”."
        );
        assert!(unlink_description(1, "S").starts_with("1 variable from “S” stop"));
        assert!(unlink_description(2, "S").starts_with("2 variables"));
    }
}
