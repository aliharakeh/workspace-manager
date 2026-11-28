//! Dynamic environment scripts: running them, caching their private results
//! and overlaying them on a config set's variables (port of `envprovider.go`,
//! `envprovider_cache.go` and the `envprovider_{unix,windows}.go` window
//! handling).

use crate::db_call;
use crate::signal::Signal;
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wm_api::types::EnvProvider;
use wm_api::{Error, Result};
use wm_db::Db;
use wm_native::{hide_window, kill_pid, merge_terminal_env};

/// A script may print at most this much.
const MAX_PROVIDER_OUTPUT: usize = 1024 * 1024;
/// How long the output pipe may stay open after the script exited
/// (`cmd.WaitDelay`).
const WAIT_DELAY: Duration = Duration::from_secs(1);

fn script_command(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The command line is passed through verbatim, as the Go code did
        // (`cmd.exe /d /s /c "<command>"`), so cmd.exe sees the user's quoting.
        let mut c = Command::new("cmd.exe");
        c.raw_arg("/d")
            .raw_arg("/s")
            .raw_arg("/c")
            .raw_arg(format!("\"{command}\""));
        c
    }
    #[cfg(not(windows))]
    {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    }
}

/// Runs the provider script in `dir` with `env` merged into the process
/// environment and returns the JSON object of strings it printed.
///
/// Fails when the script does not finish within the provider's timeout (30 s
/// by default, 1..=600), when any of `cancels` fires ("script stopped"), when
/// it exits non-zero or prints more than 1 MiB, or when the output is not a
/// single JSON object whose values are all strings.
pub(crate) fn run_env_provider(
    p: &EnvProvider,
    dir: &str,
    env: &HashMap<String, String>,
    cancels: &[&Signal],
) -> Result<HashMap<String, String>> {
    if p.command.is_empty() {
        return Ok(HashMap::new());
    }
    let timeout = if p.timeout == 0 { 30 } else { p.timeout };
    if !(1..=600).contains(&timeout) {
        return Err(Error::failed("invalid script timeout"));
    }
    let stopped = || cancels.iter().any(|c| c.is_fired());
    if stopped() {
        return Err(Error::failed("script stopped"));
    }

    let mut cmd = script_command(&p.command);
    hide_window(&mut cmd);
    if !dir.is_empty() {
        cmd.current_dir(dir);
    }
    cmd.env_clear();
    for entry in merge_terminal_env(env) {
        // Entries such as `=C:=C:\x` (Windows per-drive directories) have no
        // key a `Command` can carry.
        if let Some((k, v)) = entry.split_once('=')
            && !k.is_empty()
        {
            cmd.env(k, v);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|_| Error::failed("script failed or exceeded output limit"))?;
    let pid = i64::from(child.id());
    let mut stdout = child.stdout.take().expect("piped stdout");

    let overflow = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    {
        let overflow = overflow.clone();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if out.len() + n > MAX_PROVIDER_OUTPUT {
                            overflow.store(true, Ordering::Release);
                            return;
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                }
            }
            let _ = tx.send(out);
        });
    }

    let deadline = Instant::now() + Duration::from_secs(timeout as u64);
    let kill = |child: &mut std::process::Child| {
        let _ = kill_pid(pid);
        let _ = child.kill();
        let _ = child.wait();
    };
    let status = loop {
        if overflow.load(Ordering::Acquire) {
            kill(&mut child);
            return Err(Error::failed("script failed or exceeded output limit"));
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(_) => {
                kill(&mut child);
                return Err(Error::failed("script failed or exceeded output limit"));
            }
        }
        if stopped() {
            kill(&mut child);
            return Err(Error::failed("script stopped"));
        }
        if Instant::now() >= deadline {
            kill(&mut child);
            return Err(Error::failed(format!(
                "script timed out after {timeout} seconds"
            )));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if !status.success() {
        return Err(Error::failed("script failed or exceeded output limit"));
    }
    // A grandchild can keep the pipe open past the script's exit.
    let Ok(output) = rx.recv_timeout(WAIT_DELAY) else {
        let _ = kill_pid(pid);
        return Err(Error::failed("script failed or exceeded output limit"));
    };
    parse_provider_output(&output)
}

const NOT_OBJECT: &str = "script must return a JSON object of strings";

fn parse_provider_output(output: &[u8]) -> Result<HashMap<String, String>> {
    let mut values = serde_json::Deserializer::from_slice(output).into_iter::<serde_json::Value>();
    let object = match values.next() {
        Some(Ok(serde_json::Value::Object(o))) => o,
        _ => return Err(Error::failed(NOT_OBJECT)),
    };
    if values.next().is_some() {
        return Err(Error::failed("unexpected content after script JSON"));
    }
    let mut result = HashMap::with_capacity(object.len());
    for (key, raw) in object {
        match raw {
            serde_json::Value::String(s) => {
                result.insert(key, s);
            }
            _ => return Err(Error::failed(NOT_OBJECT)),
        }
    }
    Ok(result)
}

/// Looks up the output of a provider: `(shared, id, provider, dir, env)`.
pub(crate) type ProviderLookup<'a> = dyn FnMut(
        bool,
        i64,
        &EnvProvider,
        &str,
        &HashMap<String, String>,
    ) -> Result<HashMap<String, String>>
    + 'a;

