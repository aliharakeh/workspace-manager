//! Matches what an agent asked for (an option label, a variable name, a run
//! configuration) against what exists, so a near miss is proposed to the
//! user instead of failing or guessing.

/// How a wanted name matched the candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// The very name.
    Exact(String),
    /// The same name up to case and surrounding spaces: used as is (the
    /// response notes the fix).
    Fixed(String),
    /// Close names (a typo, a prefix, a different separator): the user has to
    /// confirm. One candidate is a proposal; several are a choice.
    Close(Vec<String>),
    /// Nothing close.
    None,
}

/// Compares `wanted` with `candidates`. `case_fix` allows the [`Match::Fixed`]
/// shortcut; variable names are case-sensitive, so for them a case-only
/// difference is [`Match::Close`] (confirmed) instead.
pub fn best_match(wanted: &str, candidates: &[&str], case_fix: bool) -> Match {
    if candidates.contains(&wanted) {
        return Match::Exact(wanted.to_string());
    }
    let w = wanted.trim().to_lowercase();
    if w.is_empty() {
        return Match::None;
    }
    let folded: Vec<&str> = candidates
        .iter()
        .copied()
        .filter(|c| c.trim().to_lowercase() == w)
        .collect();
    if folded.len() == 1 {
        return if case_fix {
            Match::Fixed(folded[0].to_string())
        } else {
            Match::Close(vec![folded[0].to_string()])
        };
    }
    let ws = squash(&w);
    let mut best: Option<usize> = None;
    let mut found: Vec<String> = Vec::new();
    for &c in candidates {
        let Some(score) = closeness(&w, &ws, c) else {
            continue;
        };
        match best {
            Some(b) if score > b => {}
            Some(b) if score == b => found.push(c.to_string()),
            _ => {
                best = Some(score);
                found = vec![c.to_string()];
            }
        }
    }
    if found.is_empty() {
        Match::None
    } else {
        Match::Close(found)
    }
}

/// Lower is closer; `None` when not close at all.
fn closeness(w: &str, ws: &str, candidate: &str) -> Option<usize> {
    let c = candidate.trim().to_lowercase();
    if c.is_empty() {
        return None;
    }
    let cs = squash(&c);
    if !ws.is_empty() && ws == cs {
        return Some(0);
    }
    if ws.chars().count() >= 2 && cs.starts_with(ws) {
        return Some(1);
    }
    if ws.chars().count() >= 3 && cs.contains(ws) {
        return Some(2);
    }
    // A third of the candidate's length (at least one edit).
    let len = c.chars().count();
    let limit = 1.max(len / 3);
    let d = distance(w, &c);
    (d <= limit && d < len).then_some(3 + d)
}

/// Drops separators so `db-mode`, `db_mode` and `db mode` compare equal.
fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '-' | '_' | ' ' | '.' | '/'))
        .collect()
}

/// Levenshtein distance over chars.
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(v: &[&str]) -> Match {
        Match::Close(v.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn labels() {
        let opts = ["local", "docker", "staging"];
        assert_eq!(
            best_match("local", &opts, true),
            Match::Exact("local".into())
        );
        assert_eq!(
            best_match(" LOCAL ", &opts, true),
            Match::Fixed("local".into())
        );
        assert_eq!(best_match("locl", &opts, true), close(&["local"]));
        assert_eq!(best_match("loc", &opts, true), close(&["local"]));
        assert_eq!(best_match("dokcer", &opts, true), close(&["docker"]));
        assert_eq!(best_match("stag", &opts, true), close(&["staging"]));
        assert_eq!(best_match("stagin", &opts, true), close(&["staging"]));
        assert_eq!(best_match("postgres-prod", &opts, true), Match::None);
        assert_eq!(best_match("", &opts, true), Match::None);
    }

    #[test]
    fn keys() {
        let keys = ["DB_MODE", "DB_URL", "PORT"];
        // Variable names are case-sensitive: a case fix is confirmed.
        assert_eq!(best_match("db_mode", &keys, false), close(&["DB_MODE"]));
        assert_eq!(best_match("DB-MODE", &keys, false), close(&["DB_MODE"]));
        assert_eq!(best_match("DB_MODEL", &keys, false), close(&["DB_MODE"]));
        assert_eq!(best_match("HOST", &keys, false), Match::None);
    }

    #[test]
    fn ties_are_a_choice() {
        let opts = ["dev-a", "dev-b"];
        assert_eq!(best_match("dev", &opts, true), close(&["dev-a", "dev-b"]));
    }
}
