//! Diffing two config sets (port of `compare.go`).

use std::collections::{HashMap, HashSet};

use wm_api::types as t;
use wm_api::{Error, Result};

use super::Ops;

impl Ops {
    /// Diffs two config sets of the same app (the rule copyFrom has, so a part
    /// can then be copied across). With `redact`, env vars and templates that
    /// either side marks private are compared here but returned as a status
    /// only, never with their values.
    pub fn config_sets_compare(
        &self,
        left_id: i64,
        right_id: i64,
        redact: bool,
    ) -> Result<t::ConfigSetCompare> {
        let (ld, rd) = self
            .db
            .with(|q| {
                let left = q.get_config_set_t(left_id)?;
                let right = q.get_config_set_t(right_id)?;
                if left.app_id != right.app_id {
                    return Ok(Err(()));
                }
                Ok(Ok((
                    q.config_set_detail_t(&left)?,
                    q.config_set_detail_t(&right)?,
                )))
            })?
            .map_err(|()| Error::failed("config sets must belong to the same app"))?;
        Ok(compare_details(&ld, &rd, redact))
    }
}

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

/// The pure diff of two config sets.
pub fn compare_details(
    l: &t::ConfigSetDetail,
    r: &t::ConfigSetDetail,
    redact: bool,
) -> t::ConfigSetCompare {
    let mut out = t::ConfigSetCompare {
        left: l.config_set.clone(),
        right: r.config_set.clone(),
        ..Default::default()
    };

    // Env vars by key, left order first, then right-only keys.
    let r_env: HashMap<&str, &t::EnvVar> = r.env_vars.iter().map(|v| (v.key.as_str(), v)).collect();
    let mut seen: HashSet<&str> = HashSet::new();
    for lv in &l.env_vars {
        seen.insert(&lv.key);
        let mut d = t::ConfigSetEnvDiff {
            key: lv.key.clone(),
            left: s(&lv.value),
            left_shared: lv.shared_var_id.is_some(),
            ..Default::default()
        };
        let mut hidden = lv.private;
        if let Some(rv) = r_env.get(lv.key.as_str()) {
            d.right = s(&rv.value);
            d.right_shared = rv.shared_var_id.is_some();
            hidden = hidden || rv.private;
            d.status = if lv.value == rv.value && lv.private == rv.private {
                t::DIFF_SAME
            } else {
                t::DIFF_DIFFERENT
            }
            .into();
        } else {
            d.status = t::DIFF_ONLY_LEFT.into();
        }
        if redact && hidden {
            d.left = None;
            d.right = None;
            d.redacted = true;
        }
        out.env.push(d);
    }
    for rv in &r.env_vars {
        if seen.contains(rv.key.as_str()) {
            continue;
        }
        let mut d = t::ConfigSetEnvDiff {
            key: rv.key.clone(),
            status: t::DIFF_ONLY_RIGHT.into(),
            right: s(&rv.value),
            right_shared: rv.shared_var_id.is_some(),
            ..Default::default()
        };
        if redact && rv.private {
            d.right = None;
            d.redacted = true;
        }
        out.env.push(d);
    }

    // Templates by file path.
    let r_tpl: HashMap<&str, &t::Template> = r
        .templates
        .iter()
        .map(|x| (x.file_path.as_str(), x))
        .collect();
    let mut seen: HashSet<&str> = HashSet::new();
    for lt in &l.templates {
        seen.insert(&lt.file_path);
        let mut d = t::ConfigSetTemplateDiff {
            file_path: lt.file_path.clone(),
            left: s(&lt.content),
            ..Default::default()
        };
        let mut hidden = lt.private;
        if let Some(rt) = r_tpl.get(lt.file_path.as_str()) {
            d.right = s(&rt.content);
            hidden = hidden || rt.private;
            d.status = if lt.content == rt.content && lt.private == rt.private {
                t::DIFF_SAME
            } else {
                t::DIFF_DIFFERENT
            }
            .into();
        } else {
            d.status = t::DIFF_ONLY_LEFT.into();
        }
        if redact && hidden {
            d.left = None;
            d.right = None;
            d.redacted = true;
        }
        out.templates.push(d);
    }
    for rt in &r.templates {
        if seen.contains(rt.file_path.as_str()) {
            continue;
        }
        let mut d = t::ConfigSetTemplateDiff {
            file_path: rt.file_path.clone(),
            status: t::DIFF_ONLY_RIGHT.into(),
            right: s(&rt.content),
            ..Default::default()
        };
        if redact && rt.private {
            d.right = None;
            d.redacted = true;
        }
        out.templates.push(d);
    }

    for (kind, lc, rc) in [
        (t::KIND_SETUP, &l.setup_config, &r.setup_config),
        (t::KIND_DEV, &l.dev_config, &r.dev_config),
        (t::KIND_BUILD, &l.build_config, &r.build_config),
        (t::KIND_PROD, &l.prod_config, &r.prod_config),
    ] {
        out.commands
            .push(compare_commands(kind, lc.as_ref(), rc.as_ref()));
    }
    if !l.run_configs.is_empty() || !r.run_configs.is_empty() {
        let left: HashMap<&str, &t::RunConfig> =
            l.run_configs.iter().map(|c| (c.kind.as_str(), c)).collect();
        let right: HashMap<&str, &t::RunConfig> =
            r.run_configs.iter().map(|c| (c.kind.as_str(), c)).collect();
        let mut keys: Vec<&str> = l.run_configs.iter().map(|c| c.kind.as_str()).collect();
        for c in &r.run_configs {
            if !left.contains_key(c.kind.as_str()) {
                keys.push(&c.kind);
            }
        }
        out.commands = keys
            .into_iter()
            .map(|k| compare_commands(k, left.get(k).copied(), right.get(k).copied()))
            .collect();
    }
    out
}