fn no_rows() -> Error {
    Error::failed("sql: no rows in result set")
}

fn wrap(prefix: &str, e: Error) -> Error {
    Error::new(e.kind, format!("{prefix}: {}", e.message))
}

/// The environment a run starts with: the config set's variables, overlaid
/// with the shared script's output (for a linked set) and then the app
/// script's output.
pub(crate) fn resolve_run_env(
    db: &Db,
    set_id: i64,
    dir: &str,
    lookup: &mut ProviderLookup<'_>,
) -> Result<HashMap<String, String>> {
    let set = db_call(db, |q| q.get_config_set(set_id))?.ok_or_else(no_rows)?;
    let mut env = db_call(db, |q| q.env_to_record(set_id))?;
    // Shared output is a runtime overlay for apps linked to this shared set.
    if let Some(shared_id) = set.shared_set_id {
        let p = db_call(db, |q| q.env_provider(true, shared_id))?;
        if !p.command.is_empty() {
            let values = lookup(true, shared_id, &p, &p.directory, &HashMap::new())
                .map_err(|e| wrap("Shared environment", e))?;
            env.extend(values);
        }
    }
    let p = db_call(db, |q| q.env_provider(false, set_id))?;
    if !p.command.is_empty() {
        let values =
            lookup(false, set_id, &p, dir, &env).map_err(|e| wrap("App environment", e))?;
        env.extend(values);
    }
    Ok(env)
}

struct ProviderResult {
    config: EnvProvider,
    values: HashMap<String, String>,
}

#[derive(Default)]
struct Inner {
    /// Stops the script that is running, if any.
    cancel: Option<Signal>,
    results: HashMap<(bool, i64), ProviderResult>,
}

/// Retains private script results until daemon shutdown. App starts only read
/// them: a script runs when the user asks ([`EnvProviders::run`]), never as a
/// side effect of a start.
pub struct EnvProviders {
    db: Arc<Db>,
    inner: Mutex<Inner>,
    running: Mutex<()>,
}

