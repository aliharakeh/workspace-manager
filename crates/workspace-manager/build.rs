//! Windows resources: icon, version info (from
//! `build/windows/info.json`) compiled into the executable. The application
//! manifest (DPI awareness, common controls) comes from gpui, which already
//! embeds one; a second would be a duplicate resource.

fn main() {
    #[cfg(windows)]
    windows_resources();
}

#[cfg(windows)]
fn windows_resources() {
    use std::path::PathBuf;

    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let win = root.join("build/windows");
    let info_path = win.join("info.json");
    let icon = win.join("icon.ico");
    for p in [&info_path, &icon] {
        println!("cargo:rerun-if-changed={}", p.display());
    }
    println!("cargo:rerun-if-env-changed=WM_VERSION");

    let info: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&info_path).unwrap()).unwrap();
    let strings = &info["info"]["0000"];
    let field = |k: &str| strings[k].as_str().unwrap_or("").to_string();

    // Numeric file version from the Cargo version (major.minor.patch.0).
    let pkg = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut nums: Vec<String> = pkg
        .split(['.', '-', '+'])
        .map(|p| {
            p.parse::<u16>()
                .map(|n| n.to_string())
                .unwrap_or_else(|_| "0".into())
        })
        .take(3)
        .collect();
    while nums.len() < 3 {
        nums.push("0".into());
    }
    nums.push("0".into());
    let commas = nums.join(",");
    let dots = nums.join(".");

    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\"\"");
    let path = |p: &std::path::Path| esc(&p.display().to_string().replace('\\', "/"));
    let rc = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {commas}
PRODUCTVERSION {commas}
FILEOS 0x40004
FILETYPE 0x1
{{
  BLOCK "StringFileInfo"
  {{
    BLOCK "040904B0"
    {{
      VALUE "CompanyName", "{company}"
      VALUE "FileDescription", "{desc}"
      VALUE "FileVersion", "{dots}"
      VALUE "InternalName", "workspace-manager"
      VALUE "LegalCopyright", "{copy}"
      VALUE "OriginalFilename", "workspace-manager.exe"
      VALUE "ProductName", "{product}"
      VALUE "ProductVersion", "{dots}"
      VALUE "Comments", "{comments}"
    }}
  }}
  BLOCK "VarFileInfo"
  {{
    VALUE "Translation", 0x0409, 0x04B0
  }}
}}
"#,
        icon = path(&icon),
        company = esc(&field("CompanyName")),
        desc = esc(&field("FileDescription")),
        copy = esc(&field("LegalCopyright")),
        product = esc(&field("ProductName")),
        comments = esc(&field("Comments")),
    );
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.rc");
    std::fs::write(&out, rc).unwrap();
    embed_resource::compile(&out, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
