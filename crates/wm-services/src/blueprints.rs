//! The blueprint runner (port of `blueprints.go`): creates apps from
//! blueprints by running the blueprint's shell commands in a terminal, then
//! `git init`, then registering the app.

use crate::db_call;
use crate::signal::now_millis;
use crate::terminal::{dim_line, red_line};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use wm_api::types::{BlueprintLogEvent, BlueprintRunInput, BlueprintRunResult};
use wm_api::util::blueprint::blueprint_var_re;
use wm_api::util::fs::{clean, validate_project_path};
use wm_api::{Error, Result};
use wm_db::Db;
use wm_native::{Pty, kill_pid, merge_terminal_env};

/// The message of the error a cancelled run fails with.
pub const CANCELLED_MESSAGE: &str = "Cancelled";

/// Whether a [`BlueprintRunner::run`] error is the run being cancelled.
pub fn is_cancelled(e: &Error) -> bool {
    e.message == CANCELLED_MESSAGE
}

/// Receives the run's terminal output and failure prompts.
pub type EmitFn = Arc<dyn Fn(BlueprintLogEvent) + Send + Sync>;

/// Replaces `{{app_name}}`, `{{folder_name}}` and `{{app_dir}}` in a blueprint
/// command. Values are inserted verbatim (no shell quoting); other `{{tokens}}`
/// are kept.
pub fn render_blueprint_command(command: &str, vars: &HashMap<String, String>) -> String {
    blueprint_var_re()
        .replace_all(command, |c: &regex::Captures<'_>| {
            vars.get(&c[1]).cloned().unwrap_or_default()
        })
        .into_owned()
}

/// A folder name that is valid on every platform: trimmed, non-empty, no
/// separators, reserved characters, control characters or trailing dot.
pub fn validate_folder_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::failed("Folder name is required"));
    }
    if name == "."
        || name == ".."
        || name.ends_with('.')
        || name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*'])
        || name.chars().any(|c| (c as u32) < 32)
    {
        return Err(Error::failed(format!("Folder name is not valid: {name}")));
    }
    Ok(name.to_string())
}

/// Terminal size a blueprint command starts with, until the UI reports its own.
const BLUEPRINT_COLS: i32 = 100;
const BLUEPRINT_ROWS: i32 = 24;

/// What stops a run: the user cancelled it, or something failed.
enum Stop {
    Cancelled,
    Failed(Error),
}

impl From<Error> for Stop {
    fn from(e: Error) -> Self {
        Stop::Failed(e)
    }
}

impl From<Stop> for Error {
    fn from(s: Stop) -> Self {
        match s {
            Stop::Cancelled => Error::failed(CANCELLED_MESSAGE),
            Stop::Failed(e) => e,
        }
    }
}

fn fail(msg: impl Into<String>) -> Stop {
    Stop::Failed(Error::failed(msg))
}

struct PtyState {
    /// The running command's terminal; `None` between commands.
    pty: Option<Arc<Pty>>,
    /// The size the UI last reported.
    cols: i32,
    rows: i32,
}

struct BlueprintRun {
    cancelled: AtomicBool,
    pid: AtomicI64,
    /// The UI's answer ("skip" or "abort") after a command fails.
    decision_tx: SyncSender<String>,
    decision_rx: Mutex<Receiver<String>>,
    /// The last byte shown in the terminal, to start app messages on a fresh
    /// line.
    last_byte: AtomicU32,
    pty: Mutex<PtyState>,
}

impl BlueprintRun {
    fn pty(&self) -> MutexGuard<'_, PtyState> {
        self.pty.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn answer(&self, action: &str) {
        let _ = self.decision_tx.try_send(action.to_string());
    }
}

struct Inner {
    db: Arc<Db>,
    emit: Option<EmitFn>,
    runs: Mutex<HashMap<String, Arc<BlueprintRun>>>,
}

/// Creates apps from blueprints. Cheap to clone (a handle).
#[derive(Clone)]
pub struct BlueprintRunner {
    inner: Arc<Inner>,
}

