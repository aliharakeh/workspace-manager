//! Pure helpers of the templates panel (`templates-panel.tsx`,
//! `template-editor.tsx`): file names, search, the highlight language and the
//! sort position of a new template.

/// Last path segment (`fileName` in `templates-panel.tsx`).
pub fn file_name(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    match normalized.rsplit('/').next() {
        Some(last) if !last.is_empty() => last.to_string(),
        _ => path.to_string(),
    }
}

/// Whether a template's path matches the search box (case-insensitive,
/// substring of the path or of the file name). An empty query matches all.
pub fn matches_query(file_path: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    file_path.to_lowercase().contains(&q) || file_name(file_path).to_lowercase().contains(&q)
}

/// The editor's highlight language for a template's target file
/// (`languageForPath`): by extension, falling back to Handlebars so `{{var}}`
/// still stands out. The names are syntax tokens of the editor's grammar set.
pub fn language_for_path(file_path: &str) -> &'static str {
    let name = file_path.rsplit(['/', '\\']).next().unwrap_or(file_path);
    let Some(dot) = name.rfind('.') else {
        return "handlebars";
    };
    match name[dot + 1..].to_lowercase().as_str() {
        "ts" => "ts",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "json" => "json",
        "html" | "htm" | "vue" | "svelte" => "html",
        "xml" => "xml",
        "hbs" | "handlebars" => "handlebars",
        "css" | "less" => "css",
        "scss" | "sass" => "scss",
        "java" => "java",
        "py" => "py",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "md",
        "sh" | "bash" | "zsh" => "bash",
        "sql" => "sql",
        "rb" => "rb",
        "go" => "go",
        "rs" => "rs",
        "php" => "php",
        _ => "handlebars",
    }
}

/// Where a new template goes in a list sorted by path (`localeCompare` in
/// React, approximated case-insensitively).
pub fn insert_index<'a>(paths: impl IntoIterator<Item = &'a str>, new_path: &str) -> usize {
    let key = new_path.to_lowercase();
    let mut count = 0;
    for p in paths {
        if p.to_lowercase() > key {
            return count;
        }
        count += 1;
    }
    count
}

/// The editor height for a text of `lines` lines: it grows with the content
/// between the React editor's `min-h-48` and `max-h-80` (192 to 320 px).
pub fn editor_height(lines: usize) -> f32 {
    (lines as f32 * 20.0 + 24.0).clamp(192.0, 320.0)
}

/// What the preview pane shows for a rendered text.
pub fn preview_text(rendered: &str) -> &str {
    if rendered.is_empty() {
        "(empty)"
    } else {
        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_takes_the_last_segment() {
        assert_eq!(file_name("src/config/app.env"), "app.env");
        assert_eq!(file_name(r"src\config\app.env"), "app.env");
        assert_eq!(file_name("app.env"), "app.env");
        assert_eq!(file_name("dir/"), "dir/");
    }

    #[test]
    fn search_matches_path_or_name_ignoring_case() {
        assert!(matches_query("src/Config.ts", ""));
        assert!(matches_query("src/Config.ts", "  "));
        assert!(matches_query("src/Config.ts", "config"));
        assert!(matches_query("src/Config.ts", " SRC/ "));
        assert!(!matches_query("src/Config.ts", "env"));
    }

    #[test]
    fn language_follows_the_extension() {
        assert_eq!(language_for_path("a/b/main.rs"), "rs");
        assert_eq!(language_for_path("a/b/conf.YML"), "yaml");
        assert_eq!(language_for_path("a\\b\\page.vue"), "html");
        assert_eq!(language_for_path("script.mjs"), "js");
    }

    #[test]
    fn language_falls_back_to_handlebars() {
        assert_eq!(language_for_path("Dockerfile"), "handlebars");
        assert_eq!(language_for_path(".env"), "handlebars");
        assert_eq!(language_for_path("notes.unknown"), "handlebars");
        // A dot in a directory does not count as an extension.
        assert_eq!(language_for_path("a.b/Makefile"), "handlebars");
    }

    #[test]
    fn new_templates_sort_by_path() {
        let paths = ["a.env", "c.env", "D.env"];
        assert_eq!(insert_index(paths, "b.env"), 1);
        assert_eq!(insert_index(paths, "0.env"), 0);
        assert_eq!(insert_index(paths, "z.env"), 3);
        assert_eq!(insert_index(paths, "d.env"), 3);
        assert_eq!(insert_index([], "x"), 0);
    }

    #[test]
    fn editor_height_is_bounded() {
        assert_eq!(editor_height(0), 192.0);
        assert_eq!(editor_height(1000), 320.0);
        assert_eq!(editor_height(12), 264.0);
    }

    #[test]
    fn empty_preview_says_so() {
        assert_eq!(preview_text(""), "(empty)");
        assert_eq!(preview_text("A=1"), "A=1");
    }
}
