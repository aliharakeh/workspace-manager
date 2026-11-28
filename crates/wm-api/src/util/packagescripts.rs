use crate::types::{PackageScript, PackageScripts};
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::path::Path;

/// Maps a lockfile to its package manager, checked in order.
const LOCKFILE_MANAGERS: [(&str, &str); 5] = [
    ("bun.lock", "bun"),
    ("bun.lockb", "bun"),
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("package-lock.json", "npm"),
];

pub fn detect_package_manager(project_path: &Path) -> &'static str {
    LOCKFILE_MANAGERS
        .iter()
        .find(|(file, _)| project_path.join(file).exists())
        .map_or("npm", |(_, manager)| manager)
}

fn null_map<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

/// Reads the `scripts` of a project's package.json, if it has one. A
/// package.json that is not valid JSON, or whose scripts are not all strings,
/// yields no scripts (as in the Go implementation).
pub fn read_package_scripts(project_path: &Path) -> PackageScripts {
    let mut out = PackageScripts {
        has_package_json: false,
        package_manager: detect_package_manager(project_path).to_string(),
        scripts: Vec::new(),
    };
    let Ok(data) = std::fs::read(project_path.join("package.json")) else {
        return out;
    };
    out.has_package_json = true;

    #[derive(Deserialize)]
    struct Pkg {
        #[serde(default, deserialize_with = "null_map")]
        scripts: BTreeMap<String, String>,
    }
    let Ok(pkg) = serde_json::from_slice::<Pkg>(&data) else {
        return out;
    };
    // BTreeMap iterates in byte order, like Go sort.Strings.
    for (name, script) in pkg.scripts {
        out.scripts.push(PackageScript {
            command: format!("{} run {}", out.package_manager, name),
            name,
            script,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scripts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts":{"dev":"vite","build":"tsc"}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        let got = read_package_scripts(dir.path());
        assert!(got.has_package_json);
        assert_eq!(got.package_manager, "pnpm");
        assert_eq!(got.scripts.len(), 2);
        assert_eq!(got.scripts[0].name, "build");
        assert_eq!(got.scripts[0].script, "tsc");
        assert_eq!(got.scripts[0].command, "pnpm run build");
        assert_eq!(got.scripts[1].name, "dev");
        assert_eq!(got.scripts[1].command, "pnpm run dev");
    }

    #[test]
    fn without_package_json() {
        let dir = tempfile::tempdir().unwrap();
        let got = read_package_scripts(dir.path());
        assert!(!got.has_package_json);
        assert!(got.scripts.is_empty());
        assert_eq!(got.package_manager, "npm");
    }
}