impl BlueprintRunner {
    /// `emit` receives the terminal output and "failed" prompts of every run.
    pub fn new(db: Arc<Db>, emit: Option<EmitFn>) -> BlueprintRunner {
        BlueprintRunner {
            inner: Arc::new(Inner {
                db,
                emit,
                runs: Mutex::new(HashMap::new()),
            }),
        }
    }

    fn get(&self, run_id: &str) -> Option<Arc<BlueprintRun>> {
        self.inner
            .runs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(run_id)
            .cloned()
    }

    /// Sends terminal bytes to the UI.
    fn output(&self, run_id: &str, p: &[u8]) {
        if p.is_empty() {
            return;
        }
        if let Some(run) = self.get(run_id) {
            run.last_byte
                .store(u32::from(p[p.len() - 1]), Ordering::Relaxed);
        }
        if let Some(emit) = &self.inner.emit {
            emit(BlueprintLogEvent {
                run_id: run_id.to_string(),
                stream: "data".into(),
                data: B64.encode(p),
                ts: now_millis(),
                ..Default::default()
            });
        }
    }

    /// Shows one of the app's own messages in the run's terminal. Stream
    /// "failed" also tells the UI that a command failed and waits for an
    /// answer.
    fn log(&self, run_id: &str, stream: &str, text: &str) {
        let mut line = if stream == "failed" {
            red_line(text)
        } else {
            dim_line(text)
        };
        if let Some(run) = self.get(run_id) {
            let last = run.last_byte.load(Ordering::Relaxed);
            if last != 0 && last != u32::from(b'\n') {
                let mut prefixed = b"\r\n".to_vec();
                prefixed.extend_from_slice(&line);
                line = prefixed;
            }
        }
        self.output(run_id, &line);
        if stream == "failed"
            && let Some(emit) = &self.inner.emit
        {
            emit(BlueprintLogEvent {
                run_id: run_id.to_string(),
                stream: "failed".into(),
                text: text.to_string(),
                ts: now_millis(),
                ..Default::default()
            });
        }
    }

    /// Sends keystrokes to the command a run is currently executing.
    pub fn write(&self, run_id: &str, data: &str) -> Result<()> {
        let run = self
            .get(run_id)
            .ok_or_else(|| Error::failed("Run is not active"))?;
        let state = run.pty();
        let Some(pty) = &state.pty else {
            return Err(Error::failed("No command is running"));
        };
        pty.write(data.as_bytes())
            .map(|_| ())
            .map_err(|e| Error::failed(e.to_string()))
    }

    /// Sets the size of the run's terminal. Sizes `<= 0` are ignored.
    pub fn resize(&self, run_id: &str, cols: i32, rows: i32) {
        if cols <= 0 || rows <= 0 {
            return;
        }
        if let Some(run) = self.get(run_id) {
            let mut state = run.pty();
            state.cols = cols;
            state.rows = rows;
            if let Some(pty) = &state.pty {
                let _ = pty.resize(cols, rows);
            }
        }
    }

    /// Stops the running command of a run; the run then fails as cancelled.
    pub fn cancel(&self, run_id: &str) {
        let Some(run) = self.get(run_id) else {
            return;
        };
        run.cancelled.store(true, Ordering::SeqCst);
        run.answer("abort");
        let pid = run.pid.load(Ordering::SeqCst);
        if pid > 0 {
            let _ = kill_pid(pid);
        }
    }

    /// Answers a failed command of a run: "skip" continues with the next
    /// command, anything else stops the run.
    pub fn resolve(&self, run_id: &str, action: &str) {
        if let Some(run) = self.get(run_id) {
            run.answer(action);
        }
    }

    /// Reports a failed command to the UI and blocks until it answers.
    /// `Ok` means the command should be skipped.
    fn ask_skip(
        &self,
        run_id: &str,
        run: &BlueprintRun,
        failure: &str,
    ) -> std::result::Result<(), Stop> {
        let rx = run.decision_rx.lock().unwrap_or_else(|e| e.into_inner());
        // Drop an answer left over from an earlier prompt.
        match rx.try_recv() {
            Ok(_) | Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => {}
        }
        self.log(run_id, "failed", failure);
        let choice = rx.recv().unwrap_or_else(|_| "abort".into());
        if run.cancelled.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        if choice != "skip" {
            return Err(fail(failure));
        }
        self.log(run_id, "system", "Skipped failed command, continuing");
        Ok(())
    }