fn cmds_of(c: Option<&t::RunConfig>) -> (&[t::RunCommand], &str) {
    match c {
        None => (&[], ""),
        Some(c) => (&c.commands, &c.mode),
    }
}

type Slot = (String, usize);

fn index_commands(cmds: &[t::RunCommand]) -> (HashMap<Slot, &t::RunCommand>, Vec<Slot>) {
    let mut m = HashMap::new();
    let mut order = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for c in cmds {
        let lb = c.label.clone().unwrap_or_default();
        let n = counts.entry(lb.clone()).or_insert(0);
        let slot = (lb, *n);
        *n += 1;
        m.insert(slot.clone(), c);
        order.push(slot);
    }
    (m, order)
}

/// Matches commands by label (n-th occurrence to n-th occurrence) and
/// unlabeled ones by position among the unlabeled.
fn compare_commands(
    kind: &str,
    lc: Option<&t::RunConfig>,
    rc: Option<&t::RunConfig>,
) -> t::ConfigSetCommandListDiff {
    let (lcmds, lmode) = cmds_of(lc);
    let (rcmds, rmode) = cmds_of(rc);
    let mut res = t::ConfigSetCommandListDiff {
        kind: kind.to_string(),
        left_mode: lmode.to_string(),
        right_mode: rmode.to_string(),
        ..Default::default()
    };
    let (lm, lorder) = index_commands(lcmds);
    let (rm, rorder) = index_commands(rcmds);
    for slot in &lorder {
        let lcmd = lm[slot];
        let mut d = t::ConfigSetCommandDiff {
            label: slot.0.clone(),
            left: s(&lcmd.command),
            ..Default::default()
        };
        if let Some(rcmd) = rm.get(slot) {
            d.right = s(&rcmd.command);
            d.status = if rcmd.command == lcmd.command {
                t::DIFF_SAME
            } else {
                t::DIFF_CHANGED
            }
            .into();
        } else {
            d.status = t::DIFF_ONLY_LEFT.into();
        }
        res.commands.push(d);
    }
    for slot in &rorder {
        if lm.contains_key(slot) {
            continue;
        }
        res.commands.push(t::ConfigSetCommandDiff {
            label: slot.0.clone(),
            status: t::DIFF_ONLY_RIGHT.into(),
            right: s(&rm[slot].command),
            ..Default::default()
        });
    }
    res.status = t::DIFF_SAME.into();
    if let Some(lc) = lc {
        res.name = lc.name.clone();
    }
    if let Some(rc) = rc {
        res.name = rc.name.clone();
    }
    if let (Some(lc), Some(rc)) = (lc, rc)
        && (lc.name != rc.name || lc.detect_ready != rc.detect_ready)
    {
        res.status = t::DIFF_DIFFERENT.into();
    }
    if lmode != rmode {
        res.status = t::DIFF_DIFFERENT.into();
    }
    if res.commands.iter().any(|c| c.status != t::DIFF_SAME) {
        res.status = t::DIFF_DIFFERENT.into();
    }
    res
}

#[cfg(test)]
mod tests {
    use super::super::testutil::setup;
    use super::*;

    fn cmds(items: &[(&str, &str)]) -> Option<t::RunConfig> {
        let mut rc = t::RunConfig {
            mode: "parallel".into(),
            ..Default::default()
        };
        for (label, command) in items {
            rc.commands.push(t::RunCommand {
                command: command.to_string(),
                label: (!label.is_empty()).then(|| label.to_string()),
                ..Default::default()
            });
        }
        Some(rc)
    }

    fn ev(key: &str, value: &str, private: bool) -> t::EnvVar {
        t::EnvVar {
            key: key.into(),
            value: value.into(),
            private,
            ..Default::default()
        }
    }

    fn tpl(path: &str, content: &str, private: bool) -> t::Template {
        t::Template {
            file_path: path.into(),
            content: content.into(),
            private,
            ..Default::default()
        }
    }

