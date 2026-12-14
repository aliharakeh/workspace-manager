//! Ready-URL detection (port of `readyurl.go`).
//!
//! Patterns are stored the way the browser UI writes them (JavaScript syntax:
//! `(?<url>...)` named groups plus `i`/`m`/`s` flags). Go compiled them with
//! RE2, whose `\d`, `\w`, `\s` and `\b` are ASCII-only; the Rust `regex`
//! crate defaults to Unicode, so [`compile_js_regexp`] rewrites those escapes
//! to their ASCII forms first.

use regex::{Regex, RegexSet};
use std::sync::Mutex;
use wm_db::Db;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyUrlMatch {
    pub url: String,
    pub pattern_id: String,
    pub label: String,
}

struct CompiledPattern {
    id: String,
    label: String,
    pattern: Regex,
}

/// The compiled patterns plus a set that finds, in one pass, which of them
/// can match a line (`None` when the set could not be built: every pattern
/// is then tried).
#[derive(Default)]
struct Patterns {
    list: Vec<CompiledPattern>,
    set: Option<RegexSet>,
}

impl Patterns {
    fn new(list: Vec<CompiledPattern>) -> Patterns {
        let set = RegexSet::new(list.iter().map(|p| p.pattern.as_str())).ok();
        Patterns { list, set }
    }

    /// The patterns worth running `captures` on, in their stored order.
    fn candidates<'a>(&'a self, text: &str) -> Box<dyn Iterator<Item = &'a CompiledPattern> + 'a> {
        match &self.set {
            Some(set) => {
                let hits = set.matches(text);
                if !hits.matched_any() {
                    return Box::new(std::iter::empty());
                }
                // `SetMatches::iter` yields indexes in ascending order.
                let indexes: Vec<usize> = hits.iter().collect();
                Box::new(indexes.into_iter().map(|i| &self.list[i]))
            }
            None => Box::new(self.list.iter()),
        }
    }
}

static READY_CACHE: Mutex<Option<std::sync::Arc<Patterns>>> = Mutex::new(None);

