# Build assets

The app is a Rust workspace; `./build.ps1` runs `cargo build --release` and
copies `workspace-manager.exe` (GUI, `mcp` and `daemon` modes in one binary) to
`build/bin` (or `-OutDir <dir>`).

- `windows/icon.ico` and `windows/info.json` are
  compiled into the executable by `crates/workspace-manager/build.rs`
  (icon and version info strings; the numeric version is the Cargo
  version). The manifest (per-monitor DPI, common controls) is embedded by gpui.
- `windows/installer/project.nsi` builds the NSIS installer from the release
  executable. It needs `makensis` on PATH:
  `makensis -DARG_WAILS_AMD64_BINARY=..\..\bin\workspace-manager.exe project.nsi`
  (the `ARG_WAILS_*` names and `wails_tools.nsh` come from the old template and
  are kept as they are; no WebView2 is needed any more).
- `darwin/Info.plist` is the macOS bundle metadata. There is no bundling script
  yet: build with `cargo build --release`, then create
  `Workspace Manager.app/Contents/{MacOS,Resources}`, copy the binary and
  `appicon.png`-derived `.icns`, and place `Info.plist` next to them.
  (`cargo-bundle` can do this with the same assets.) Linux: `cargo build --release`
  and run the binary.
- `icon.ico`, `appicon.png`: the application icons.
