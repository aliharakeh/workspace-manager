use regex::Regex;
use std::sync::LazyLock;

static BLUEPRINT_VAR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{(?-u:\s)*(app_name|folder_name|app_dir)(?-u:\s)*\}\}").expect("valid regex")
});

/// Matches the placeholders a blueprint command may use (`{{app_name}}`,
/// `{{folder_name}}`, `{{app_dir}}`, with optional inner spaces).
pub fn blueprint_var_re() -> &'static Regex {
    &BLUEPRINT_VAR_RE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_placeholders() {
        let re = blueprint_var_re();
        assert!(re.is_match("cd {{app_dir}}"));
        assert!(re.is_match("{{ app_name }}"));
        assert!(!re.is_match("{{other}}"));
        let c = re.captures("x {{  folder_name\t}}").unwrap();
        assert_eq!(&c[1], "folder_name");
    }
}
