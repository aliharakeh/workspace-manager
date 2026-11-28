//! Env/YAML import formats: parse a file into key/value entries and turn it
//! into a template with a `{{key}}` placeholder per value.
//!
//! Differences from the Go implementation (which used `yaml.v3`): flattened
//! YAML entries come out in document order (Go iterated maps in random order);
//! YAML timestamps stay plain strings instead of Go time formatting.

use super::parseenv::{env_file_to_template, parse_env_file};
use regex::Regex;
use serde_yaml_ng::Value;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    pub key: String,
    pub value: String,
}

/// One importable file format.
#[derive(Clone, Copy)]
pub struct ImportFormat {
    pub label: &'static str,
    matches: fn(&str) -> bool,
    parse: fn(&str) -> Result<Vec<ImportEntry>, String>,
    to_template: fn(&str) -> Result<String, String>,
}

impl ImportFormat {
    /// Whether the format handles a file of this name.
    pub fn matches(&self, file_name: &str) -> bool {
        (self.matches)(file_name)
    }

    /// Reads the entries of a file's content.
    pub fn parse(&self, content: &str) -> Result<Vec<ImportEntry>, String> {
        (self.parse)(content)
    }

    /// Rewrites a file's content with placeholders for every value.
    pub fn to_template(&self, content: &str) -> Result<String, String> {
        (self.to_template)(content)
    }
}

const FORMATS: [ImportFormat; 2] = [
    ImportFormat {
        label: ".env",
        matches: env_matches,
        parse: env_parse,
        to_template: env_to_template,
    },
    ImportFormat {
        label: "YAML",
        matches: yaml_matches,
        parse: yaml_parse,
        to_template: yaml_to_template,
    },
];

/// The format that handles a file name, if any.
pub fn detect_import_format(file_name: &str) -> Option<ImportFormat> {
    FORMATS.iter().copied().find(|f| f.matches(file_name))
}

fn env_matches(file_name: &str) -> bool {
    let normalized = file_name.replace('\\', "/");
    let base = normalized.rsplit('/').next().unwrap_or("").to_lowercase();
    base == "env" || base.starts_with(".env")
}

fn env_parse(content: &str) -> Result<Vec<ImportEntry>, String> {
    let parsed = parse_env_file(content).map_err(|e| e.to_string())?;
    Ok(parsed
        .into_iter()
        .map(|e| ImportEntry {
            key: e.key,
            value: e.value,
        })
        .collect())
}

fn env_to_template(content: &str) -> Result<String, String> {
    Ok(env_file_to_template(content))
}

fn yaml_matches(file_name: &str) -> bool {
    let name = file_name.to_lowercase();
    name.ends_with(".yaml") || name.ends_with(".yml")
}

fn parse_yaml(content: &str) -> Result<Value, String> {
    serde_yaml_ng::from_str::<Value>(content).map_err(|e| format!("Invalid YAML: {e}"))
}

fn yaml_parse(content: &str) -> Result<Vec<ImportEntry>, String> {
    let data = parse_yaml(content)?;
    let mut entries = Vec::new();
    flatten_yaml(&data, "", &mut entries);
    Ok(entries)
}

fn join_key(prefix: &str, key: &str) -> String {
    if prefix.is_empty() {
        key.to_string()
    } else {
        format!("{prefix}.{key}")
    }
}

fn flatten_yaml(value: &Value, prefix: &str, out: &mut Vec<ImportEntry>) {
    match value {
        Value::Null => {}
        Value::Tagged(t) => flatten_yaml(&t.value, prefix, out),
        Value::Sequence(items) => {
            for (i, item) in items.iter().enumerate() {
                flatten_yaml(item, &join_key(prefix, &i.to_string()), out);
            }
        }
        Value::Mapping(map) => {
            // Later duplicates of a stringified key replace earlier ones.
            let mut by_key: Vec<(String, &Value)> = Vec::new();
            for (k, v) in map {
                let k = sprint(k);
                match by_key.iter_mut().find(|(e, _)| *e == k) {
                    Some(slot) => slot.1 = v,
                    None => by_key.push((k, v)),
                }
            }
            for (k, v) in by_key {
                flatten_yaml(v, &join_key(prefix, &k), out);
            }
        }
        scalar => out.push(ImportEntry {
            key: prefix.to_string(),
            value: sprint(scalar),
        }),
    }
}