impl EnvProviders {
    pub fn new(db: Arc<Db>) -> Self {
        EnvProviders {
            db,
            inner: Mutex::new(Inner::default()),
            running: Mutex::new(()),
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The retained result of a script, if it was run with this configuration.
    fn read(&self, shared: bool, id: i64, p: &EnvProvider) -> Result<HashMap<String, String>> {
        let inner = self.inner();
        match inner.results.get(&(shared, id)) {
            Some(r) if r.config == *p => Ok(r.values.clone()),
            _ => Err(Error::failed(
                "Run the dynamic environment script manually before starting this app",
            )),
        }
    }

    /// A copy of the last successful result of a script.
    pub fn values(&self, shared: bool, id: i64) -> HashMap<String, String> {
        self.inner()
            .results
            .get(&(shared, id))
            .map(|r| r.values.clone())
            .unwrap_or_default()
    }

    /// The environment of a run of config set `set_id` in `dir`: stored
    /// variables overlaid with the retained script results. Fails when a
    /// script has not been run (or was changed since). Blocking (database).
    pub fn resolve(&self, set_id: i64, dir: &str) -> Result<HashMap<String, String>> {
        resolve_run_env(&self.db, set_id, dir, &mut |shared, id, p, _, _| {
            self.read(shared, id, p)
        })
    }

    /// Ends the script that is running (and its child processes). Reports
    /// whether there was one. The last successful result stays as it was.
    pub fn stop(&self) -> bool {
        let cancel = self.inner().cancel.clone();
        match cancel {
            Some(c) => {
                c.fire();
                true
            }
            None => false,
        }
    }

    /// Where a shared script runs. An absolute directory is used as is. A
    /// relative or empty one is resolved against the project folder of the
    /// first app (in the workspace's order) linked to the shared set, or else
    /// of the workspace's first app.
    fn shared_dir(&self, set_id: i64, dir: &str) -> Result<String> {
        if Path::new(dir).is_absolute() {
            return Ok(dir.to_string());
        }
        let set = db_call(&self.db, |q| q.get_workspace_config_set(set_id))?.ok_or_else(no_rows)?;
        let apps = db_call(&self.db, |q| q.list_apps_by_workspace(set.workspace_id))?;
        let linked = db_call(&self.db, |q| q.list_apps_linked_to_shared_set(set_id))?;
        let mut base = String::new();
        for a in &apps {
            if a.project_path.is_empty() {
                continue;
            }
            if linked.contains(&a.id) {
                base = a.project_path.clone();
                break;
            }
            if base.is_empty() {
                base = a.project_path.clone();
            }
        }
        if base.is_empty() {
            return Err(Error::failed(
                "Set an absolute working directory: the workspace has no app folder to resolve it from",
            ));
        }
        Ok(Path::new(&base).join(dir).to_string_lossy().into_owned())
    }

    /// Runs one script and retains its result. A shared script (`shared`,
    /// `id` a workspace config set) gets the shared variables as its input; an
    /// app script (`id` an app config set) the resolved environment and the
    /// shared results (which must have been run before). Blocking until the
    /// script ends; [`stop`](Self::stop) ends it early. Only one script runs at
    /// a time.
    pub fn run(&self, shared: bool, id: i64) -> Result<()> {
        self.run_with_cancel(shared, id, &Signal::new())
    }

    /// [`run`](Self::run) that also stops when `cancel` fires (the request's
    /// context in Go).
    pub fn run_with_cancel(&self, shared: bool, id: i64, cancel: &Signal) -> Result<()> {
        let Ok(_guard) = self.running.try_lock() else {
            return Err(Error::failed(
                "A dynamic environment script is already running",
            ));
        };
        let stop = Signal::new();
        self.inner().cancel = Some(stop.clone());
        struct Clear<'a>(&'a EnvProviders);
        impl Drop for Clear<'_> {
            fn drop(&mut self) {
                self.0.inner().cancel = None;
            }
        }
        let _clear = Clear(self);
        let cancels = [&stop, cancel];

        let p = db_call(&self.db, |q| q.env_provider(shared, id))?;
        if p.command.is_empty() {
            return Err(Error::failed("No dynamic environment script configured"));
        }
        let values = if shared {
            let rows = db_call(&self.db, |q| q.list_workspace_env_vars(id))?;
            let inputs: HashMap<String, String> =
                rows.into_iter().map(|v| (v.key, v.value)).collect();
            let dir = self.shared_dir(id, &p.directory)?;
            run_env_provider(&p, &dir, &inputs, &cancels)?
        } else {
            let set = db_call(&self.db, |q| q.get_config_set(id))?.ok_or_else(no_rows)?;
            let app = db_call(&self.db, |q| q.get_app_t(set.app_id))?;
            let mut out = None;
            resolve_run_env(
                &self.db,
                id,
                &app.project_path,
                &mut |s, key, config, dir, env| {
                    if s {
                        return self.read(s, key, config);
                    }
                    if *config != p {
                        return Err(Error::failed("Script configuration changed; run it again"));
                    }
                    let v = run_env_provider(config, dir, env, &cancels)?;
                    out = Some(v.clone());
                    Ok(v)
                },
            )?;
            out.unwrap_or_default()
        };
        self.inner()
            .results
            .insert((shared, id), ProviderResult { config: p, values });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use std::fs;
    use wm_api::types::RunCommandInput;
    use wm_db::queries::CreateTemplateParams;

    fn cat(file: &str) -> String {
        if cfg!(windows) {
            format!("type {file}")
        } else {
            format!("cat {file}")
        }
    }

    /// A script that prints a JSON object built from the environment, and one
    /// that sleeps (the Go tests re-ran their own test binary for these).
    fn local_script() -> String {
        if cfg!(windows) {
            r#"echo {"LOCAL":"%TOKEN%/local","TOKEN":"app-override","new.output-key":"new","SHARED_INPUT":"%UNLINKED%"}"#.into()
        } else {
            r#"printf '{"LOCAL":"%s/local","TOKEN":"app-override","new.output-key":"new","SHARED_INPUT":"%s"}' "$TOKEN" "$UNLINKED""#.into()
        }
    }

    fn sleep_script() -> &'static str {
        if cfg!(windows) {
            "ping -n 31 127.0.0.1 >nul"
        } else {
            "sleep 30"
        }
    }