/// Drops the compiled patterns; the next match reloads them from the database.
pub fn invalidate_ready_url_patterns_cache() {
    *READY_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn js_flags_to_prefix(flags: &str) -> String {
    let mut chars = String::new();
    for c in flags.chars() {
        if matches!(c, 'i' | 'm' | 's') && !chars.contains(c) {
            chars.push(c);
        }
    }
    if chars.is_empty() {
        String::new()
    } else {
        format!("(?{chars})")
    }
}

/// Rewrites the Unicode-aware shorthand classes to RE2's ASCII meaning.
fn ascii_shorthands(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 16);
    let mut chars = src.chars().peekable();
    let mut depth = 0usize; // nesting of character classes
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(n) = chars.next() else {
                    out.push('\\');
                    break;
                };
                let in_class = depth > 0;
                let rep: Option<&str> = match (n, in_class) {
                    ('d', false) => Some("[0-9]"),
                    ('D', false) => Some("[^0-9]"),
                    ('w', false) => Some("[0-9A-Za-z_]"),
                    ('W', false) => Some("[^0-9A-Za-z_]"),
                    ('s', false) => Some(r"[\t\n\x0C\r ]"),
                    ('S', false) => Some(r"[^\t\n\x0C\r ]"),
                    ('b', false) => Some(r"(?-u:\b)"),
                    ('B', false) => Some(r"(?-u:\B)"),
                    ('d', true) => Some("0-9"),
                    ('w', true) => Some("0-9A-Za-z_"),
                    ('s', true) => Some(r"\t\n\x0C\r "),
                    _ => None,
                };
                match rep {
                    Some(r) => out.push_str(r),
                    None => {
                        out.push('\\');
                        out.push(n);
                    }
                }
            }
            '[' => {
                out.push('[');
                depth += 1;
                if depth == 1 {
                    if chars.peek() == Some(&'^') {
                        out.push('^');
                        chars.next();
                    }
                    // `[]...]` and `[^]...]`: a leading `]` is a literal.
                    if chars.peek() == Some(&']') {
                        out.push_str(r"\]");
                        chars.next();
                    }
                }
            }
            ']' if depth > 0 => {
                depth -= 1;
                out.push(']');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Compiles a stored pattern the way Go's `CompileJSRegexp` did.
pub fn compile_js_regexp(source: &str, flags: &str) -> Result<Regex, regex::Error> {
    Regex::new(&format!(
        "{}{}",
        js_flags_to_prefix(flags),
        ascii_shorthands(source)
    ))
}

/// Checks a pattern the user saved. The error texts are the ones the UI shows;
/// the regex engine's own wording differs from Go's RE2 messages.
pub fn validate_ready_url_pattern(source: &str, flags: &str) -> Result<(), String> {
    if let Err(e) = compile_js_regexp(source, flags) {
        return Err(format!("Invalid regular expression: {e}"));
    }
    if !source.contains("(?<url>") && !source.contains("(?<port>") {
        return Err("Pattern must include a named group `url` and/or `port`".into());
    }
    Ok(())
}

fn load_patterns(db: &Db) -> Option<Vec<CompiledPattern>> {
    let rows = db
        .with(|q| {
            let _ = q.ensure_ready_url_patterns_seeded();
            q.list_ready_url_patterns()
        })
        .ok()?;
    let compiled: Vec<CompiledPattern> = rows
        .into_iter()
        .filter_map(|row| {
            let pattern = compile_js_regexp(&row.pattern, &row.flags).ok()?;
            Some(CompiledPattern {
                id: row.id.to_string(),
                label: row.label,
                pattern,
            })
        })
        .collect();
    // Go caches only a non-empty result (a nil slice reloads on every call).
    (!compiled.is_empty()).then_some(compiled)
}

fn get_patterns(db: &Db) -> std::sync::Arc<Patterns> {
    let mut cache = READY_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = &*cache {
        return c.clone();
    }
    match load_patterns(db) {
        Some(p) => {
            let p = std::sync::Arc::new(Patterns::new(p));
            *cache = Some(p.clone());
            p
        }
        None => std::sync::Arc::new(Patterns::default()),
    }
}

fn clean_url(raw: &str) -> &str {
    raw.trim_end_matches([')', ']', '.', ',', ';', ':', '\'', '"', '>'])
}

fn from_port(port: &str) -> Option<String> {
    match port.parse::<i64>() {
        Ok(n) if (1..=65535).contains(&n) => Some(format!("http://localhost:{n}")),
        _ => None,
    }
}

/// Finds the first ready URL pattern that matches `line`, if any.
pub fn match_ready_url(db: &Db, line: &str) -> Option<ReadyUrlMatch> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    first_match(&get_patterns(db), text)
}