/// Go `fmt.Sprint` of a decoded YAML scalar.
fn sprint(v: &Value) -> String {
    match v {
        Value::Null => "<nil>".into(),
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.clone(),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.to_string()
            } else if let Some(u) = n.as_u64() {
                u.to_string()
            } else {
                go_float(n.as_f64().unwrap_or(f64::NAN))
            }
        }
        Value::Tagged(t) => sprint(&t.value),
        Value::Sequence(_) | Value::Mapping(_) => serde_yaml_ng::to_string(v)
            .unwrap_or_default()
            .trim_end()
            .to_string(),
    }
}

/// Go `%v` for a float64: shortest representation, exponent form below 1e-4
/// and from 1e21.
fn go_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "+Inf" } else { "-Inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').expect("exponent");
    let exp: i32 = exp.parse().expect("exponent digits");
    if !(-4..21).contains(&exp) {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exp.abs())
    } else {
        format!("{f}")
    }
}

/// A YAML tree reduced to what a template needs: every scalar becomes a
/// placeholder naming its dotted path.
enum Node {
    Scalar(String),
    Seq(Vec<Node>),
    Map(Vec<(String, Node)>),
}

fn templateify(value: &Value, prefix: &str) -> Node {
    match value {
        Value::Tagged(t) => templateify(&t.value, prefix),
        Value::Sequence(items) => Node::Seq(
            items
                .iter()
                .enumerate()
                .map(|(i, item)| templateify(item, &join_key(prefix, &i.to_string())))
                .collect(),
        ),
        Value::Mapping(map) => {
            let mut out: BTreeMap<String, Node> = BTreeMap::new();
            for (k, item) in map {
                let k = sprint(k);
                let node = templateify(item, &join_key(prefix, &k));
                out.insert(k, node);
            }
            let mut entries: Vec<(String, Node)> = out.into_iter().collect();
            entries.sort_by(|a, b| key_order(&a.0, &b.0));
            Node::Map(entries)
        }
        _ => Node::Scalar(format!("{{{{[{prefix}]}}}}")),
    }
}

