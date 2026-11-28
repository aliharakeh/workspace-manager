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

/// The highlight language of a file nobody recognised: no colors.
pub const PLAIN_TEXT: &str = "text";

/// The highlight language for a template's target file, used by both the
/// editor and the preview. Every name is a token the editor's grammar set
/// (syntect with bat's syntaxes) resolves; a test pins that. Unknown files
/// are plain text — the set has no Handlebars grammar, so `{{var}}` is not
/// colored on its own.
pub fn language_for_path(file_path: &str) -> &'static str {
    let name = file_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_path)
        .to_lowercase();
    // Whole-name matches first: dotenv files (`.env`, `.env.local`,
    // `prod.env`) and the build files that have no extension.
    if name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || name == ".envrc"
        || name == ".flaskenv"
    {
        return "env";
    }
    match name.as_str() {
        "dockerfile" | "containerfile" => return "dockerfile",
        "makefile" | "gnumakefile" => return "Makefile",
        ".gitignore" | ".dockerignore" | ".npmignore" | ".prettierignore" | ".eslintignore" => {
            return "gitignore";
        }
        ".npmrc" | ".yarnrc" | ".editorconfig" | ".gitconfig" => return "ini",
        _ => {}
    }
    if name.starts_with("dockerfile.") || name.ends_with(".dockerfile") {
        return "dockerfile";
    }
    let Some(dot) = name.rfind('.').filter(|&d| d > 0) else {
        return PLAIN_TEXT;
    };
    match &name[dot + 1..] {
        "ts" | "mts" | "cts" => "ts",
        "tsx" => "tsx",
        // The set's JavaScript grammar also covers JSX.
        "js" | "mjs" | "cjs" | "jsx" => "js",
        "json" | "jsonc" | "json5" => "json",
        "html" | "htm" => "html",
        "vue" => "vue",
        "svelte" => "svelte",
        "xml" | "xaml" | "csproj" | "props" | "targets" | "config" | "plist" | "svg" => "xml",
        "css" => "css",
        "scss" => "scss",
        "sass" => "sass",
        "less" => "less",
        "toml" => "toml",
        "ini" | "cfg" | "conf" => "ini",
        "properties" => "properties",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" | "mdx" => "md",
        "sh" | "bash" | "zsh" => "bash",
        "bat" | "cmd" => "bat",
        "sql" => "sql",
        "graphql" | "gql" => "graphql",
        "tf" | "tfvars" | "hcl" => "tf",
        "java" => "java",
        "kt" | "kts" => "kt",
        "gradle" => "gradle",
        "py" => "py",
        "rb" => "rb",
        "go" => "go",
        "rs" => "rs",
        "php" => "php",
        "cs" => "cs",
        "c" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "swift" => "swift",
        "dart" => "dart",
        "lua" => "lua",
        _ => PLAIN_TEXT,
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
        assert_eq!(language_for_path("a\\b\\page.vue"), "vue");
        assert_eq!(language_for_path("script.mjs"), "js");
        assert_eq!(language_for_path("Cargo.toml"), "toml");
        assert_eq!(language_for_path("app/web.config"), "xml");
    }

    #[test]
    fn language_recognises_whole_file_names() {
        for env in [".env", "src/.env", ".env.local", ".ENV.Production", "prod.env"] {
            assert_eq!(language_for_path(env), "env", "{env}");
        }
        assert_eq!(language_for_path("Dockerfile"), "dockerfile");
        assert_eq!(language_for_path("docker/Dockerfile.dev"), "dockerfile");
        // A dot in a directory does not count as an extension.
        assert_eq!(language_for_path("a.b/Makefile"), "Makefile");
        assert_eq!(language_for_path(".gitignore"), "gitignore");
        assert_eq!(language_for_path(".npmrc"), "ini");
    }

    #[test]
    fn unknown_files_are_plain_text() {
        assert_eq!(language_for_path("notes.unknown"), PLAIN_TEXT);
        assert_eq!(language_for_path("LICENSE"), PLAIN_TEXT);
        assert_eq!(language_for_path(".hidden"), PLAIN_TEXT);
        assert_eq!(language_for_path("a.b/README"), PLAIN_TEXT);
    }

    /// Every language the mapping can return is one the editor's grammar set
    /// knows (gpui-component looks languages up with `find_syntax_by_token`
    /// in two-face's set), so no template silently loses its highlighting.
    #[test]
    fn every_language_has_a_grammar() {
        let syntaxes = two_face::syntax::extra_newlines();
        let samples = [
            ".env", "Dockerfile", "Makefile", ".gitignore", ".npmrc", "a.ts", "a.mts", "a.tsx",
            "a.js", "a.jsx", "a.json", "a.jsonc", "a.html", "a.vue", "a.svelte", "a.xml",
            "a.css", "a.scss", "a.sass", "a.less", "a.toml", "a.ini", "a.properties", "a.yml",
            "a.md", "a.sh", "a.bat", "a.sql", "a.graphql", "a.tf", "a.java", "a.kt",
            "a.gradle", "a.py", "a.rb", "a.go", "a.rs", "a.php", "a.cs", "a.c", "a.cpp",
            "a.swift", "a.dart", "a.lua",
        ];
        for path in samples {
            let language = language_for_path(path);
            assert_ne!(language, PLAIN_TEXT, "{path}");
            let syntax = syntaxes.find_syntax_by_token(language);
            assert!(
                syntax.is_some_and(|s| s.name != "Plain Text"),
                "{path} -> {language} has no grammar"
            );
        }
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