/// The first pattern (in stored order) whose captures give a usable URL.
fn first_match(patterns: &Patterns, text: &str) -> Option<ReadyUrlMatch> {
    for p in patterns.candidates(text) {
        let Some(m) = p.pattern.captures(text) else {
            continue;
        };
        let group = |name: &str| m.name(name).map_or("", |g| g.as_str());
        let url_group = group("url");
        if !url_group.is_empty() {
            let url = clean_url(url_group);
            let lower = url.to_lowercase();
            if lower.starts_with("http://") || lower.starts_with("https://") {
                return Some(ReadyUrlMatch {
                    url: url.to_string(),
                    pattern_id: p.id.clone(),
                    label: p.label.clone(),
                });
            }
            continue;
        }
        let port_group = group("port");
        if !port_group.is_empty()
            && let Some(url) = from_port(port_group)
        {
            return Some(ReadyUrlMatch {
                url,
                pattern_id: p.id.clone(),
                label: p.label.clone(),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compile_js_regexp_named_groups() {
        let re = compile_js_regexp(r"\bLocal:\s+(?<url>https?:\/\/\S+)", "i").unwrap();
        let m = re
            .captures("Local: http://localhost:5173/")
            .expect("no match");
        assert_eq!(&m["url"], "http://localhost:5173/");
    }

    #[test]
    fn shorthands_are_ascii() {
        let re = compile_js_regexp(r"^\w+$", "").unwrap();
        assert!(re.is_match("abc_1"));
        assert!(!re.is_match("héllo"), "\\w must be ASCII-only like RE2");
        let re = compile_js_regexp(r"[\d.]+\b", "").unwrap();
        assert!(re.is_match("1.5"));
        assert!(!compile_js_regexp(r"^\d$", "").unwrap().is_match("٣"));
        assert!(compile_js_regexp(r"a[\]]b", "").unwrap().is_match("a]b"));
        assert!(compile_js_regexp(r"a[^\s]b", "").unwrap().is_match("axb"));
    }

    #[test]
    fn flags_and_validation() {
        assert_eq!(js_flags_to_prefix("gimsi"), "(?ims)");
        assert_eq!(js_flags_to_prefix("g"), "");
        assert!(validate_ready_url_pattern("(?<url>https?://x", "").is_err());
        assert_eq!(
            validate_ready_url_pattern("abc", "").unwrap_err(),
            "Pattern must include a named group `url` and/or `port`"
        );
        assert!(validate_ready_url_pattern(r"port (?<port>\d+)", "i").is_ok());
    }

    #[test]
    fn every_seeded_pattern_compiles_and_validates() {
        for p in wm_db::seed::DEFAULT_READY_URL_PATTERNS {
            validate_ready_url_pattern(p.pattern, p.flags)
                .unwrap_or_else(|e| panic!("{}: {e}", p.key));
        }
    }

    #[test]
    fn set_prefilter_keeps_first_match_order() {
        let pat = |id: &str, src: &str| CompiledPattern {
            id: id.into(),
            label: id.into(),
            pattern: compile_js_regexp(src, "i").unwrap(),
        };
        let patterns = Patterns::new(vec![
            pat("none", r"never-(?<url>https?://\S+)"),
            // Matches but its url is not http: skipped, like before.
            pat("ftp", r"at (?<url>\S+)"),
            pat("port", r"port (?<port>\d+)"),
            pat("url", r"(?<url>https?://\S+)"),
        ]);
        assert!(patterns.set.is_some());
        let m = first_match(&patterns, "at ftp://x on port 81 http://h:9/").unwrap();
        assert_eq!(
            (m.pattern_id.as_str(), m.url.as_str()),
            ("port", "http://localhost:81")
        );
        let m = first_match(&patterns, "go http://h:9/").unwrap();
        assert_eq!(m.pattern_id, "url");
        assert!(first_match(&patterns, "nothing here").is_none());
        let unfiltered = Patterns {
            set: None,
            ..Patterns::new(vec![pat("url", r"(?<url>https?://\S+)")])
        };
        assert_eq!(
            first_match(&unfiltered, "go http://h:9/")
                .unwrap()
                .pattern_id,
            "url"
        );
    }

    #[test]
    fn url_cleaning_and_ports() {
        assert_eq!(clean_url("http://x.test/a).,;:'\">"), "http://x.test/a");
        assert_eq!(from_port("5173").as_deref(), Some("http://localhost:5173"));
        assert_eq!(from_port("0"), None);
        assert_eq!(from_port("65536"), None);
        assert_eq!(from_port("x"), None);
    }

    #[test]
    fn seeded_patterns_match_common_servers() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open_in(dir.path()).unwrap();
        invalidate_ready_url_patterns_cache();
        let m = match_ready_url(&db, "  Local:   http://localhost:5173/  ").unwrap();
        assert_eq!(m.url, "http://localhost:5173/");
        let m = match_ready_url(&db, "   Ready in 1.2s on http://localhost:3000").unwrap();
        assert_eq!(m.url, "http://localhost:3000");
        let m = match_ready_url(&db, "Tomcat started on port(s): 8080 (http)").unwrap();
        assert_eq!(m.url, "http://localhost:8080");
        assert!(match_ready_url(&db, "compiling...").is_none());
        assert!(match_ready_url(&db, "   ").is_none());
        invalidate_ready_url_patterns_cache();
    }
}