/// The key order of `yaml.v3` maps: letters by code point, digit runs by
/// numeric value ("b2" before "b10").
fn key_order(a: &str, b: &str) -> Ordering {
    if key_less(a, b) {
        Ordering::Less
    } else if key_less(b, a) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

fn key_less(a: &str, b: &str) -> bool {
    let ar: Vec<char> = a.chars().collect();
    let br: Vec<char> = b.chars().collect();
    let mut digits = false;
    let mut i = 0;
    while i < ar.len() && i < br.len() {
        if ar[i] == br[i] {
            digits = ar[i].is_numeric();
            i += 1;
            continue;
        }
        let al = ar[i].is_alphabetic();
        let bl = br[i].is_alphabetic();
        if al && bl {
            return ar[i] < br[i];
        }
        if al || bl {
            return if digits { al } else { bl };
        }
        let (mut an, mut bn) = (0i64, 0i64);
        if ar[i] == '0' || br[i] == '0' {
            let mut j = i;
            while j > 0 && ar[j - 1].is_ascii_digit() {
                j -= 1;
                if ar[j] != '0' {
                    an = 1;
                    bn = 1;
                    break;
                }
            }
        }
        let mut ai = i;
        while ai < ar.len() && ar[ai].is_ascii_digit() {
            an = an.wrapping_mul(10).wrapping_add(ar[ai] as i64 - '0' as i64);
            ai += 1;
        }
        let mut bi = i;
        while bi < br.len() && br[bi].is_ascii_digit() {
            bn = bn.wrapping_mul(10).wrapping_add(br[bi] as i64 - '0' as i64);
            bi += 1;
        }
        if an != bn {
            return an < bn;
        }
        if ai != bi {
            return ai < bi;
        }
        return ar[i] < br[i];
    }
    ar.len() < br.len()
}

/// Whether a plain YAML scalar would be read back as something other than a
/// string.
fn resolves_to_non_string(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let lower = s.to_lowercase();
    if matches!(
        lower.as_str(),
        "y" | "n" | "yes" | "no" | "on" | "off" | "true" | "false" | "null" | "~"
    ) {
        return true;
    }
    if matches!(lower.trim_start_matches(['+', '-']), ".inf" | ".nan") {
        return true;
    }
    let digits = s.replace('_', "");
    digits.parse::<f64>().is_ok_and(|_| {
        digits
            .trim_start_matches(['+', '-'])
            .starts_with(|c: char| c.is_ascii_digit() || c == '.')
    }) || digits.starts_with("0x")
        || digits.starts_with("0o")
}

fn plain_allowed(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    let (Some(first), Some(last)) = (chars.first(), chars.last()) else {
        return false;
    };
    if first.is_whitespace() || last.is_whitespace() {
        return false;
    }
    if "#,[]{}&*!|>'\"%@`".contains(*first) {
        return false;
    }
    if matches!(first, '-' | '?' | ':') && chars.get(1).is_none_or(|c| c.is_whitespace()) {
        return false;
    }
    if s.contains(": ") || s.contains(" #") || s.ends_with(':') {
        return false;
    }
    !chars.iter().any(|c| c.is_control())
}

fn quote_double(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn scalar_text(s: &str) -> String {
    if resolves_to_non_string(s) {
        return quote_double(s);
    }
    if plain_allowed(s) {
        return s.to_string();
    }
    if s.chars().any(|c| c.is_control()) {
        return quote_double(s);
    }
    format!("'{}'", s.replace('\'', "''"))
}

/// Writes `node` as block YAML with 4-space indentation, like `yaml.v3`. When
/// `inline_first` is set the caller already wrote the first line's indent
/// (after a `- `).
fn emit(node: &Node, indent: usize, inline_first: bool, out: &mut String) {
    let pad = " ".repeat(indent);
    match node {
        Node::Scalar(s) => {
            out.push_str(&scalar_text(s));
            out.push('\n');
        }
        Node::Seq(items) if items.is_empty() => out.push_str("[]\n"),
        Node::Map(entries) if entries.is_empty() => out.push_str("{}\n"),
        Node::Seq(items) => {
            for (i, item) in items.iter().enumerate() {
                if !(i == 0 && inline_first) {
                    out.push_str(&pad);
                }
                out.push_str("- ");
                emit(item, indent + 2, true, out);
            }
        }
        Node::Map(entries) => {
            for (i, (key, value)) in entries.iter().enumerate() {
                if !(i == 0 && inline_first) {
                    out.push_str(&pad);
                }
                out.push_str(&scalar_text(key));
                out.push(':');
                match value {
                    Node::Scalar(_) => {
                        out.push(' ');
                        emit(value, indent + 4, false, out);
                    }
                    Node::Seq(v) if v.is_empty() => {
                        out.push(' ');
                        emit(value, indent + 4, false, out);
                    }
                    Node::Map(v) if v.is_empty() => {
                        out.push(' ');
                        emit(value, indent + 4, false, out);
                    }
                    _ => {
                        out.push('\n');
                        emit(value, indent + 4, false, out);
                    }
                }
            }
        }
    }
}

static QUOTED_PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""(\{\{[^}]*\}\})""#).expect("valid regex"));

fn yaml_to_template(content: &str) -> Result<String, String> {
    let data = parse_yaml(content)?;
    let node = templateify(&data, "");
    let mut text = String::new();
    emit(&node, 0, false, &mut text);
    Ok(QUOTED_PLACEHOLDER.replace_all(&text, "$1").into_owned() + "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(content: &str) -> Vec<(String, String)> {
        detect_import_format("x.yaml")
            .unwrap()
            .parse(content)
            .unwrap()
            .into_iter()
            .map(|e| (e.key, e.value))
            .collect()
    }

    #[test]
    fn detects_formats() {
        assert_eq!(detect_import_format(".env").unwrap().label, ".env");
        assert_eq!(
            detect_import_format("C:\\x\\.env.local").unwrap().label,
            ".env"
        );
        assert_eq!(detect_import_format("ENV").unwrap().label, ".env");
        assert_eq!(detect_import_format("a/config.YML").unwrap().label, "YAML");
        assert!(detect_import_format("a.json").is_none());
    }

    #[test]
    fn env_format_round_trip() {
        let f = detect_import_format(".env").unwrap();
        let got = f.parse("A=1\nB=\"x y\"\n").unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(f.to_template("A=1\n").unwrap(), "A={{A}}\n\n");
        assert!(f.parse("nonsense").is_err());
    }

    #[test]
    fn yaml_flattens() {
        let got = entries(
            "b: 1\na:\n  c: [1, 2]\n  d:\n    - x: 1\n      y: 2\n    - z\n  g: ~\nk-1: 1.0\n\"a b\": true\n",
        );
        let want: Vec<(&str, &str)> = vec![
            ("b", "1"),
            ("a.c.0", "1"),
            ("a.c.1", "2"),
            ("a.d.0.x", "1"),
            ("a.d.0.y", "2"),
            ("a.d.1", "z"),
            ("k-1", "1"),
            ("a b", "true"),
        ];
        let got: Vec<(&str, &str)> = got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(got, want);
    }

    #[test]
    fn yaml_scalar_formatting() {
        let got = entries("a: 1.5\nb: 1e3\nc: 0x10\nd: yes\ne: .inf\nf: null\n");
        let got: Vec<(&str, &str)> = got.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            got,
            [
                ("a", "1.5"),
                ("b", "1000"),
                ("c", "16"),
                ("d", "yes"),
                ("e", "+Inf")
            ]
        );
        assert_eq!(go_float(1e21), "1e+21");
        assert_eq!(go_float(1e20), "100000000000000000000");
        assert_eq!(go_float(0.00001), "1e-05");
        assert_eq!(go_float(0.0001), "0.0001");
    }

    #[test]
    fn yaml_template_matches_go_output() {
        // Captured from the Go implementation (yaml.v3, 4-space indent).
        let input = "b: 1\na:\n  c: [1,2]\n  d:\n    - x: 1\n      y: 2\n    - z\n  e: {}\n  f: []\n  g: ~\nk-1: 1.0\n\"a b\": true\nlist:\n  - - 1\n    - 2\nb10: 1\nb2: 2\n";
        let want = "a:\n    c:\n        - '{{[a.c.0]}}'\n        - '{{[a.c.1]}}'\n    d:\n        - x: '{{[a.d.0.x]}}'\n          \"y\": '{{[a.d.0.y]}}'\n        - '{{[a.d.1]}}'\n    e: {}\n    f: []\n    g: '{{[a.g]}}'\na b: '{{[a b]}}'\nb: '{{[b]}}'\nb2: '{{[b2]}}'\nb10: '{{[b10]}}'\nk-1: '{{[k-1]}}'\nlist:\n    - - '{{[list.0.0]}}'\n      - '{{[list.0.1]}}'\n\n";
        let got = detect_import_format("x.yml")
            .unwrap()
            .to_template(input)
            .unwrap();
        assert_eq!(got, want);
    }

    #[test]
    fn yaml_errors() {
        let f = detect_import_format("x.yaml").unwrap();
        assert!(f.parse("a: [1").unwrap_err().starts_with("Invalid YAML: "));
        assert!(f.to_template("a: [1").is_err());
    }

    #[test]
    fn key_order_is_natural() {
        let mut keys = vec!["b10", "b2", "a", "B", "b"];
        keys.sort_by(|a, b| key_order(a, b));
        assert_eq!(keys, ["B", "a", "b", "b2", "b10"]);
    }
}