    fn fixture() -> (t::ConfigSetDetail, t::ConfigSetDetail) {
        let l = t::ConfigSetDetail {
            env_vars: vec![
                ev("A", "1", false),
                ev("B", "left", false),
                ev("ONLYL", "x", false),
                ev("SECRET", "hunter2", true),
                ev("SAMESECRET", "s", true),
            ],
            templates: vec![tpl(".env", "a", false), tpl("k.pem", "PRIVATE", true)],
            dev_config: cmds(&[("web", "npm run dev"), ("", "echo 1")]),
            ..Default::default()
        };
        let r = t::ConfigSetDetail {
            env_vars: vec![
                ev("A", "1", false),
                ev("B", "right", false),
                ev("ONLYR", "y", false),
                ev("SECRET", "other", true),
                ev("SAMESECRET", "s", true),
            ],
            templates: vec![
                tpl(".env", "b", false),
                tpl("k.pem", "OTHERPRIVATE", true),
                tpl("new.txt", "n", false),
            ],
            dev_config: cmds(&[("web", "npm start"), ("", "echo 1"), ("", "echo 2")]),
            ..Default::default()
        };
        (l, r)
    }

    #[test]
    fn compare_details() {
        let (l, r) = fixture();
        let got = super::compare_details(&l, &r, false);
        let want: HashMap<&str, &str> = HashMap::from([
            ("A", t::DIFF_SAME),
            ("B", t::DIFF_DIFFERENT),
            ("ONLYL", t::DIFF_ONLY_LEFT),
            ("ONLYR", t::DIFF_ONLY_RIGHT),
            ("SECRET", t::DIFF_DIFFERENT),
            ("SAMESECRET", t::DIFF_SAME),
        ]);
        for e in &got.env {
            assert_eq!(want[e.key.as_str()], e.status, "env {}", e.key);
            assert!(!e.redacted, "env {} redacted for the GUI", e.key);
        }
        assert_eq!(got.env.len(), want.len());
        assert_eq!(got.templates[0].status, t::DIFF_DIFFERENT);
        assert_eq!(got.templates[0].left.as_deref(), Some("a"));
        assert_eq!(got.templates[0].right.as_deref(), Some("b"));
        assert_eq!(got.templates[2].status, t::DIFF_ONLY_RIGHT);
        assert!(got.templates[2].left.is_none());

        let dev = got.commands.iter().find(|c| c.kind == t::KIND_DEV).unwrap();
        assert_eq!(dev.status, t::DIFF_DIFFERENT);
        assert_eq!(dev.commands.len(), 3);
        assert_eq!(dev.commands[0].status, t::DIFF_CHANGED);
        assert_eq!(dev.commands[1].status, t::DIFF_SAME);
        assert_eq!(dev.commands[2].status, t::DIFF_ONLY_RIGHT);
        for c in &got.commands {
            if c.kind == t::KIND_PROD {
                assert!(c.status == t::DIFF_SAME && c.commands.is_empty(), "{c:?}");
            }
        }
    }

    #[test]
    fn compare_redacts_for_agents() {
        let (l, r) = fixture();
        let got = super::compare_details(&l, &r, true);
        let raw = serde_json::to_string(&got).unwrap();
        for secret in ["hunter2", "other", "PRIVATE", "OTHERPRIVATE"] {
            assert!(
                !raw.contains(secret),
                "agent result leaks {secret:?}: {raw}"
            );
        }
        for e in &got.env {
            match e.key.as_str() {
                "SECRET" => assert!(
                    e.redacted
                        && e.status == t::DIFF_DIFFERENT
                        && e.left.is_none()
                        && e.right.is_none(),
                    "{e:?}"
                ),
                "SAMESECRET" => assert!(e.redacted && e.status == t::DIFF_SAME, "{e:?}"),
                "B" => assert!(!e.redacted && e.left.as_deref() == Some("left"), "{e:?}"),
                _ => {}
            }
        }
        assert!(got.templates[1].redacted && got.templates[1].status == t::DIFF_DIFFERENT);
    }

    #[test]
    fn compare_requires_same_app() {
        let f = setup();
        let sets = f.o.config_sets_list(f.app_id).unwrap();
        assert!(!sets.is_empty());
        f.o.config_sets_compare(sets[0].id, sets[0].id, true)
            .unwrap();
        let ws =
            f.o.workspaces_create(t::WorkspaceCreateInput {
                name: "w2".into(),
                ..Default::default()
            })
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app2 =
            f.o.apps_create(
                ws.id,
                t::AppCreateInput {
                    name: "app2".into(),
                    project_path: dir.path().to_string_lossy().into_owned(),
                },
            )
            .unwrap();
        let other = f.o.config_sets_list(app2.id).unwrap();
        assert!(
            f.o.config_sets_compare(sets[0].id, other[0].id, false)
                .is_err()
        );
    }
}
