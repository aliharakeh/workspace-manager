# GPUI app vs. React app: feature parity

Status: `done` = present, `partial` = present with a known difference,
`missing` = not ported. Audit of `frontend/App.tsx` and
`frontend/components/*` (without `ui/`) against `crates/wm-gui/src`.

## Shell

| Feature | Status | Notes |
|---|---|---|
| Bootstrap, error/retry, reconnect reload, `dataChanged` rules | done | `state/mod.rs` |
| Route parsing, normalization, legacy tab names | done | `route.rs` |
| Sidebar: pin, order, collapse, drag reorder, rail, menus | done | `shell/sidebar*.rs` |
| Folder drop creates apps | done | `Shell` `on_drop` |
| Search palette (filter, sections, keys) | done | Scrolls the active row into view. Items are a snapshot taken at open. |
| Theme (light/dark/system), shortcuts, recorder | done | `shortcuts.rs`, `panels/shortcuts` |
| Back/forward through route history | done | Mouse back/forward buttons only; React had browser history. |
| Workspace page: counts, start/stop all, options, logo, color, cards, reorder | done | Drag has no shadow/live reflow; no keyboard reorder on cards. |
| Workspace color picker: custom color | missing | Presets and "none" only; a non-preset color shows no selection. |
| Workspace form toasts, Enter to save | done | |
| App header: state badge/dot with tooltips, script buttons, run controls | done | Status dot is solid (no ping animation). |
| Script buttons in app header and workspace cards | done | `AppScriptButtonsView` |
| Settings dialog tabs reload when shown | done | Panels are rebuilt on tab change/open. |
| "Manage blueprints" returns to the blueprint dialog afterwards | missing | Needs an on-close hook in `ui/dialogs.rs`. |
| Export/import workspace, "from blueprint", shared config | done | `transfer/`, `panels/blueprints`, `panels/config_sets` |
| Legacy local-pins migration (`pins-migration.ts`) | n/a | The GPUI app never had browser storage. |
| Open editor button hidden when no editor | partial | Shown disabled with a tooltip. |
| Keyboard reorder of workspace cards | missing | Sidebar has Move up/down menu items. |

## App panels

| Feature | Status | Notes |
|---|---|---|
| Env: add, import, search, private, options, shared rows, unlink | done | |
| Env: link shared variables / change set | done | Opens `link_shared`; reloads on success. |
| Shared config dialog: sets, variables, options, env script editor | done | Options reuse the env options dialog (`sharedVars.update`). |
| Env import "no template" toast is a warning | done | |
| Templates: list, editor and preview with highlight (light/dark), private, reload | done | Preview is not refreshed when env vars change while open. |
| Run config: list, editor, commands, package.json, Save & run | done | Name inputs have no 128 char limit. |
| Config sets: switcher, compare, copy-into, parts picker, picker | done | Compare values are not wrapped/scrolled; "armed" replace does not disarm on blur; Escape in inline shared-config inputs closes the dialog. |
| Notes: cards, markdown, checklists, images | done | Plus paste, which React lacks. |
| Git: worktrees, branches, links, conflicts, bulk, date filter, diff | done | |
| Logs: process tabs, catch-up, live output, ready URLs | done | |
| Ports, ready-URL patterns, blueprints, notifications, shortcuts | done | |

## Terminal (`terminal.tsx`)

| Feature | Status | Notes |
|---|---|---|
| Grid rendering, colors, wide chars, selection, copy, wheel | done | React palette (zinc) is used. |
| Interactive input, bracketed paste | done | |
| Terminal query replies (cursor position etc.) | done | Forwarded to the program in interactive panes. |
| OSC 52 clipboard write (never read) | done | |
| Clickable URLs | done | Plain click opens, as in React. No hover underline. |
| Read-only pane hides the cursor | done | |
| Find in output (Ctrl+F) | missing | |
| Hover toolbar: scroll to bottom, clear | missing | |
| Double/triple click word/line selection, right-click copy | missing | |
| Scrollbar, PageUp/PageDown, mouse reporting for TUIs | missing | |
| Resize debounce (150 ms) | missing | Only changes in cols/rows are reported. |
| Font chain and 12px/1.15 metrics | partial | Consolas 13px, line height 1.3. |

## Other differences

* `AppStatusDot` has no ping animation.
* Tooltip wording of the open folder/editor buttons differs slightly.
* Ports panel does not clear its query when the tab is left (the dialog is rebuilt on open instead).