    #[test]
    fn env_provider_json() {
        let dir = tempfile::tempdir().unwrap();
        let cases: &[(&str, bool)] = &[
            (r#"{"TOKEN":"fresh"}"#, true),
            (r#"{"TOKEN":""}"#, true),
            (r#"{"TOKEN":null}"#, false),
            (r#"{"TOKEN":1}"#, false),
            (r#"{"TOKEN":"one","TOKEN":"two"}"#, true),
            (r#"{}"#, true),
            (r#"{"OTHER":"x"}"#, true),
            (r#"{"new.output-key":"x"}"#, true),
            (r#"{"TOKEN":"x"} {}"#, false),
            (r#"[]"#, false),
        ];
        for (raw, ok) in cases {
            fs::write(dir.path().join("output.json"), raw).unwrap();
            let p = EnvProvider {
                command: cat("output.json"),
                timeout: 5,
                ..Default::default()
            };
            let got = run_env_provider(&p, &dir.path().to_string_lossy(), &HashMap::new(), &[]);
            assert_eq!(got.is_ok(), *ok, "{raw}: {got:?}");
        }
        // The last duplicate key wins, as in Go.
        fs::write(
            dir.path().join("output.json"),
            r#"{"TOKEN":"one","TOKEN":"two"}"#,
        )
        .unwrap();
        let p = EnvProvider {
            command: cat("output.json"),
            timeout: 5,
            ..Default::default()
        };
        let v = run_env_provider(&p, &dir.path().to_string_lossy(), &HashMap::new(), &[]).unwrap();
        assert_eq!(v["TOKEN"], "two");
    }

    #[test]
    fn invalid_timeout_and_empty_command() {
        let p = EnvProvider {
            command: "x".into(),
            timeout: 601,
            ..Default::default()
        };
        assert_eq!(
            run_env_provider(&p, "", &HashMap::new(), &[])
                .unwrap_err()
                .message,
            "invalid script timeout"
        );
        assert!(
            run_env_provider(&EnvProvider::default(), "", &HashMap::new(), &[])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn resolve_shared_then_local() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dir_s = dir.path().to_string_lossy().into_owned();
        let app = db.with(|q| q.create_app_t(ws.id, "app", &dir_s)).unwrap();
        let set = db.with(|q| q.resolve_active(app.id)).unwrap();
        let (shared_id, var_id) = db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO workspace_config_sets(workspace_id,name) VALUES (?, 'shared')",
                    [ws.id],
                )?;
                let shared_id = c.last_insert_rowid();
                c.execute(
                    "INSERT INTO workspace_env_vars(workspace_config_set_id,key,value) VALUES (?, 'TOKEN','old')",
                    [shared_id],
                )?;
                let var_id = c.last_insert_rowid();
                c.execute(
                    "UPDATE config_sets SET shared_set_id=? WHERE id=?",
                    [shared_id, set.id],
                )?;
                c.execute(
                    "INSERT INTO env_vars(config_set_id,key,value,shared_var_id) VALUES (?, 'TOKEN','old',?)",
                    [set.id, var_id],
                )?;
                Ok((shared_id, var_id))
            })
            .unwrap();
        let _ = var_id;
        db.with(|q| q.upsert_env_var_by_key(set.id, "LOCAL", "old-local", true))
            .unwrap();
        fs::write(
            dir.path().join("shared.json"),
            r#"{"TOKEN":"fresh","UNLINKED":"shared-only"}"#,
        )
        .unwrap();
        db.with(|q| {
            q.save_env_provider(
                true,
                shared_id,
                &EnvProvider {
                    command: cat("shared.json"),
                    directory: dir_s.clone(),
                    timeout: 5,
                },
            )
        })
        .unwrap();
        db.with(|q| {
            q.save_env_provider(
                false,
                set.id,
                &EnvProvider {
                    command: local_script(),
                    timeout: 5,
                    ..Default::default()
                },
            )
        })
        .unwrap();

        let providers = EnvProviders::new(db.clone());
        assert!(
            providers.resolve(set.id, &dir_s).is_err(),
            "start must require a manual refresh"
        );
        providers.run(true, shared_id).unwrap();
        providers.run(false, set.id).unwrap();
        let env = providers.resolve(set.id, &dir_s).unwrap();
        assert_eq!(env["TOKEN"], "app-override");
        assert_eq!(env["LOCAL"], "fresh/local");
        assert_eq!(env["new.output-key"], "new");
        assert_eq!(env["SHARED_INPUT"], "shared-only");
        assert_eq!(env["UNLINKED"], "shared-only");
        assert!(
            EnvProviders::new(db.clone())
                .resolve(set.id, &dir_s)
                .is_err(),
            "new daemon instance reused private results"
        );
        let stored = db.with(|q| q.env_to_record(set.id)).unwrap();
        assert_eq!(stored["TOKEN"], "old");
        assert_eq!(stored["LOCAL"], "old-local");

        // Reload resolution gets a new shared token only after a manual run.
        fs::write(dir.path().join("shared.json"), r#"{"TOKEN":"new"}"#).unwrap();
        let env = providers.resolve(set.id, &dir_s).unwrap();
        assert_eq!(
            env["LOCAL"], "fresh/local",
            "start executed script automatically"
        );
        providers.run(true, shared_id).unwrap();
        providers.run(false, set.id).unwrap();
        let env = providers.resolve(set.id, &dir_s).unwrap();
        assert_eq!(env["LOCAL"], "new/local");

        let cancel = Signal::new();
        cancel.fire();
        let p = EnvProvider {
            command: sleep_script().into(),
            timeout: 5,
            ..Default::default()
        };
        let err = run_env_provider(&p, &dir_s, &HashMap::new(), &[&cancel]).unwrap_err();
        assert!(err.message.contains("stopped"), "cancellation: {err}");
    }

    #[test]
    fn runner_dynamic_templates_and_failure() {
        use crate::Runner;
        use base64::Engine;
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let dir_s = dir.path().to_string_lossy().into_owned();
        let app = db.with(|q| q.create_app_t(ws.id, "app", &dir_s)).unwrap();
        let set = db.with(|q| q.resolve_active(app.id)).unwrap();
        db.with(|q| q.upsert_env_var_by_key(set.id, "TOKEN", "old", true))
            .unwrap();
        let target = dir.path().join("config.txt");
        fs::write(&target, "original").unwrap();
        db.with(|q| {
            q.create_template(&CreateTemplateParams {
                config_set_id: set.id,
                file_path: "config.txt".into(),
                content: "{{TOKEN}}".into(),
                private: 0,
            })
        })
        .unwrap();
        let (script, command) = if cfg!(windows) {
            (
                "type output.json",
                "echo %TOKEN%>env.txt & copy /y config.txt rendered.txt",
            )
        } else {
            (
                "cat output.json",
                "printf '%s' \"$TOKEN\" > env.txt; cp config.txt rendered.txt",
            )
        };
        db.with(|q| {
            q.upsert_run_config(
                set.id,
                wm_api::types::KIND_BUILD,
                None,
                Some(&[RunCommandInput {
                    label: None,
                    command: command.into(),
                }]),
            )
        })
        .unwrap();
        fs::write(dir.path().join("output.json"), r#"{"TOKEN":"fresh"}"#).unwrap();
        db.with(|q| {
            q.save_env_provider(
                false,
                set.id,
                &EnvProvider {
                    command: script.into(),
                    timeout: 5,
                    ..Default::default()
                },
            )
        })
        .unwrap();
        let runner = Runner::new(db.clone(), None, None);
        runner.providers().run(false, set.id).unwrap();
        let run = || {
            runner.start(app.id, wm_api::types::KIND_BUILD).unwrap();
            wait_until(10, "run did not finish", || {
                !runner.get_status(app.id).running
            });
        };
        run();
        for file in ["env.txt", "rendered.txt"] {
            let b = fs::read_to_string(dir.path().join(file)).unwrap();
            assert_eq!(b.trim(), "fresh", "{file} did not receive resolved value");
        }
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "original",
            "template not restored"
        );
        let _ = fs::remove_file(dir.path().join("env.txt"));
        fs::write(dir.path().join("output.json"), "invalid SECRET").unwrap();
        assert!(
            runner.providers().run(false, set.id).is_err(),
            "invalid provider succeeded"
        );
        run();
        assert_eq!(
            fs::read_to_string(dir.path().join("env.txt"))
                .unwrap()
                .trim(),
            "fresh",
            "failed refresh discarded previous successful result"
        );
        // Configuration changes invalidate the retained result.
        let mut p = db.with(|q| q.env_provider(false, set.id)).unwrap();
        p.command = "invalid-command".into();
        db.with(|q| q.save_env_provider(false, set.id, &p)).unwrap();
        let _ = fs::remove_file(dir.path().join("env.txt"));
        run();
        assert!(
            !dir.path().join("env.txt").exists(),
            "app ran with result from a different provider configuration"
        );
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "original",
            "failed provider changed template"
        );
        let status = runner.get_status(app.id);
        let raw = base64::engine::general_purpose::STANDARD
            .decode(
                runner
                    .get_output(app.id, status.processes[0].command_id)
                    .data,
            )
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&raw).contains("SECRET"),
            "provider output leaked into terminal buffer"
        );
    }

    #[test]
    fn env_provider_timeout() {
        let p = EnvProvider {
            command: sleep_script().into(),
            timeout: 1,
            ..Default::default()
        };
        let start = Instant::now();
        let err = run_env_provider(
            &p,
            &std::env::temp_dir().to_string_lossy(),
            &HashMap::new(),
            &[],
        )
        .unwrap_err();
        assert!(err.message.contains("timed out"), "expected timeout: {err}");
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout did not terminate provider tree promptly"
        );
    }

    #[test]
    fn env_provider_stop() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app = db
            .with(|q| q.create_app_t(ws.id, "app", &dir.path().to_string_lossy()))
            .unwrap();
        let set = db.with(|q| q.resolve_active(app.id)).unwrap();
        db.with(|q| {
            q.save_env_provider(
                false,
                set.id,
                &EnvProvider {
                    command: sleep_script().into(),
                    timeout: 60,
                    ..Default::default()
                },
            )
        })
        .unwrap();
        let providers = Arc::new(EnvProviders::new(db.clone()));
        assert!(
            !providers.stop(),
            "Stop reported a script while none was running"
        );
        let (tx, rx) = mpsc::channel();
        {
            let providers = providers.clone();
            let id = set.id;
            std::thread::spawn(move || {
                let _ = tx.send(providers.run(false, id));
            });
        }
        wait_until(5, "script never started", || providers.stop());
        let err = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("Stop did not end the script promptly")
            .unwrap_err();
        assert!(
            err.message.contains("stopped"),
            "expected a stopped script: {err}"
        );
        assert!(
            providers.values(false, set.id).is_empty(),
            "a stopped script saved values"
        );
    }

    #[test]
    fn only_one_script_at_a_time() {
        let t = TestEnv::new();
        let providers = Arc::new(EnvProviders::new(t.db.clone()));
        let _g = providers.running.lock().unwrap();
        let err = providers.run(false, 1).unwrap_err();
        assert!(err.message.contains("already running"), "{err}");
    }
}