    /// Runs a command on a terminal and returns its exit code.
    fn shell(
        &self,
        run_id: &str,
        run: &BlueprintRun,
        command: &str,
        cwd: &str,
    ) -> std::result::Result<i64, Stop> {
        if run.cancelled.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        let (cols, rows) = {
            let s = run.pty();
            (s.cols, s.rows)
        };
        let env = merge_terminal_env(&HashMap::new());
        let pty = Arc::new(
            Pty::start(command, cwd, Some(&env), cols, rows).map_err(|e| fail(e.to_string()))?,
        );
        run.pty().pty = Some(pty.clone());
        run.pid.store(i64::from(pty.pid()), Ordering::SeqCst);
        if run.cancelled.load(Ordering::SeqCst) {
            let _ = kill_pid(i64::from(pty.pid()));
        }
        let result = {
            let runner = self.clone();
            let run_id = run_id.to_string();
            pty.stream(move |p| runner.output(&run_id, p))
        };
        run.pty().pty = None;
        run.pid.store(0, Ordering::SeqCst);
        if run.cancelled.load(Ordering::SeqCst) {
            return Err(Stop::Cancelled);
        }
        match result {
            Ok(code) => Ok(code),
            Err(e) => Err(fail(e.to_string())),
        }
    }

    /// Runs a blueprint: validates the input, runs its commands in the new
    /// app's folder (or its parent), initializes git when the folder has no
    /// repository, and registers the app. Blocking until the run ends; a
    /// cancelled run fails with [`CANCELLED_MESSAGE`].
    pub fn run(&self, input: &BlueprintRunInput) -> Result<BlueprintRunResult> {
        self.run_inner(input).map_err(Into::into)
    }

