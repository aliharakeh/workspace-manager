<div align="center">

<img src="build/icon.ico" width="128" alt="Workspace Manager icon" />

# Workspace Manager

**Get your local projects running without the terminal shuffle.**

Workspace Manager brings your projects, startup setup, and live output into one place.
Group related apps into a workspace, then start, stop, or restart them from the desktop app
or your AI coding agent. They share one background daemon, so every
view stays in sync and your apps keep running when you close the window.

[![Rust](https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![GPUI](https://img.shields.io/badge/GPUI-084CCF?style=for-the-badge)](https://www.gpui.rs/)
[![SQLite](https://img.shields.io/badge/SQLite-003B57?style=for-the-badge&logo=sqlite&logoColor=white)](https://sqlite.org/)
[![MCP](https://img.shields.io/badge/MCP-server-6E56CF?style=for-the-badge)](crates/wm-mcp/README.md)

</div>

---

```mermaid
flowchart LR
    APP(["🖥️ Desktop app"]) --> D
    AI(["🤖 Coding agents (MCP)"]) --> D
    D{{"🧩 daemon mode"}} --> DB[("🗄️ SQLite")]
    D --> R(["▶️ runner + terminals"])
    D --> B(["🪄 blueprints"])
    APP --> G(["🌿 git"])
```

## 🎯 The problem it solves

Getting into a project often means opening several terminal tabs, remembering
environment settings, starting services in the right order, and hunting through
output when something breaks. When you switch between projects or run a
frontend, API, and worker together, that setup steals time before you can get
to the work.

> 💡 Workspace Manager saves that setup with each app and gives you one place to
> run and monitor a workspace, wherever you happen to be working.

## 🚪 Pick your door

One setup, two ways in. Change something in any of them and the others update live.

| | Client | Best when you want to | Learn more |
|:---:|---|---|---|
| 🖥️ | **Desktop app** | See every workspace at once, follow live terminals, manage branches and worktrees. | this page |
| 🤖 | **MCP server** | Let Claude Code or any MCP agent list your apps, tweak config, and start or stop them, with secrets you've marked private kept out of its sight. | [wm-mcp](crates/wm-mcp/README.md) |

## 🧩 One daemon behind it all

The same executable runs in background `daemon` mode to own your data and run your apps.
Every client starts it on demand, so there is nothing to launch by hand.

- **Your apps outlive your windows.** Close the app and your servers keep running. Open any client later and pick up the live output where it left off.
- **Everything stays in sync.** A change made in one client shows up in the others as it happens.
- **One home for your setup.** Workspaces, config sets, variables, templates and run commands live in a single local SQLite database.
- **Quiet by itself.** The daemon exits once nothing is running and no client is connected.
- **Safe by default.** Agents only get the tools meant for them, and variables or templates you exclude from AI never reach one.

`WM_DATA_DIR` points everything at another data folder, which is how tests and sandboxes stay isolated.

## ✨ Features

| | Feature | What it does |
|:---:|---|---|
| 🗂️ | **Keep related apps together** | Group related apps into a workspace and see all of them on one screen, with each app's status and running count visible at a glance. |
| ⚡ | **Start each app with one command** | Give an app its commands once, then run, stop, or reload it with one click. Setup, dev, build and prod each get their own list, run in parallel or in sequence. |
| 🧩 | **Keep project setup reusable** | Save run commands, environment variables, and file templates in named config sets such as `dev` and `staging`. Switch setups without retyping variables or preparing files by hand. |
| 📡 | **See what's running** | Check each app's status and follow live, searchable output in one place. When a development server prints its local URL, open it with a click. |
| 🤖 | **Hand it to your agent** | An MCP server exposes workspaces, config, runs and blueprints to coding agents. |
| 🌿 | **Branch and worktree tools** | Create, rename, check out, pull, push, and delete local branches, and run an app's setup inside a fresh git worktree with its shared files linked. |
| 🪄 | **Create new projects from a recipe** | Save setup commands as blueprints and use them to create new apps. If a command asks for input, answer it in the built-in terminal. |
| 🔌 | **Find local port conflicts** | See which process is using a listening port and stop it. |

## 📁 Project layout

See the [architecture map](docs/architecture.md) for request flow and ownership.

| Path | Role |
|---|---|
| `crates/workspace-manager` | The executable: dispatches GUI (default), `mcp` and `daemon` modes; Windows resources |
| `crates/wm-gui` | The desktop app (GPUI) |
| `crates/wm-git` | Git and worktree operations used by the GUI |
| `crates/wm-mcp` | MCP server so coding agents can drive the daemon ([details](crates/wm-mcp/README.md)) |
| `crates/wm-daemon` | Daemon lifecycle, `handlers` and `ops` |
| `crates/wm-services` | Runner, templates, blueprints, notifier |
| `crates/wm-db` | SQLite schema, upgrades and repositories |
| `crates/wm-api`, `wm-rpc`, `wm-native` | Contract (methods, events, types), wire protocol and client, OS helpers |
| `build/` | Windows icon/manifest/installer, macOS plists; the release exe goes to `build/bin-rust` |

## 🛠️ Development

Needs a recent stable [Rust](https://rustup.rs/) toolchain (edition 2024). On Windows, the MSVC
toolchain and the Windows SDK (for `rc.exe`) are required.

From the repo root:

```bash
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
.\build.ps1                # release build -> build/bin-rust/workspace-manager.exe, then cargo clean
```

`workspace-manager.exe` is the GUI by default; `mcp` serves agents over stdio;
`daemon` runs the shared backend. Set `WM_DATA_DIR` to use a throwaway data
folder and `WM_DAEMON` to start another executable as the daemon. The Windows
installer is built from `build/windows/installer` (see `build/README.md`).

---

<div align="center">

<sub>Built with 🦀 Rust and GPUI, shipped as a desktop app, a daemon, and an MCP server.</sub>

</div>
