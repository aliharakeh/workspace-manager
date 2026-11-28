use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedEnvEntry {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{message} (line {line})")]
pub struct EnvParseError {
    pub line: usize,
    pub message: String,
}

/// Parses `KEY=VALUE` lines: comments, `export` prefixes, quoted values and
/// trailing ` # comments` on unquoted values.
pub fn parse_env_file(content: &str) -> Result<Vec<ParsedEnvEntry>, EnvParseError> {
    let mut entries = Vec::new();
    for (i, line) in content.split('\n').enumerate() {
        let line = line.trim_end_matches('\r');
        let mut trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("export ") {
            trimmed = rest.trim();
        }
        let err = |message: &str| EnvParseError {
            line: i + 1,
            message: message.to_string(),
        };
        let eq = match trimmed.find('=') {
            Some(eq) if eq > 0 => eq,
            _ => return Err(err("Not a valid env line (expected KEY=VALUE)")),
        };
        let key = trimmed[..eq].trim();
        if key.is_empty() {
            return Err(err("Empty variable key"));
        }
        let mut value = trimmed[eq + 1..].trim();
        if let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') {
            match value.rfind(quote) {
                Some(end) if end > 0 => value = &value[1..end],
                _ => return Err(err("Unclosed quote in value")),
            }
        } else if let Some(hash) = value.find(" #") {
            value = value[..hash].trim();
        }
        entries.push(ParsedEnvEntry {
            key: key.to_string(),
            value: value.to_string(),
        });
    }
    Ok(entries)
}

/// Rewrites an env file with every value replaced by a `{{KEY}}` placeholder,
/// keeping comments, blank lines and `export` prefixes.
pub fn env_file_to_template(content: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in content.split('\n') {
        let raw = raw.trim_end_matches('\r');
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.push(raw.to_string());
            continue;
        }
        let (prefix, head) = match trimmed.strip_prefix("export ") {
            Some(rest) => ("export ", rest),
            None => ("", trimmed),
        };
        match head.find('=') {
            Some(eq) if eq > 0 => {
                let key = head[..eq].trim();
                out.push(format!("{prefix}{key}={{{{{key}}}}}"));
            }
            _ => out.push(raw.to_string()),
        }
    }
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_env_file_basic() {
        let got =
            parse_env_file("FOO=bar\n# skip\nexport BAZ=qux\nQUOTED=\"a b\"\nPLAIN=val # note\n")
                .unwrap();
        assert_eq!(got.len(), 4);
        assert_eq!((got[0].key.as_str(), got[0].value.as_str()), ("FOO", "bar"));
        assert_eq!(got[2].value, "a b");
        assert_eq!(got[3].value, "val");
    }

    #[test]
    fn parse_env_file_errors() {
        let e = parse_env_file("A=1\nnonsense\n").unwrap_err();
        assert_eq!(e.line, 2);
        assert_eq!(
            e.to_string(),
            "Not a valid env line (expected KEY=VALUE) (line 2)"
        );
        assert_eq!(
            parse_env_file("A=\"x\n").unwrap_err().message,
            "Unclosed quote in value"
        );
        assert!(parse_env_file("=x").is_err());
    }

    #[test]
    fn to_template() {
        let got = env_file_to_template("# c\nexport A=1\n\nB = 2\nbad\n");
        assert_eq!(got, "# c\nexport A={{A}}\n\nB={{B}}\nbad\n\n");
    }
}