    fn run_inner(
        &self,
        input: &BlueprintRunInput,
    ) -> std::result::Result<BlueprintRunResult, Stop> {
        let db = &self.inner.db;
        if input.run_id.trim().is_empty() {
            return Err(fail("run_id is required"));
        }
        let bp = db_call(db, |q| q.get_blueprint_t(input.blueprint_id))?;
        db_call(db, |q| q.get_workspace_t(input.workspace_id))?;
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(fail("name is required"));
        }
        let folder = validate_folder_name(&input.folder_name)?;
        let parent = validate_project_path(&input.parent_path).map_err(fail)?;
        let app_dir = clean(&parent.join(&folder));
        match fs::read_dir(&app_dir) {
            Ok(mut entries) => {
                if entries.next().is_some() {
                    return Err(fail(format!(
                        "Folder already exists and is not empty: {}",
                        app_dir.display()
                    )));
                }
            }
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(fail(format!(
                    "Cannot use folder {}: {e}",
                    app_dir.display()
                )));
            }
        }

        let app_dir_s = app_dir.to_string_lossy().into_owned();
        let vars: HashMap<String, String> = [
            ("app_name".to_string(), name.clone()),
            ("folder_name".to_string(), folder),
            ("app_dir".to_string(), app_dir_s.clone()),
        ]
        .into();
        let commands: Vec<String> = bp
            .commands
            .iter()
            .map(|c| render_blueprint_command(&c.command, &vars))
            .collect();

        let (decision_tx, decision_rx) = sync_channel(1);
        let run = Arc::new(BlueprintRun {
            cancelled: AtomicBool::new(false),
            pid: AtomicI64::new(0),
            decision_tx,
            decision_rx: Mutex::new(decision_rx),
            last_byte: AtomicU32::new(0),
            pty: Mutex::new(PtyState {
                pty: None,
                cols: BLUEPRINT_COLS,
                rows: BLUEPRINT_ROWS,
            }),
        });
        {
            let mut runs = self.inner.runs.lock().unwrap_or_else(|e| e.into_inner());
            if runs.contains_key(&input.run_id) {
                return Err(fail("Run already in progress"));
            }
            runs.insert(input.run_id.clone(), run.clone());
        }
        struct Unregister<'a>(&'a BlueprintRunner, &'a str);
        impl Drop for Unregister<'_> {
            fn drop(&mut self) {
                self.0
                    .inner
                    .runs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(self.1);
            }
        }
        let _unregister = Unregister(self, &input.run_id);
        let run_id = input.run_id.as_str();

        let parent_s = parent.to_string_lossy().into_owned();
        let mut cwd = parent_s;
        if input.create_folder {
            cwd = app_dir_s.clone();
            fs::create_dir_all(&app_dir).map_err(|e| fail(e.to_string()))?;
            self.log(run_id, "system", &format!("Created folder {app_dir_s}"));
        }
        for command in &commands {
            self.log(run_id, "system", &format!("$ {command}"));
            let failure = match self.shell(run_id, &run, command, &cwd) {
                Err(Stop::Cancelled) => return Err(Stop::Cancelled),
                Err(Stop::Failed(e)) => Some(e.message),
                Ok(0) => None,
                Ok(code) => Some(format!("Command failed with exit code {code}: {command}")),
            };
            let Some(failure) = failure else { continue };
            if !input.ask_on_error {
                return Err(fail(failure));
            }
            self.ask_skip(run_id, &run, &failure)?;
        }

        if !fs::metadata(&app_dir).is_ok_and(|m| m.is_dir()) {
            return Err(fail(format!(
                "Commands finished but the app folder was not created: {app_dir_s}"
            )));
        }

        let mut warning = String::new();
        if matches!(fs::metadata(app_dir.join(".git")), Err(e) if e.kind() == ErrorKind::NotFound) {
            self.log(run_id, "system", "$ git init");
            match self.shell(run_id, &run, "git init", &app_dir_s) {
                Err(Stop::Cancelled) => return Err(Stop::Cancelled),
                Err(Stop::Failed(_)) | Ok(1..) | Ok(..=-1) => {
                    warning =
                        "git init failed; the app was created without a git repository".into();
                    self.log(run_id, "system", &warning);
                }
                Ok(0) => {}
            }
        } else {
            self.log(
                run_id,
                "system",
                "Git repository already present, skipping git init",
            );
        }

        let app = db_call(db, |q| {
            q.create_app_t(input.workspace_id, &name, &app_dir_s)
        })?;
        self.log(run_id, "system", &format!("Created app {name}"));
        Ok(BlueprintRunResult { app, warning })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;
    use std::path::Path;
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;
    use wm_api::types::{BlueprintCommand, BlueprintInput};

    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn render_command() {
        let v = vars(&[
            ("app_name", "My App"),
            ("folder_name", "my-app"),
            ("app_dir", r"C:\p\my-app"),
        ]);
        let got = render_blueprint_command(
            r#"bun create vite {{folder_name}} && echo "{{ app_name }}" {{app_dir}} {{other}}"#,
            &v,
        );
        assert_eq!(
            got,
            r#"bun create vite my-app && echo "My App" C:\p\my-app {{other}}"#
        );
        // Values are inserted verbatim, `$` included.
        let v = vars(&[("app_name", "a$1b"), ("folder_name", ""), ("app_dir", "")]);
        assert_eq!(render_blueprint_command("{{app_name}}", &v), "a$1b");
    }

    #[test]
    fn folder_names() {
        for bad in [
            "", "  ", ".", "..", "a/b", r"a\b", "a:b", "a*", "dot.", "a\u{1}b",
        ] {
            assert!(
                validate_folder_name(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
        assert_eq!(validate_folder_name("  my-app ").unwrap(), "my-app");
    }

    fn mk_blueprint(
        db: &Db,
        n: &mut u32,
        create_folder: bool,
        cmds: &[&str],
    ) -> wm_api::types::Blueprint {
        *n += 1;
        let input = BlueprintInput {
            name: format!("bp{n}"),
            create_folder,
            commands: cmds
                .iter()
                .map(|c| BlueprintCommand {
                    label: None,
                    command: c.to_string(),
                })
                .collect(),
            ..Default::default()
        };
        db.with(|q| q.create_blueprint_t(input)).unwrap()
    }

    fn input(
        ws: i64,
        run: &str,
        bp: i64,
        name: &str,
        parent: &Path,
        folder: &str,
        create: bool,
    ) -> BlueprintRunInput {
        BlueprintRunInput {
            workspace_id: ws,
            run_id: run.into(),
            blueprint_id: bp,
            name: name.into(),
            parent_path: parent.to_string_lossy().into_owned(),
            folder_name: folder.into(),
            create_folder: create,
            ask_on_error: false,
        }
    }

    fn git_installed() -> bool {
        std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_ok()
    }

    #[test]
    fn blueprint_run() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let runner = BlueprintRunner::new(db.clone(), None);
        let mut n = 0;

        // create folder runs commands inside it, inits git, creates app
        let parent = tempfile::tempdir().unwrap();
        let bp = mk_blueprint(db, &mut n, true, &["echo hi> marker.txt"]);
        let res = runner
            .run(&input(
                ws.id,
                "r1",
                bp.id,
                "Demo",
                parent.path(),
                "demo",
                true,
            ))
            .unwrap();
        let dir = parent.path().join("demo");
        assert!(
            dir.join("marker.txt").exists(),
            "command did not run inside the app folder"
        );
        if git_installed() {
            assert!(dir.join(".git").exists(), "git init did not run");
        }
        assert!(
            res.app.name == "Demo"
                && Path::new(&res.app.project_path) == dir
                && res.app.workspace_id == ws.id,
            "unexpected app: {:?}",
            res.app
        );

        // without folder the command creates it in the parent
        let parent = tempfile::tempdir().unwrap();
        let bp = mk_blueprint(db, &mut n, false, &["mkdir {{folder_name}}"]);
        let res = runner
            .run(&input(
                ws.id,
                "r2",
                bp.id,
                "Other",
                parent.path(),
                "other",
                false,
            ))
            .unwrap();
        assert_eq!(
            Path::new(&res.app.project_path),
            parent.path().join("other")
        );

        // fails when the command never creates the folder
        let parent = tempfile::tempdir().unwrap();
        let bp = mk_blueprint(db, &mut n, false, &["echo nothing"]);
        let err = runner
            .run(&input(ws.id, "r3", bp.id, "X", parent.path(), "x", false))
            .unwrap_err();
        assert!(
            err.message.contains("not created"),
            "expected not-created error, got {err}"
        );

        // failing command keeps the folder and creates no app
        let parent = tempfile::tempdir().unwrap();
        let bp = mk_blueprint(db, &mut n, true, &["exit 3"]);
        let err = runner
            .run(&input(
                ws.id,
                "r4",
                bp.id,
                "Bad",
                parent.path(),
                "bad",
                true,
            ))
            .unwrap_err();
        assert!(
            err.message.contains("exit code 3"),
            "expected exit code error, got {err}"
        );
        assert!(parent.path().join("bad").exists(), "folder should be kept");
        let apps = db.with(|q| q.list_apps_by_workspace_t(ws.id)).unwrap();
        assert!(
            apps.iter().all(|a| a.name != "Bad"),
            "app must not be created on failure"
        );

        // one blueprint builds apps in different workspaces
        let other = db
            .with(|q| q.create_workspace_t("other", None, None))
            .unwrap();
        let bp = mk_blueprint(db, &mut n, true, &["echo hi> marker.txt"]);
        for (i, target) in [ws.id, other.id].into_iter().enumerate() {
            let parent = tempfile::tempdir().unwrap();
            let res = runner
                .run(&input(
                    target,
                    &format!("multi{i}"),
                    bp.id,
                    &format!("Multi {i}"),
                    parent.path(),
                    "multi",
                    true,
                ))
                .unwrap();
            assert_eq!(res.app.workspace_id, target);
        }

        // rejects an unknown workspace before touching disk
        let parent = tempfile::tempdir().unwrap();
        let bp = mk_blueprint(db, &mut n, true, &["echo hi"]);
        let err = runner
            .run(&input(
                9999,
                "r8",
                bp.id,
                "Ghost",
                parent.path(),
                "ghost",
                true,
            ))
            .unwrap_err();
        assert!(
            err.message.contains("Workspace not found"),
            "expected workspace error, got {err}"
        );
        assert!(
            !parent.path().join("ghost").exists(),
            "folder must not be created"
        );

        // refuses a non-empty target folder
        let parent = tempfile::tempdir().unwrap();
        let busy = parent.path().join("busy");
        fs::create_dir_all(&busy).unwrap();
        fs::write(busy.join("f.txt"), "x").unwrap();
        let bp = mk_blueprint(db, &mut n, true, &["echo hi"]);
        let err = runner
            .run(&input(
                ws.id,
                "r5",
                bp.id,
                "Busy",
                parent.path(),
                "busy",
                true,
            ))
            .unwrap_err();
        assert!(
            err.message.contains("not empty"),
            "expected not-empty error, got {err}"
        );

        // input validation
        let err = runner
            .run(&input(ws.id, " ", bp.id, "N", parent.path(), "n", true))
            .unwrap_err();
        assert_eq!(err.message, "run_id is required");
        let err = runner
            .run(&input(ws.id, "r9", bp.id, "  ", parent.path(), "n", true))
            .unwrap_err();
        assert_eq!(err.message, "name is required");
    }

    #[test]
    fn blueprint_ask_on_error() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let slot: Arc<OnceLock<BlueprintRunner>> = Arc::default();
        let answer = Arc::new(Mutex::new("skip".to_string()));
        let prompts = Arc::new(AtomicUsize::new(0));
        let runner = {
            let (slot, answer, prompts) = (slot.clone(), answer.clone(), prompts.clone());
            BlueprintRunner::new(
                db.clone(),
                Some(Arc::new(move |e: BlueprintLogEvent| {
                    if e.stream != "failed" {
                        return;
                    }
                    prompts.fetch_add(1, Ordering::SeqCst);
                    let runner = slot.get().unwrap();
                    let a = answer.lock().unwrap().clone();
                    if a == "cancel" {
                        runner.cancel(&e.run_id);
                    } else {
                        runner.resolve(&e.run_id, &a);
                    }
                })),
            )
        };
        slot.set(runner.clone()).ok();
        let mut n = 0;
        let mut run = |id: &str, cmds: &[&str]| {
            let bp = mk_blueprint(db, &mut n, true, cmds);
            let parent = tempfile::tempdir().unwrap();
            let mut inp = input(ws.id, id, bp.id, id, parent.path(), "app", true);
            inp.ask_on_error = true;
            let res = runner.run(&inp);
            (res, parent.path().join("app"), parent)
        };

        prompts.store(0, Ordering::SeqCst);
        let (res, dir, _keep) = run("skip", &["exit 3", "echo ok> after.txt"]);
        let res = res.expect("skipping should let the run finish");
        assert!(
            prompts.load(Ordering::SeqCst) == 1 && Path::new(&res.app.project_path) == dir,
            "prompts={} app={:?}",
            prompts.load(Ordering::SeqCst),
            res.app
        );
        assert!(
            dir.join("after.txt").exists(),
            "command after the skipped one did not run"
        );

        *answer.lock().unwrap() = "abort".into();
        let (res, dir, _keep) = run("abort", &["exit 3", "echo ok> after.txt"]);
        let err = res.unwrap_err();
        assert!(
            err.message.contains("exit code 3"),
            "expected exit code error, got {err}"
        );
        assert!(!dir.join("after.txt").exists(), "run must stop after abort");

        *answer.lock().unwrap() = "cancel".into();
        let (res, _, _keep) = run("cancel", &["exit 3", "echo ok> after.txt"]);
        assert!(is_cancelled(&res.unwrap_err()), "expected cancelled");
    }

    #[test]
    fn blueprint_terminal() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        // Prompts without a newline, reads a line, then writes what it got to got.txt.
        let command = if cfg!(windows) {
            "set /p ans=Your name: & call echo %^ans%> got.txt"
        } else {
            r#"printf 'Your name: '; read ans; echo "$ans" > got.txt"#
        };
        let out = Arc::new(Mutex::new(String::new()));
        let runner = {
            let out = out.clone();
            BlueprintRunner::new(
                db.clone(),
                Some(Arc::new(move |e: BlueprintLogEvent| {
                    if e.stream == "data" {
                        let raw = B64.decode(&e.data).unwrap();
                        out.lock().unwrap().push_str(&String::from_utf8_lossy(&raw));
                    }
                })),
            )
        };
        let mut n = 0;
        let bp = mk_blueprint(db, &mut n, true, &[command]);
        let parent = tempfile::tempdir().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let runner = runner.clone();
            let inp = input(ws.id, "term", bp.id, "app", parent.path(), "app", true);
            std::thread::spawn(move || {
                let _ = tx.send(runner.run(&inp));
            });
        }
        // The first match is the echoed "$ command" line; the second is the prompt.
        wait_until(10, "prompt was never shown", || {
            out.lock().unwrap().matches("Your name:").count() >= 2
        });
        runner.resize("term", 90, 20);
        runner.write("term", "bob\r").unwrap();
        rx.recv_timeout(Duration::from_secs(20))
            .expect("run did not finish after input")
            .unwrap();
        let got = fs::read_to_string(parent.path().join("app").join("got.txt")).unwrap();
        assert!(
            got.contains("bob"),
            "command did not receive the input: {got:?}"
        );
        assert!(
            runner.write("term", "late").is_err(),
            "input to a finished run must fail"
        );
    }

    #[test]
    fn blueprint_crud() {
        let t = TestEnv::new();
        let db = &t.db;
        let ws = db.with(|q| q.create_workspace_t("ws", None, None)).unwrap();
        let label = "  Install ".to_string();
        let bp = db
            .with(|q| {
                q.create_blueprint_t(BlueprintInput {
                    name: " Vite ".into(),
                    sample_name: " my-vite-app ".into(),
                    create_folder: true,
                    commands: vec![
                        BlueprintCommand {
                            label: Some(label.clone()),
                            command: " bun install ".into(),
                        },
                        BlueprintCommand {
                            label: None,
                            command: "  ".into(),
                        },
                    ],
                    ..Default::default()
                })
            })
            .unwrap();
        assert!(
            bp.name == "Vite"
                && bp.commands.len() == 1
                && bp.commands[0].command == "bun install"
                && bp.commands[0].label.as_deref() == Some("Install")
                && bp.create_folder,
            "not normalised: {bp:?}"
        );
        assert_eq!(
            bp.sample_name, "my-vite-app",
            "sample name not stored trimmed"
        );
        let bp = db
            .with(|q| {
                q.update_blueprint_t(
                    bp.id,
                    BlueprintInput {
                        name: "Vite".into(),
                        sample_name: "other-app".into(),
                        create_folder: true,
                        ..Default::default()
                    },
                )
            })
            .unwrap();
        assert_eq!(bp.sample_name, "other-app");
        assert!(
            db.with(|q| q.create_blueprint_t(BlueprintInput {
                name: "Vite".into(),
                ..Default::default()
            }))
            .is_err(),
            "duplicate name should fail"
        );
        // Blueprints are global: they outlive any workspace.
        db.with(|q| q.delete_workspace(ws.id)).unwrap();
        db.with(|q| q.get_blueprint_t(bp.id))
            .expect("blueprint should survive workspace deletion");
        let list = db.with(|q| q.list_blueprints_t()).unwrap();
        assert_eq!(list.len(), 1, "expected the one global blueprint");
        assert_eq!(db.with(|q| q.delete_blueprint(bp.id)).unwrap(), 1);
    }
}
