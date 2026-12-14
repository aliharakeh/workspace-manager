-- Final schema. Single source of truth: sqlc generates Go from it and the app
-- runs it at startup (every statement is idempotent).
CREATE TABLE IF NOT EXISTS workspaces (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  name text NOT NULL,
  icon text,
  color text,
  sort_order integer DEFAULT 0 NOT NULL,
  pinned integer DEFAULT false NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL
);

CREATE TABLE IF NOT EXISTS apps (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  workspace_id integer NOT NULL,
  name text NOT NULL,
  project_path text NOT NULL,
  active_config_set_id integer,
  sort_order integer DEFAULT 0 NOT NULL,
  exclude_from_start_all integer DEFAULT 0 NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (workspace_id) REFERENCES workspaces (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_apps_workspace_id ON apps (workspace_id);

-- Shared config: env var sets a workspace owns. An app config set links to one
-- (config_sets.shared_set_id) and takes chosen variables as live rows in
-- env_vars (env_vars.shared_var_id), kept in step by the daemon's writes.
CREATE TABLE IF NOT EXISTS workspace_config_sets (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  workspace_id integer NOT NULL,
  name text NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (workspace_id) REFERENCES workspaces (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_workspace_config_sets_workspace_id ON workspace_config_sets (workspace_id);
CREATE UNIQUE INDEX IF NOT EXISTS workspace_config_sets_workspace_id_name_unique ON workspace_config_sets (workspace_id, name);

CREATE TABLE IF NOT EXISTS workspace_env_vars (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  workspace_config_set_id integer NOT NULL,
  key text NOT NULL,
  value text DEFAULT '' NOT NULL,
  private integer DEFAULT false NOT NULL,
  options text DEFAULT '[]' NOT NULL,
  selected text DEFAULT '' NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (workspace_config_set_id) REFERENCES workspace_config_sets (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_workspace_env_vars_set_id ON workspace_env_vars (workspace_config_set_id);
CREATE UNIQUE INDEX IF NOT EXISTS workspace_env_vars_set_id_key_unique ON workspace_env_vars (workspace_config_set_id, key);

CREATE TABLE IF NOT EXISTS config_sets (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  app_id integer NOT NULL,
  name text NOT NULL,
  -- The workspace config set this one takes shared variables from, if linked.
  shared_set_id integer REFERENCES workspace_config_sets (id) ON DELETE set null,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (app_id) REFERENCES apps (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_config_sets_app_id ON config_sets (app_id);
CREATE UNIQUE INDEX IF NOT EXISTS config_sets_app_id_name_unique ON config_sets (app_id, name);
CREATE INDEX IF NOT EXISTS idx_config_sets_shared_set_id ON config_sets (shared_set_id);

CREATE TABLE IF NOT EXISTS env_vars (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  config_set_id integer NOT NULL,
  key text NOT NULL,
  value text DEFAULT '' NOT NULL,
  private integer DEFAULT false NOT NULL,
  -- A variable with options is a choice: options is a JSON list of
  -- {label, value}, selected the label in use, and value always mirrors the
  -- selected option so every reader of value keeps working.
  options text DEFAULT '[]' NOT NULL,
  selected text DEFAULT '' NOT NULL,
  -- The workspace variable this row mirrors. Such a row is read-only: the
  -- daemon rewrites it whenever the workspace variable changes.
  shared_var_id integer REFERENCES workspace_env_vars (id) ON DELETE cascade,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (config_set_id) REFERENCES config_sets (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_env_vars_config_set_id ON env_vars (config_set_id);
CREATE UNIQUE INDEX IF NOT EXISTS env_vars_config_set_id_key_unique ON env_vars (config_set_id, key);
CREATE INDEX IF NOT EXISTS idx_env_vars_shared_var_id ON env_vars (shared_var_id);

CREATE TABLE IF NOT EXISTS templates (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  config_set_id integer NOT NULL,
  file_path text NOT NULL,
  content text DEFAULT '' NOT NULL,
  private integer DEFAULT false NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (config_set_id) REFERENCES config_sets (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_templates_config_set_id ON templates (config_set_id);
CREATE UNIQUE INDEX IF NOT EXISTS templates_config_set_id_file_path_unique ON templates (config_set_id, file_path);

-- A config set has setup, dev, build and prod command lists.
-- All are stored here and in run_commands.
CREATE TABLE IF NOT EXISTS run_configs (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  config_set_id integer NOT NULL,
  kind text DEFAULT 'dev' NOT NULL,
  name text DEFAULT '' NOT NULL,
  detect_ready integer DEFAULT false NOT NULL,
  mode text DEFAULT 'parallel' NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (config_set_id) REFERENCES config_sets (id) ON DELETE cascade
);

CREATE UNIQUE INDEX IF NOT EXISTS run_configs_config_set_id_kind_unique ON run_configs (config_set_id, kind);

CREATE TABLE IF NOT EXISTS run_commands (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  run_config_id integer NOT NULL,
  label text,
  command text NOT NULL,
  sort_order integer DEFAULT 0 NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (run_config_id) REFERENCES run_configs (id) ON DELETE cascade
);

CREATE INDEX IF NOT EXISTS idx_run_commands_config_id ON run_commands (run_config_id);

CREATE TABLE IF NOT EXISTS app_settings (
  key text PRIMARY KEY NOT NULL,
  value text NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL
);

CREATE TABLE IF NOT EXISTS ready_url_patterns (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  key text,
  label text NOT NULL,
  pattern text NOT NULL,
  flags text DEFAULT 'i' NOT NULL,
  sort_order integer DEFAULT 0 NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS ready_url_patterns_key_unique ON ready_url_patterns (key);

CREATE TABLE IF NOT EXISTS blueprints (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  name text NOT NULL,
  description text DEFAULT '' NOT NULL,
  create_folder integer DEFAULT true NOT NULL,
  commands text DEFAULT '[]' NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  updated_at text DEFAULT (datetime('now')) NOT NULL,
  sample_name text DEFAULT '' NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS blueprints_name_unique ON blueprints (name);

-- Paths (relative to the app's folder) that a git worktree of the app links
-- back to the app's own folder instead of having its own copy, e.g.
-- node_modules or .env. Applied before setup runs in a worktree.
CREATE TABLE IF NOT EXISTS worktree_links (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  app_id integer NOT NULL,
  path text NOT NULL,
  sort_order integer DEFAULT 0 NOT NULL,
  created_at text DEFAULT (datetime('now')) NOT NULL,
  FOREIGN KEY (app_id) REFERENCES apps (id) ON DELETE cascade
);

CREATE UNIQUE INDEX IF NOT EXISTS worktree_links_app_id_path_unique ON worktree_links (app_id, path);

CREATE TABLE IF NOT EXISTS env_providers (
  app_set_id integer UNIQUE REFERENCES config_sets(id) ON DELETE CASCADE,
  shared_set_id integer UNIQUE REFERENCES workspace_config_sets(id) ON DELETE CASCADE,
  config text NOT NULL,
  CHECK ((app_set_id IS NULL) != (shared_set_id IS NULL))
);
-- Only the latest run per app is retained, separately from terminal scrollback.
CREATE TABLE IF NOT EXISTS runner_diagnostics (
    app_id INTEGER PRIMARY KEY REFERENCES apps(id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    snapshot TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS notes (
  id integer PRIMARY KEY AUTOINCREMENT NOT NULL,
  app_id integer NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
  title text NOT NULL,
  content text NOT NULL DEFAULT '',
  items text NOT NULL DEFAULT '[]',
  image text NOT NULL DEFAULT '',
  created_at text NOT NULL DEFAULT (datetime('now')),
  updated_at text NOT NULL DEFAULT (datetime('now'))
);
CREATE INDEX IF NOT EXISTS idx_notes_app_id ON notes(app_id);
