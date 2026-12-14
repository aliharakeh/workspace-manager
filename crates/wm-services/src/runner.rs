//! The runner (port of `runner.go`): one PTY session per app running a named
//! run configuration, with ready-URL and idle detection, diagnostics and
//! template apply/restore around the run.
//!
//! Threads, not async: each started session gets a thread of its own (plus one
//! per parallel command, one reader thread per PTY, an idle watcher and the
//! diagnostics saver). The public methods are blocking calls that return
//! quickly; see the crate docs.

use crate::db_call;
use crate::diagnostics::RunDiagnostics;
use crate::envprovider::EnvProviders;
use crate::notifier::*;
use crate::readyurl::match_ready_url;
use crate::signal::{Signal, mono_ms, now_millis, now_nanos};
use crate::templates::{apply_templates_with_env, restore_templates};
use crate::terminal::{LineTap, TermBuffer, dim_line};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use wm_api::types::{
    ConfigSet, EnvVar, KIND_BUILD, KIND_DEV, KIND_SETUP, LogEvent, ProcessState, RunCommand,
    RunOverrides, RunnerOutput, StatusEvent,
};
use wm_api::{Error, Result};
use wm_db::Db;
use wm_native::{DEFAULT_PTY_COLS, DEFAULT_PTY_ROWS, Pty, kill_pid, merge_terminal_env};

/// What the runner pushes: terminal output (`LogEvent`) or a state change
/// (`StatusEvent`). Serializes as the bare payload (the `type` field inside
/// tells them apart), as the Go code sent them.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum RunnerEvent {
    Log(LogEvent),
    Status(StatusEvent),
}

/// `broadcast(app_id, event)`: called for every event of every app.
pub type Broadcast = Arc<dyn Fn(i64, RunnerEvent) + Send + Sync>;
/// `notify(title, body)`: shows an OS notification (already filtered by the
/// notification settings).
pub type NotifyFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Default)]
pub(crate) struct SessionState {
    pub app_name: String,
    pub processes: Vec<ProcessState>,
    pub children: HashMap<i64, Arc<Pty>>,
    pub running: bool,
    pub abort_sequential: bool,
    /// A manual stop marks the session so no "finished" notification is sent.
    pub user_stopped: bool,
    /// Set on spawn/template failure or a non-zero exit.
    pub had_error: bool,
    pub ready_notified: bool,
    pub idle_notified: bool,
}

pub(crate) struct Session {
    pub id: String,
    pub app_id: i64,
    pub kind: String,
    pub config_name: String,
    pub detect_ready: bool,
    /// Where commands run and templates are applied: the app's project path, or
    /// the matching folder of a git worktree (then `worktree` is its root).
    pub dir: String,
    pub worktree: String,
    /// The config set the session runs with (env, templates, commands).
    pub set_id: i64,
    pub explicit_set: bool,
    pub mode: String,
    pub commands: Vec<RunCommand>,
    /// The temporary changes the session was started with (kept for reload).
    pub overrides: Option<RunOverrides>,
    /// The resolved temporary variables, layered last over the environment.
    pub env_overrides: HashMap<String, String>,
    /// Fires when the session is stopped or over (Go's `ctx`).
    pub done: Signal,
    /// Stops the idle watcher.
    pub idle_done: Signal,
    /// Refreshed on every chunk of output so the idle countdown only runs once
    /// the terminal goes quiet (milliseconds, see `mono_ms`).
    pub last_log_at: AtomicU64,
    pub state: Mutex<SessionState>,
    /// Whether the templates were put back; held while doing it so a stop and
    /// the end of the run never restore twice at once.
    pub restore: Mutex<bool>,
    /// The recent terminal output of each command, for a UI that opens after
    /// the command started.
    pub outputs: Mutex<HashMap<i64, Arc<Mutex<TermBuffer>>>>,
    pub diagnostics: Option<Arc<RunDiagnostics>>,
    /// See [`Session::gate`].
    pub gate: Mutex<()>,
}

impl Session {
    pub(crate) fn state(&self) -> MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The output buffer of a command (created on first use). Its own lock
    /// also orders the command's events.
    fn output(&self, command_id: i64) -> Arc<Mutex<TermBuffer>> {
        self.outputs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(command_id)
            .or_default()
            .clone()
    }

    /// Serializes what must not interleave with a stop of this session:
    /// template apply, a PTY start and the stop collecting the children.
    fn gate(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Names what the session executes, for notifications.
    fn subject(&self) -> String {
        let name = self.state().app_name.clone();
        if self.config_name.is_empty() {
            name
        } else {
            format!("{name} \u{2014} {}", self.config_name)
        }
    }

    fn first_command_id(&self) -> i64 {
        self.state().processes.first().map_or(0, |p| p.command_id)
    }

    fn diag(&self) -> Option<&RunDiagnostics> {
        self.diagnostics.as_deref()
    }

    /// A session without commands, for the diagnostics tests.
    #[cfg(test)]
    pub(crate) fn bare(app_id: i64, id: &str, set_id: i64, kind: &str) -> Session {
        Session {
            id: id.into(),
            app_id,
            kind: kind.into(),
            config_name: String::new(),
            detect_ready: false,
            dir: String::new(),
            worktree: String::new(),
            set_id,
            explicit_set: false,
            mode: String::new(),
            commands: Vec::new(),
            overrides: None,
            env_overrides: HashMap::new(),
            done: Signal::new(),
            idle_done: Signal::new(),
            last_log_at: AtomicU64::new(0),
            state: Mutex::new(SessionState::default()),
            restore: Mutex::new(false),
            outputs: Mutex::new(HashMap::new()),
            diagnostics: None,
            gate: Mutex::new(()),
        }
    }
}

struct Shared {
    sessions: HashMap<i64, Arc<Session>>,
    /// The size the UI last reported; new commands start there.
    cols: i32,
    rows: i32,
}

struct Inner {
    providers: Arc<EnvProviders>,
    db: Arc<Db>,
    broadcast: Option<Broadcast>,
    notify: Option<NotifyFn>,
    shared: Mutex<Shared>,
    /// One per app that was started or stopped (see `app_lock`).
    app_locks: Mutex<HashMap<i64, Arc<Mutex<()>>>>,
}

/// Runs apps. Cheap to clone (a handle); all clones share the sessions.
#[derive(Clone)]
pub struct Runner {
    inner: Arc<Inner>,
}

impl Runner {
    /// `broadcast` receives every event of every app; `notify` shows OS
    /// notifications. Either may be `None`.
    pub fn new(db: Arc<Db>, broadcast: Option<Broadcast>, notify: Option<NotifyFn>) -> Runner {
        Runner {
            inner: Arc::new(Inner {
                providers: Arc::new(EnvProviders::new(db.clone())),
                db,
                broadcast,
                notify,
                shared: Mutex::new(Shared {
                    sessions: HashMap::new(),
                    cols: DEFAULT_PTY_COLS,
                    rows: DEFAULT_PTY_ROWS,
                }),
                app_locks: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The dynamic environment scripts (Go: the `Providers` field).
    pub fn providers(&self) -> &Arc<EnvProviders> {
        &self.inner.providers
    }

    pub(crate) fn db(&self) -> &Db {
        &self.inner.db
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.inner.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The lock that makes starts and stops of one app take turns.
    fn app_lock(&self, app_id: i64) -> Arc<Mutex<()>> {
        self.inner
            .app_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(app_id)
            .or_default()
            .clone()
    }

    pub(crate) fn session_diagnostics(&self, app_id: i64) -> Option<Arc<RunDiagnostics>> {
        self.shared()
            .sessions
            .get(&app_id)
            .and_then(|s| s.diagnostics.clone())
    }

    #[cfg(test)]
    pub(crate) fn insert_session(&self, s: Arc<Session>) {
        self.shared().sessions.insert(s.app_id, s);
    }

    fn emit(&self, s: &Session, event: RunnerEvent) {
        if let Some(b) = &self.inner.broadcast {
            b(s.app_id, event);
        }
    }

    /// Records a chunk of a command's terminal output and sends it to the UI.
    pub(crate) fn emit_output(&self, s: &Session, command_id: i64, p: &[u8]) {
        if p.is_empty() {
            return;
        }
        let buf = s.output(command_id);
        let mut buf = buf.lock().unwrap_or_else(|e| e.into_inner());
        self.send_log(s, command_id, &mut buf, p);
    }

    /// Appends `p` to the command's buffer and sends it. Callers hold the
    /// buffer's lock until the event is sent, so the events of one command
    /// leave in offset order (a UI drops a chunk that arrives after a later
    /// offset).
    fn send_log(&self, s: &Session, command_id: i64, buf: &mut TermBuffer, p: &[u8]) {
        let offset = buf.add(p);
        self.emit(
            s,
            RunnerEvent::Log(LogEvent {
                event_type: "log".into(),
                app_id: s.app_id,
                command_id,
                offset,
                data: B64.encode(p),
                ts: now_millis(),
            }),
        );
    }

    fn status_event(&self, s: &Session, err_msg: &str) -> StatusEvent {
        let st = s.state();
        let processes = st.processes.clone();
        let mut ev = StatusEvent {
            event_type: "status".into(),
            session_id: s.id.clone(),
            app_id: s.app_id,
            kind: s.kind.clone(),
            config_name: s.config_name.clone(),
            detect_ready: s.detect_ready,
            worktree: s.worktree.clone(),
            config_set_id: s.set_id,
            running: st.running,
            processes,
            ts: now_millis(),
            temporary: s.overrides.is_some(),
            overridden_keys: overridden_keys(s),
            ..Default::default()
        };
        if !err_msg.is_empty() {
            ev.error = err_msg.to_string();
        } else if st.had_error {
            ev.error = "Run failed; inspect diagnostics for details".into();
        }
        ev
    }

    fn emit_status(&self, s: &Session) {
        let ev = self.status_event(s, "");
        self.emit(s, RunnerEvent::Status(ev));
    }

    /// Writes one of the app's own messages (dimmed) into a command's
    /// terminal, on a fresh line.
    fn system_log(&self, s: &Session, command_id: i64, text: &str) {
        let mut line = dim_line(text);
        let buf = s.output(command_id);
        let mut buf = buf.lock().unwrap_or_else(|e| e.into_inner());
        if buf.total > 0 && buf.last_byte != b'\n' {
            let mut prefixed = b"\r\n".to_vec();
            prefixed.extend_from_slice(&line);
            line = prefixed;
        }
        self.send_log(s, command_id, &mut buf, &line);
    }

    fn maybe_notify(&self, kind: &str, title: &str, body: &str) {
        let Some(notify) = &self.inner.notify else {
            return;
        };
        let Ok(settings) = db_call(self.db(), |q| q.settings_map()) else {
            return;
        };
        if !notify_enabled(&settings, kind) {
            return;
        }
        notify(title, body);
    }

    /// Passes the plain-text lines of a command's output to diagnostics and,
    /// for a configuration that detects readiness, to ready-URL detection.
    /// URL detection keeps running after the first URL: later ones are added
    /// to the process too.
    fn scan_lines(
        &self,
        s: &Session,
        command_id: i64,
        lines: &[String],
        truncated: bool,
        end: bool,
    ) {
        if let Some(d) = s.diag() {
            d.feed_lines(command_id, lines, truncated, end);
        }
        if !s.detect_ready || lines.is_empty() {
            return;
        }
        for line in lines {
            self.note_ready_url(s, command_id, line);
        }
    }

    fn note_ready_url(&self, s: &Session, command_id: i64, line: &str) {
        if !s.state().running || !s.detect_ready {
            return;
        }
        let Some(m) = match_ready_url(self.db(), line) else {
            return;
        };
        {
            let mut st = s.state();
            let Some(p) = st.processes.iter_mut().find(|p| p.command_id == command_id) else {
                return;
            };
            if p.urls.contains(&m.url) {
                return;
            }
            p.urls.push(m.url.clone());
        }
        self.system_log(
            s,
            command_id,
            &format!("Detected URL ({}): {}", m.label, m.url),
        );
        let first_ready = {
            let mut st = s.state();
            let first = !st.ready_notified;
            st.ready_notified = true;
            first.then(|| st.app_name.clone())
        };
        if let Some(app_name) = first_ready {
            s.idle_done.fire();
            self.maybe_notify(NOTIFY_READY, &format!("{app_name} is running"), &m.url);
        }
        self.emit_status(s);
    }

    fn clear_ready_urls(s: &Session) {
        for p in &mut s.state().processes {
            p.urls = Vec::new();
        }
    }

    /// The fallback for apps whose logs never match a ready-URL pattern: it
    /// assumes the app is running once no new output has arrived for the idle
    /// delay. Every output chunk refreshes `last_log_at`, so the clock only
    /// advances after the output goes quiet. The watcher exits on ready, idle
    /// or stop.
    fn start_idle_watcher(&self, s: &Arc<Session>) {
        let secs = db_call(self.db(), |q| q.settings_map())
            .map(|m| idle_seconds(&m))
            .unwrap_or(DEFAULT_IDLE_SECONDS);
        let window = secs as u64 * 1000;
        s.last_log_at.store(mono_ms(), Ordering::Relaxed);
        let runner = self.clone();
        let s = s.clone();
        std::thread::spawn(move || {
            loop {
                if s.idle_done.wait_timeout(Duration::from_secs(1)) {
                    return;
                }
                {
                    let st = s.state();
                    if st.ready_notified || st.idle_notified {
                        return;
                    }
                }
                let quiet = mono_ms().saturating_sub(s.last_log_at.load(Ordering::Relaxed));
                if quiet < window {
                    continue;
                }
                let app_name = {
                    let mut st = s.state();
                    st.idle_notified = true;
                    st.app_name.clone()
                };
                runner.system_log(
                    &s,
                    s.first_command_id(),
                    "No output for a while \u{2014} assuming the app is running",
                );
                runner.maybe_notify(
                    NOTIFY_IDLE,
                    &format!("{app_name} is running"),
                    "No output for a while \u{2014} assuming it is running",
                );
                return;
            }
        });
    }

    /// Runs one command on a PTY and returns its exit code (1 when it could
    /// not start or was killed).
    fn spawn_command(&self, s: &Arc<Session>, cmd: &RunCommand, cwd: &str, env: &[String]) -> i64 {
        if !s.state().processes.iter().any(|p| p.command_id == cmd.id) {
            return 1;
        }
        let set_proc = |f: &dyn Fn(&mut ProcessState)| {
            if let Some(p) = s
                .state()
                .processes
                .iter_mut()
                .find(|p| p.command_id == cmd.id)
            {
                f(p);
            }
        };
        let fail = |err: String| -> i64 {
            if let Some(d) = s.diag() {
                d.failure(cmd.id, &format!("Failed to start: {err}"));
            }
            {
                let mut st = s.state();
                st.had_error = true;
                if let Some(p) = st.processes.iter_mut().find(|p| p.command_id == cmd.id) {
                    p.status = "error".into();
                    p.exit_code = Some(1);
                }
            }
            self.system_log(s, cmd.id, &format!("Failed to start: {err}"));
            self.maybe_notify(
                NOTIFY_ERROR,
                &format!("{} failed to start", s.subject()),
                &err,
            );
            self.emit_status(s);
            1
        };
        set_proc(&|p| p.status = "running".into());
        self.emit_status(s);
        self.system_log(s, cmd.id, &format!("$ {}", cmd.command));

        let pty = {
            // The gate keeps a stop from collecting the children between the
            // check and the insert; other apps are not held up.
            let g = s.gate();
            if s.done.is_fired() {
                return 1;
            }
            let (cols, rows) = {
                let sh = self.shared();
                (sh.cols, sh.rows)
            };
            match Pty::start(&cmd.command, cwd, Some(env), cols, rows) {
                Err(e) => {
                    drop(g);
                    return fail(e.to_string());
                }
                Ok(pty) => {
                    let pty = Arc::new(pty);
                    let pid = i64::from(pty.pid());
                    let mut st = s.state();
                    if let Some(p) = st.processes.iter_mut().find(|p| p.command_id == cmd.id) {
                        p.pid = Some(pid);
                    }
                    st.children.insert(cmd.id, pty.clone());
                    pty
                }
            }
        };
        self.emit_status(s);

        // The commands' output is only watched, never answered: the UI shows
        // it read-only, so nothing is ever written to the terminal's input.
        // One line splitter feeds both diagnostics and ready-URL detection.
        // It keeps the start of an oversized line, as diagnostics need.
        let tap = Arc::new(Mutex::new(LineTap::keeping_start()));
        let result = {
            let runner = self.clone();
            let s = s.clone();
            let tap = tap.clone();
            let id = cmd.id;
            pty.stream(move |p| {
                s.last_log_at.store(mono_ms(), Ordering::Relaxed);
                runner.emit_output(&s, id, p);
                let (lines, truncated) = {
                    let mut tap = tap.lock().unwrap_or_else(|e| e.into_inner());
                    let lines = tap.feed(p);
                    (lines, std::mem::take(&mut tap.truncated))
                };
                runner.scan_lines(&s, id, &lines, truncated, false);
            })
        };
        let (rest, truncated) = {
            let mut tap = tap.lock().unwrap_or_else(|e| e.into_inner());
            (tap.flush(), std::mem::take(&mut tap.truncated))
        };
        self.scan_lines(s, cmd.id, &rest, truncated, true);

        {
            let _g = s.gate();
            s.state().children.remove(&cmd.id);
        }

        let killed = s
            .state()
            .processes
            .iter()
            .any(|p| p.command_id == cmd.id && p.status == "killed");
        if killed {
            self.emit_status(s);
            return 1;
        }
        let exit_code = result.unwrap_or(1);
        set_proc(&|p| p.exit_code = Some(exit_code));
        if exit_code == 0 {
            set_proc(&|p| p.status = "exited".into());
            self.system_log(s, cmd.id, &format!("Process exited with code {exit_code}"));
        } else {
            let label = {
                let mut st = s.state();
                st.had_error = true;
                let mut label = String::new();
                if let Some(p) = st.processes.iter_mut().find(|p| p.command_id == cmd.id) {
                    p.status = "error".into();
                    label = p.label.clone();
                }
                label
            };
            if let Some(d) = s.diag() {
                d.failure(cmd.id, &format!("Process failed with code {exit_code}"));
            }
            self.system_log(s, cmd.id, &format!("Process failed with code {exit_code}"));
            self.maybe_notify(
                NOTIFY_ERROR,
                &format!("{} failed", s.subject()),
                &format!("{label} exited with code {exit_code}"),
            );
        }
        self.emit_status(s);
        exit_code
    }

    /// Puts the templates back once (the first of a stop and the end of the
    /// run does it); `message` is logged when it did.
    fn restore_once(&self, s: &Session, message: &str) {
        let mut restored = s.restore.lock().unwrap_or_else(|e| e.into_inner());
        if *restored {
            return;
        }
        if let Err(e) = restore_templates(self.db(), s.app_id, s.set_id, &s.dir, &s.id) {
            s.state().had_error = true;
            if let Some(d) = s.diag() {
                d.failure(
                    s.first_command_id(),
                    &format!("Template restore failed: {}", e.message),
                );
            }
        }
        *restored = true;
        let id = s.first_command_id();
        self.system_log(s, id, message);
    }

    fn run_session(&self, s: Arc<Session>) {
        self.run_session_inner(&s);
        s.done.fire();
        if let Some(d) = s.diag() {
            d.persist();
        }
    }

    fn run_session_inner(&self, s: &Arc<Session>) {
        let app = match db_call(self.db(), |q| q.get_app_t(s.app_id)) {
            Ok(app) => app,
            Err(e) => {
                s.state().running = false;
                if !s.done.is_fired() {
                    s.state().had_error = true;
                    if let Some(d) = s.diag() {
                        d.failure(0, &format!("App not found: {}", e.message));
                    }
                }
                let ev = self.status_event(s, "App not found");
                self.emit(s, RunnerEvent::Status(ev));
                return;
            }
        };
        s.state().app_name = app.name;
        let first = s.first_command_id();
        self.system_log(s, first, "Resolving environment");
        let resolved = self.inner.providers.resolve(s.set_id, &s.dir);
        let (env_map, err) = {
            // A stop either comes first (nothing is applied) or waits for
            // the apply to finish and then restores.
            let g = s.gate();
            if s.done.is_fired() {
                return;
            }
            let out = match resolved {
                Ok(mut env) => {
                    // Temporary run changes win over the set and its scripts.
                    env.extend(s.env_overrides.clone());
                    match apply_templates_with_env(
                        self.db(),
                        s.app_id,
                        s.set_id,
                        &s.dir,
                        &s.id,
                        &env,
                    ) {
                        Ok(()) => (env, None),
                        Err(e) => (env, Some(e)),
                    }
                }
                Err(e) => (HashMap::new(), Some(e)),
            };
            drop(g);
            out
        };
        if let Some(e) = err {
            let msg = e.message;
            {
                let mut st = s.state();
                st.running = false;
                st.had_error = true;
            }
            if let Some(d) = s.diag() {
                d.failure(0, &format!("Environment or template apply failed: {msg}"));
            }
            self.system_log(s, first, &format!("Template apply failed: {msg}"));
            self.maybe_notify(
                NOTIFY_ERROR,
                &format!("{} failed to start", s.subject()),
                &msg,
            );
            let ev = self.status_event(s, &format!("Template apply failed: {msg}"));
            self.emit(s, RunnerEvent::Status(ev));
            return;
        }
        self.system_log(s, first, "Templates applied");

        let env = merge_terminal_env(&env_map);

        // Serving commands wait for readiness; build and setup just end.
        if s.detect_ready {
            self.start_idle_watcher(s);
        }

        if s.mode == "parallel" {
            std::thread::scope(|scope| {
                for c in &s.commands {
                    scope.spawn(|| self.spawn_command(s, c, &s.dir, &env));
                }
            });
        } else {
            for c in &s.commands {
                if s.state().abort_sequential {
                    break;
                }
                let code = self.spawn_command(s, c, &s.dir, &env);
                if code != 0 {
                    self.system_log(
                        s,
                        c.id,
                        &format!("Sequential {} stopped due to non-zero exit", s.kind),
                    );
                    break;
                }
            }
        }

        // The end of the run. `running` only turns false once the templates are
        // back (Go cleared it first), so that "not running" always means the
        // files are restored and a new start cannot overlap the restore.
        s.idle_done.fire();
        Self::clear_ready_urls(s);
        self.restore_once(s, "Original files restored");
        s.state().running = false;
        let (user_stopped, had_error) = {
            let st = s.state();
            (st.user_stopped, st.had_error)
        };
        if !user_stopped && !had_error {
            self.maybe_notify(NOTIFY_FINISHED, &format!("{} finished", s.subject()), "");
        }
        self.emit_status(s);
    }

    fn create_session(
        &self,
        app_id: i64,
        kind: &str,
        dir: &str,
        worktree: &str,
        set_id: i64,
        overrides: Option<&RunOverrides>,
    ) -> Result<SessionSpec> {
        let db = self.db();
        let (dir, worktree) = if dir.is_empty() {
            let app = db_call(db, |q| q.get_app_t(app_id))?;
            (app.project_path, String::new())
        } else {
            (dir.to_string(), worktree.to_string())
        };
        let set: ConfigSet = if set_id == 0 {
            db_call(db, |q| q.resolve_active(app_id))?
        } else {
            let set = db_call(db, |q| q.get_config_set_t(set_id))?;
            if set.app_id != app_id {
                return Err(Error::failed("Config set not found"));
            }
            set
        };
        let config = db_call(db, |q| q.get_run_config_by_config_set_t(set.id, kind))?;
        let temp_commands = overrides.and_then(|o| o.commands.as_ref());
        let config = match (config, temp_commands) {
            (config, Some(temp)) => temporary_config(config, kind, temp)?,
            (Some(c), None) if !c.commands.is_empty() => c,
            _ => return Err(Error::failed(format!("No {kind} commands configured"))),
        };
        let env_overrides = match overrides {
            Some(o) => {
                let vars = db_call(db, |q| q.list_env_vars_t(set.id))?;
                resolve_var_overrides(&set.name, &vars, o)?
            }
            None => HashMap::new(),
        };
        let processes = config
            .commands
            .iter()
            .map(|cmd| ProcessState {
                command_id: cmd.id,
                label: match &cmd.label {
                    Some(l) if !l.is_empty() => l.clone(),
                    _ => cmd.command.clone(),
                },
                command: cmd.command.clone(),
                status: "pending".into(),
                urls: Vec::new(),
                ..Default::default()
            })
            .collect();
        Ok(SessionSpec {
            id: format!("{app_id}-{}", now_nanos()),
            kind: kind.to_string(),
            config_name: config.name,
            detect_ready: config.detect_ready,
            dir,
            worktree,
            set_id: set.id,
            explicit_set: set_id != 0,
            mode: config.mode,
            commands: config.commands,
            processes,
            overrides: overrides.cloned(),
            env_overrides,
        })
    }

    /// The app's current status (an empty, not running one when it never ran).
    pub fn get_status(&self, app_id: i64) -> StatusEvent {
        let s = self.shared().sessions.get(&app_id).cloned();
        match s {
            Some(s) => self.status_event(&s, ""),
            None => StatusEvent {
                event_type: "status".into(),
                app_id,
                processes: Vec::new(),
                ts: now_millis(),
                ..Default::default()
            },
        }
    }

    /// The recent terminal output of one command of the app's current session.
    pub fn get_output(&self, app_id: i64, command_id: i64) -> RunnerOutput {
        let s = self.shared().sessions.get(&app_id).cloned();
        let Some(s) = s else {
            return RunnerOutput::default();
        };
        let buf = s
            .outputs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&command_id)
            .cloned();
        let Some(buf) = buf else {
            return RunnerOutput {
                session_id: s.id.clone(),
                ..Default::default()
            };
        };
        // Copy under the lock, encode after: output keeps flowing meanwhile.
        let (data, end) = {
            let b = buf.lock().unwrap_or_else(|e| e.into_inner());
            (b.snapshot(), b.total)
        };
        RunnerOutput {
            session_id: s.id.clone(),
            data: B64.encode(data),
            end,
        }
    }

    /// Sets the terminal size of a command; later commands start at that size
    /// too. Sizes `<= 0` are ignored.
    pub fn resize(&self, app_id: i64, command_id: i64, cols: i32, rows: i32) {
        if cols <= 0 || rows <= 0 {
            return;
        }
        let child = {
            let mut g = self.shared();
            g.cols = cols;
            g.rows = rows;
            g.sessions
                .get(&app_id)
                .and_then(|s| s.state().children.get(&command_id).cloned())
        };
        if let Some(child) = child {
            let _ = child.resize(cols, rows);
        }
    }

    /// Runs the app's run configuration `kind` (`dev`, `prod`, `build`,
    /// `setup` or a custom key). An app has one session at a time because all
    /// apply and restore the templates, so this fails (conflict) while any
    /// kind is still going.
    pub fn start(&self, app_id: i64, kind: &str) -> Result<StatusEvent> {
        self.start_in(app_id, kind, "", "", 0)
    }

    /// [`start`](Self::start) in another folder and/or with another config
    /// set: `dir` is the app's folder inside the git worktree whose root is
    /// `worktree` (both empty: the app's project path), `set_id` one of the
    /// app's config sets (0: its active set).
    pub fn start_in(
        &self,
        app_id: i64,
        kind: &str,
        dir: &str,
        worktree: &str,
        set_id: i64,
    ) -> Result<StatusEvent> {
        self.start_with(app_id, kind, dir, worktree, set_id, None)
    }

    /// [`start_in`](Self::start_in) with temporary changes: `overrides` are
    /// layered over the config set for this run only and never stored. An
    /// empty `RunOverrides` counts as none.
    pub fn start_with(
        &self,
        app_id: i64,
        kind: &str,
        dir: &str,
        worktree: &str,
        set_id: i64,
        overrides: Option<RunOverrides>,
    ) -> Result<StatusEvent> {
        let overrides = overrides.filter(|o| !o.is_empty());
        db_call(self.db(), |q| q.get_app_t(app_id))?;
        let s = {
            // Starts and stops of one app take turns; other apps and the
            // status/output/resize calls only wait for the brief map lookups.
            let app_lock = self.app_lock(app_id);
            let _app = app_lock.lock().unwrap_or_else(|e| e.into_inner());
            let existing = self.shared().sessions.get(&app_id).cloned();
            if let Some(existing) = existing
                && existing.state().running
            {
                return Err(match existing.kind.as_str() {
                    KIND_BUILD => Error::conflict("App is already building"),
                    KIND_SETUP => Error::conflict("App is already being set up"),
                    _ => Error::conflict("App is already running"),
                });
            }
            let spec =
                self.create_session(app_id, kind, dir, worktree, set_id, overrides.as_ref())?;
            let diagnostics = RunDiagnostics::new(
                self.inner.db.clone(),
                app_id,
                &spec.id,
                spec.set_id,
                &spec.kind,
            )?;
            let s = Arc::new(spec.into_session(app_id, diagnostics));
            self.shared().sessions.insert(app_id, s.clone());
            s
        };
        self.emit_status(&s);
        if let Some(d) = s.diagnostics.clone() {
            let done = s.done.clone();
            std::thread::spawn(move || d.persist_loop(&done));
        }
        {
            let runner = self.clone();
            let s = s.clone();
            std::thread::spawn(move || runner.run_session(s));
        }
        Ok(self.status_event(&s, ""))
    }

    /// Stops the app's session: kills its processes (and their children) and
    /// puts the templates back. Blocking until that is done.
    pub fn stop(&self, app_id: i64) -> Result<StatusEvent> {
        // Held to the end, so a start of the same app waits for the restore.
        let app_lock = self.app_lock(app_id);
        let _app = app_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (s, children) = {
            let Some(s) = self.shared().sessions.get(&app_id).cloned() else {
                return Err(Error::not_found("No active session"));
            };
            let _gate = s.gate();
            s.done.fire();
            let children: Vec<Arc<Pty>> = {
                let mut st = s.state();
                st.abort_sequential = true;
                st.running = false;
                st.user_stopped = true;
                s.idle_done.fire();
                for p in &mut st.processes {
                    p.urls = Vec::new();
                    if p.status == "running" {
                        p.status = "killed".into();
                    }
                }
                std::mem::take(&mut st.children).into_values().collect()
            };
            drop(_gate);
            (s, children)
        };
        self.emit_status(&s);
        // Each kill spawns `taskkill` (or walks the tree): run them together.
        std::thread::scope(|scope| {
            for c in &children {
                scope.spawn(move || kill_pid(i64::from(c.pid())));
            }
        });
        self.restore_once(&s, "Stopped \u{2014} original files restored");
        self.emit_status(&s);
        Ok(self.status_event(&s, ""))
    }

    /// Stops the session and starts it again with the same kind; an explicitly
    /// selected config set and a worktree are kept (the MCP reload).
    pub fn reload(&self, app_id: i64) -> Result<StatusEvent> {
        self.reload_with(app_id, false)
    }

    /// The GUI's reload: use the active set, keeping the worktree and kind.
    pub fn reload_active(&self, app_id: i64) -> Result<StatusEvent> {
        self.reload_with(app_id, true)
    }

    fn reload_with(&self, app_id: i64, use_active: bool) -> Result<StatusEvent> {
        let (running, kind, dir, worktree, mut set_id, mut overrides, session_set) = {
            let g = self.shared();
            let existing = g.sessions.get(&app_id);
            let running = existing.is_some_and(|e| e.state().running);
            // A reload keeps an explicitly selected config set and worktree.
            // Default GUI runs still resolve the app's current active set.
            let kind = existing.map_or_else(|| KIND_DEV.to_string(), |e| e.kind.clone());
            let overrides = existing.and_then(|e| e.overrides.clone());
            let session_set = existing.map_or(0, |e| e.set_id);
            // Temporary changes were checked against the session's set, so
            // they keep it too.
            let keep = existing
                .is_some_and(|e| !e.worktree.is_empty() || e.explicit_set || e.overrides.is_some());
            let (dir, worktree, set_id) = match existing {
                Some(e) if keep => (e.dir.clone(), e.worktree.clone(), e.set_id),
                _ => (String::new(), String::new(), 0),
            };
            (running, kind, dir, worktree, set_id, overrides, session_set)
        };
        if use_active {
            set_id = 0;
            // The GUI reload keeps temporary changes while the active set is
            // still the one they were made on.
            if overrides.is_some() {
                let active = db_call(self.db(), |q| q.resolve_active(app_id))?;
                if active.id == session_set {
                    set_id = session_set;
                } else {
                    overrides = None;
                }
            }
        }
        if running {
            self.stop(app_id)?;
        }
        self.start_with(app_id, &kind, &dir, &worktree, set_id, overrides)
    }

    /// Stops every running session and flushes all diagnostics (finished runs
    /// too): shutdown must do this before the database closes.
    pub fn stop_all(&self) {
        let (ids, diagnostics) = {
            let g = self.shared();
            let mut ids = Vec::new();
            let mut diagnostics = Vec::new();
            for (id, s) in &g.sessions {
                if let Some(d) = &s.diagnostics {
                    diagnostics.push(d.clone());
                }
                if s.state().running {
                    ids.push(*id);
                }
            }
            (ids, diagnostics)
        };
        for id in ids {
            let _ = self.stop(id);
        }
        for d in diagnostics {
            d.persist();
        }
    }
}

/// What `create_session` resolved, before the diagnostics exist.
struct SessionSpec {
    id: String,
    kind: String,
    config_name: String,
    detect_ready: bool,
    dir: String,
    worktree: String,
    set_id: i64,
    explicit_set: bool,
    mode: String,
    commands: Vec<RunCommand>,
    processes: Vec<ProcessState>,
    overrides: Option<RunOverrides>,
    env_overrides: HashMap<String, String>,
}

impl SessionSpec {
    fn into_session(self, app_id: i64, diagnostics: Arc<RunDiagnostics>) -> Session {
        Session {
            id: self.id,
            app_id,
            kind: self.kind,
            config_name: self.config_name,
            detect_ready: self.detect_ready,
            dir: self.dir,
            worktree: self.worktree,
            set_id: self.set_id,
            explicit_set: self.explicit_set,
            mode: self.mode,
            commands: self.commands,
            overrides: self.overrides,
            env_overrides: self.env_overrides,
            done: Signal::new(),
            idle_done: Signal::new(),
            last_log_at: AtomicU64::new(mono_ms()),
            state: Mutex::new(SessionState {
                processes: self.processes,
                running: true,
                ..Default::default()
            }),
            restore: Mutex::new(false),
            outputs: Mutex::new(HashMap::new()),
            diagnostics: Some(diagnostics),
            gate: Mutex::new(()),
        }
    }
}

/// The keys a session changed for this run only, sorted.
fn overridden_keys(s: &Session) -> Vec<String> {
    let mut keys: Vec<String> = s
        .overrides
        .as_ref()
        .map(|o| o.vars.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

/// The run configuration a session runs when `runner.start` replaces its
/// commands: the stored one's name, mode and readiness (when there is one)
/// with the temporary commands. They get negative ids so they never clash
/// with stored commands.
fn temporary_config(
    stored: Option<wm_api::types::RunConfig>,
    kind: &str,
    temp: &wm_api::types::RunCommandsOverride,
) -> Result<wm_api::types::RunConfig> {
    let commands: Vec<RunCommand> = temp
        .commands
        .iter()
        .filter(|c| !c.command.trim().is_empty())
        .enumerate()
        .map(|(i, c)| RunCommand {
            id: -(i as i64 + 1),
            label: c.label.clone().filter(|l| !l.is_empty()),
            command: c.command.clone(),
            sort_order: i as i64,
            ..Default::default()
        })
        .collect();
    if commands.is_empty() {
        return Err(Error::invalid("the temporary commands are empty"));
    }
    let mode = match temp.mode.as_str() {
        "" => None,
        m @ ("parallel" | "sequential") => Some(m.to_string()),
        other => {
            return Err(Error::invalid(format!(
                "mode must be parallel or sequential, got {other:?}"
            )));
        }
    };
    let mut config = stored.unwrap_or_else(|| wm_api::types::RunConfig {
        kind: kind.to_string(),
        name: kind.to_string(),
        mode: "sequential".into(),
        ..Default::default()
    });
    if let Some(mode) = mode {
        config.mode = mode;
    }
    config.commands = commands;
    Ok(config)
}

/// Resolves temporary variable changes against a config set's variables
/// (shared ones included): a `selected` label becomes that option's value.
/// Labels must match exactly; the MCP server proposes close matches before
/// it gets here.
pub fn resolve_var_overrides(
    set_name: &str,
    vars: &[EnvVar],
    overrides: &RunOverrides,
) -> Result<HashMap<String, String>> {
    let mut out = HashMap::new();
    for (key, change) in &overrides.vars {
        if key.trim().is_empty() {
            return Err(Error::invalid("a temporary variable needs a name"));
        }
        let var = vars.iter().find(|v| v.key == *key);
        let value = match (&change.value, &change.selected) {
            (Some(_), Some(_)) => {
                return Err(Error::invalid(format!(
                    "{key}: give either a value or a selected option, not both"
                )));
            }
            (None, None) => {
                return Err(Error::invalid(format!(
                    "{key}: give a value or a selected option"
                )));
            }
            (Some(value), None) => {
                if var.is_none() && !change.add {
                    return Err(wm_api::errf!(
                        NotFound,
                        "{key} is not a variable of config set {set_name:?}; pass add to use it for this run"
                    ));
                }
                value.clone()
            }
            (None, Some(label)) => {
                let Some(var) = var else {
                    return Err(wm_api::errf!(
                        NotFound,
                        "{key} is not a variable of config set {set_name:?}"
                    ));
                };
                if var.options.is_empty() {
                    return Err(Error::invalid(format!(
                        "{key} is not a choice variable: give a value instead"
                    )));
                }
                match var.options.iter().find(|o| o.label == *label) {
                    Some(option) => option.value.clone(),
                    None => {
                        let labels: Vec<&str> =
                            var.options.iter().map(|o| o.label.as_str()).collect();
                        return Err(Error::invalid(format!(
                            "{key} has no option {label:?}; options: {}",
                            labels.join(", ")
                        )));
                    }
                }
            }
        };
        out.insert(key.clone(), value);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invalidate_ready_url_patterns_cache;
    use crate::testutil::*;
    use std::fs;
    use std::path::Path;
    use std::process::Command;
    use wm_api::Kind;
    use wm_api::types::{KIND_PROD, RunCommandInput};
    use wm_db::RunSaveInput;
    use wm_db::queries::CreateTemplateParams;

    struct Rig {
        env: TestEnv,
        app_id: i64,
        ws_id: i64,
        set_id: i64,
        dir: tempfile::TempDir,
    }

    fn rig() -> Rig {
        let env = TestEnv::new();
        let ws = env
            .db
            .with(|q| q.create_workspace_t("ws", None, None))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let app = env
            .db
            .with(|q| q.create_app_t(ws.id, "demo", &dir.path().to_string_lossy()))
            .unwrap();
        let set = env.db.with(|q| q.resolve_active(app.id)).unwrap();
        invalidate_ready_url_patterns_cache();
        Rig {
            env,
            app_id: app.id,
            ws_id: ws.id,
            set_id: set.id,
            dir,
        }
    }

    impl Rig {
        fn db(&self) -> &Arc<Db> {
            &self.env.db
        }
        fn config(&self, set: i64, kind: &str, mode: Option<&str>, commands: &[&str]) {
            let cmds: Vec<RunCommandInput> = commands
                .iter()
                .map(|c| RunCommandInput {
                    label: None,
                    command: c.to_string(),
                })
                .collect();
            self.db()
                .with(|q| q.upsert_run_config(set, kind, mode, Some(&cmds)))
                .unwrap();
        }
        fn wait(&self, runner: &Runner) {
            wait_until(20, "run did not finish", || {
                !runner.get_status(self.app_id).running
            });
        }
    }

    fn output(runner: &Runner, app_id: i64, command_id: i64) -> (String, RunnerOutput) {
        let out = runner.get_output(app_id, command_id);
        let raw = B64.decode(&out.data).unwrap();
        (String::from_utf8_lossy(&raw).into_owned(), out)
    }

    fn platform(windows: &'static str, unix: &'static str) -> &'static str {
        if cfg!(windows) { windows } else { unix }
    }

    #[test]
    fn streams_terminal_output() {
        let r = rig();
        let command = platform(
            "echo   Local:   http://localhost:5173/ & echo second line",
            r#"echo "  Local:   http://localhost:5173/"; echo second line"#,
        );
        r.config(r.set_id, KIND_DEV, Some("sequential"), &[command]);
        let events: Arc<Mutex<Vec<LogEvent>>> = Arc::default();
        let sink = events.clone();
        let runner = Runner::new(
            r.db().clone(),
            Some(Arc::new(move |_, ev| {
                if let RunnerEvent::Log(l) = ev {
                    sink.lock().unwrap().push(l);
                }
            })),
            None,
        );
        let status = runner.start(r.app_id, KIND_DEV).unwrap();
        assert_eq!(status.kind, KIND_DEV);
        let command_id = status.processes[0].command_id;
        r.wait(&runner);

        let (text, out) = output(&runner, r.app_id, command_id);
        for want in [
            "second line",
            "Detected URL",
            "http://localhost:5173/",
            "Process exited with code 0",
        ] {
            assert!(text.contains(want), "output is missing {want:?}:\n{text:?}");
        }
        assert!(
            out.end == text.len() as i64 && !out.session_id.is_empty(),
            "end={} len={} session={:?}",
            out.end,
            text.len(),
            out.session_id
        );

        // The live events rebuild exactly what a late UI gets from the snapshot.
        let events = events.lock().unwrap();
        let mut rebuilt = Vec::new();
        for ev in events.iter() {
            assert_eq!(ev.offset, rebuilt.len() as i64, "event offset");
            assert_eq!(ev.event_type, "log");
            rebuilt.extend(B64.decode(&ev.data).unwrap());
        }
        assert_eq!(
            String::from_utf8_lossy(&rebuilt),
            text,
            "events and snapshot differ"
        );
    }

    #[test]
    fn concurrent_output_is_sent_in_offset_order() {
        let r = rig();
        let offsets: Arc<Mutex<Vec<i64>>> = Arc::default();
        let sink = offsets.clone();
        let runner = Runner::new(
            r.db().clone(),
            Some(Arc::new(move |_, ev| {
                if let RunnerEvent::Log(l) = ev {
                    sink.lock().unwrap().push(l.offset);
                }
            })),
            None,
        );
        let s = Session::bare(r.app_id, "order", r.set_id, KIND_DEV);
        std::thread::scope(|sc| {
            sc.spawn(|| {
                for _ in 0..500 {
                    runner.emit_output(&s, 1, b"chunk");
                }
            });
            sc.spawn(|| {
                for _ in 0..500 {
                    runner.system_log(&s, 1, "note");
                }
            });
        });
        let offsets = offsets.lock().unwrap();
        assert_eq!(offsets.len(), 1000);
        assert!(
            offsets.windows(2).all(|w| w[0] < w[1]),
            "events left out of offset order"
        );
    }

    #[test]
    fn build_runs_build_commands() {
        let r = rig();
        let runner = Runner::new(r.db().clone(), None, None);
        let err = runner.start(r.app_id, KIND_BUILD).unwrap_err();
        assert!(
            err.message.contains("No build commands configured"),
            "{err}"
        );

        // The run command must not be what a build executes.
        r.config(r.set_id, KIND_DEV, None, &["echo run-only"]);
        let command = platform(
            "echo   built   http://localhost:5173/",
            r#"echo "built http://localhost:5173/""#,
        );
        r.config(r.set_id, KIND_BUILD, None, &[command]);
        let status = runner.start(r.app_id, KIND_BUILD).unwrap();
        assert!(
            status.kind == KIND_BUILD
                && status.processes.len() == 1
                && status.processes[0].command == command,
            "status: {status:?}"
        );
        let err = runner.start(r.app_id, KIND_DEV).unwrap_err();
        assert!(err.message.contains("already building"), "{err}");
        assert_eq!(err.kind, Kind::Conflict);
        let command_id = status.processes[0].command_id;
        r.wait(&runner);
        let (text, _) = output(&runner, r.app_id, command_id);
        assert!(
            text.contains("built") && text.contains("Process exited with code 0"),
            "unexpected build output:\n{text:?}"
        );
        assert!(
            !text.contains("Detected URL") && !text.contains("run-only"),
            "a build must not detect URLs or run the run commands:\n{text:?}"
        );
    }

    #[test]
    fn setup_runs_setup_commands() {
        let r = rig();
        let runner = Runner::new(r.db().clone(), None, None);
        let err = runner.start(r.app_id, KIND_SETUP).unwrap_err();
        assert!(
            err.message.contains("No setup commands configured"),
            "{err}"
        );
        r.config(r.set_id, KIND_BUILD, None, &["echo build-only"]);
        r.config(r.set_id, KIND_SETUP, None, &["echo set-up-done"]);
        let status = runner.start(r.app_id, KIND_SETUP).unwrap();
        assert!(
            status.kind == KIND_SETUP
                && status.processes.len() == 1
                && status.processes[0].command == "echo set-up-done",
            "status: {status:?}"
        );
        let err = runner.start(r.app_id, KIND_DEV).unwrap_err();
        assert!(err.message.contains("being set up"), "{err}");
        let command_id = status.processes[0].command_id;
        r.wait(&runner);
        let (text, _) = output(&runner, r.app_id, command_id);
        assert!(
            text.contains("set-up-done") && !text.contains("build-only"),
            "unexpected setup output:\n{text:?}"
        );
    }

    fn readiness_and_reload(kind: &str, setup: impl FnOnce(&Rig)) {
        let r = rig();
        r.config(r.set_id, KIND_DEV, None, &["echo dev-only"]);
        setup(&r);
        let runner = Runner::new(r.db().clone(), None, None);
        let mut status = runner.start(r.app_id, kind).unwrap();
        for i in 0..2 {
            assert_eq!(status.kind, kind);
            if kind == "custom-server" {
                assert!(status.config_name == "Local server" && status.detect_ready);
            }
            let started = std::time::Instant::now();
            while runner.get_status(r.app_id).running {
                if started.elapsed() > Duration::from_secs(20) {
                    let _ = runner.stop(r.app_id);
                    panic!("{kind} did not finish");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let (text, _) = output(&runner, r.app_id, status.processes[0].command_id);
            assert!(
                text.contains("Detected URL") && !text.contains("dev-only"),
                "{kind} output: {text:?}"
            );
            if i == 0 {
                status = runner.reload(r.app_id).unwrap();
            }
        }
    }

    #[test]
    fn prod_readiness_and_reload() {
        readiness_and_reload(KIND_PROD, |r| {
            r.config(
                r.set_id,
                KIND_PROD,
                None,
                &["echo Local: http://localhost:8080/"],
            );
        });
    }

    #[test]
    fn named_configuration_readiness_and_reload() {
        readiness_and_reload("custom-server", |r| {
            let body = RunSaveInput {
                name: Some("Local server".into()),
                detect_ready: Some(true),
                commands: Some(vec![RunCommandInput {
                    label: None,
                    command: "echo Local: http://localhost:8080/".into(),
                }]),
                ..Default::default()
            };
            r.db()
                .with(|q| q.save_named_run(r.set_id, "custom-server", &body))
                .unwrap();
        });
    }

    #[test]
    fn explicit_config_set() {
        let r = rig();
        let selected = r
            .db()
            .with(|q| q.create_config_set_t(r.app_id, "staging"))
            .unwrap();
        r.db()
            .with(|q| q.upsert_env_var_by_key(selected.id, "RUN_VALUE", "selected-env", true))
            .unwrap();
        let path = r.dir.path().join("config.txt");
        fs::write(&path, "original").unwrap();
        r.db()
            .with(|q| {
                q.create_template(&CreateTemplateParams {
                    config_set_id: selected.id,
                    file_path: "config.txt".into(),
                    content: "template={{RUN_VALUE}}".into(),
                    private: 0,
                })
            })
            .unwrap();
        let command = platform(
            "echo %RUN_VALUE% & type config.txt",
            "echo $RUN_VALUE; cat config.txt",
        );
        r.config(selected.id, KIND_DEV, None, &[command]);
        let runner = Runner::new(r.db().clone(), None, None);

        let status = runner
            .start_in(r.app_id, KIND_DEV, "", "", selected.id)
            .unwrap();
        r.wait(&runner);
        assert_eq!(status.config_set_id, selected.id);
        let (text, _) = output(&runner, r.app_id, status.processes[0].command_id);
        assert!(
            text.contains("template=selected-env"),
            "selected environment and templates were not applied: {text:?}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "original",
            "template was not restored"
        );
        let current = r.db().with(|q| q.resolve_active(r.app_id)).unwrap();
        assert_eq!(
            current.id, r.set_id,
            "starting with a config set changed the app's active set"
        );

        // Reload must not fall back to the active set, which has no dev commands.
        let status = runner.reload(r.app_id).unwrap();
        r.wait(&runner);
        assert_eq!(
            status.config_set_id, selected.id,
            "reload lost the explicitly selected config set"
        );

        // GUI reload uses the active set even when MCP started the previous run
        // with an explicit override.
        r.config(r.set_id, KIND_DEV, None, &["echo active"]);
        let status = runner.reload_active(r.app_id).unwrap();
        r.wait(&runner);
        assert_eq!(
            status.config_set_id, r.set_id,
            "GUI reload retained the MCP override"
        );

        let other = r
            .db()
            .with(|q| q.create_app_t(r.ws_id, "other", &std::env::temp_dir().to_string_lossy()))
            .unwrap();
        let other_set = r.db().with(|q| q.resolve_active(other.id)).unwrap();
        assert!(
            runner
                .start_in(r.app_id, KIND_DEV, "", "", other_set.id)
                .is_err(),
            "accepted another app's config set"
        );
    }

    /// Temporary changes reach the commands and the templates, are reported
    /// in the status, survive reload and are never written to the set.
    #[test]
    fn temporary_overrides() {
        use wm_api::types::{RunCommandsOverride, RunVarOverride};
        use wm_db::queries::CreateEnvVarParams;
        let r = rig();
        r.db()
            .with(|q| {
                q.create_env_var(&CreateEnvVarParams {
                    config_set_id: r.set_id,
                    key: "DB_MODE".into(),
                    value: "docker-url".into(),
                    private: 1,
                    options: r#"[{"label":"docker","value":"docker-url"},{"label":"local","value":"local-url"}]"#.into(),
                    selected: "docker".into(),
                })
            })
            .unwrap();
        r.db()
            .with(|q| q.upsert_env_var_by_key(r.set_id, "PORT", "3000", false))
            .unwrap();
        let path = r.dir.path().join("config.txt");
        fs::write(&path, "original").unwrap();
        r.db()
            .with(|q| {
                q.create_template(&CreateTemplateParams {
                    config_set_id: r.set_id,
                    file_path: "config.txt".into(),
                    content: "db={{DB_MODE}}".into(),
                    private: 0,
                })
            })
            .unwrap();
        let command = platform(
            "echo port=%PORT% flag=%NEW_FLAG% & type config.txt",
            "echo port=$PORT flag=$NEW_FLAG; cat config.txt",
        );
        r.config(r.set_id, KIND_DEV, None, &[command]);
        let runner = Runner::new(r.db().clone(), None, None);
        let var = |value: Option<&str>, selected: Option<&str>, add: bool| RunVarOverride {
            value: value.map(Into::into),
            selected: selected.map(Into::into),
            add,
        };
        let mut overrides = RunOverrides::default();
        overrides
            .vars
            .insert("DB_MODE".into(), var(None, Some("local"), false));
        overrides
            .vars
            .insert("PORT".into(), var(Some("3001"), None, false));
        overrides
            .vars
            .insert("NEW_FLAG".into(), var(Some("on"), None, true));

        let status = runner
            .start_with(r.app_id, KIND_DEV, "", "", 0, Some(overrides.clone()))
            .unwrap();
        r.wait(&runner);
        assert!(status.temporary);
        assert_eq!(status.overridden_keys, ["DB_MODE", "NEW_FLAG", "PORT"]);
        let (text, _) = output(&runner, r.app_id, status.processes[0].command_id);
        assert!(text.contains("port=3001"), "{text:?}");
        assert!(text.contains("flag=on"), "{text:?}");
        assert!(text.contains("db=local-url"), "{text:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");

        // Nothing was stored.
        let vars = r.db().with(|q| q.list_env_vars_t(r.set_id)).unwrap();
        let get = |k: &str| vars.iter().find(|v| v.key == k).cloned();
        assert_eq!(get("DB_MODE").unwrap().selected, "docker");
        assert_eq!(get("PORT").unwrap().value, "3000");
        assert!(get("NEW_FLAG").is_none());

        // Reload keeps them; so does the GUI reload on the same active set.
        let status = runner.reload(r.app_id).unwrap();
        r.wait(&runner);
        assert!(status.temporary);
        let (text, _) = output(&runner, r.app_id, status.processes[0].command_id);
        assert!(text.contains("port=3001"), "{text:?}");
        let status = runner.reload_active(r.app_id).unwrap();
        r.wait(&runner);
        assert!(status.temporary, "GUI reload dropped the temporary changes");

        // A plain start is not temporary.
        let status = runner.start(r.app_id, KIND_DEV).unwrap();
        r.wait(&runner);
        assert!(!status.temporary && status.overridden_keys.is_empty());

        // Temporary commands replace the stored ones for one run.
        let temp = RunOverrides {
            commands: Some(RunCommandsOverride {
                mode: String::new(),
                commands: vec![RunCommandInput {
                    label: Some("temp".into()),
                    command: "echo temporary-command".into(),
                }],
            }),
            ..Default::default()
        };
        let status = runner
            .start_with(r.app_id, "custom-temp", "", "", 0, Some(temp))
            .unwrap();
        r.wait(&runner);
        assert!(status.temporary);
        assert_eq!(status.processes[0].command_id, -1);
        let (text, _) = output(&runner, r.app_id, -1);
        assert!(text.contains("temporary-command"), "{text:?}");
        let stored = r
            .db()
            .with(|q| q.get_run_config_by_config_set_t(r.set_id, KIND_DEV))
            .unwrap()
            .unwrap();
        assert_eq!(stored.commands.len(), 1);
        assert_eq!(stored.commands[0].command, command);

        // Refusals, before anything starts.
        let refuse = |key: &str, change: RunVarOverride| {
            let mut o = RunOverrides::default();
            o.vars.insert(key.into(), change);
            runner
                .start_with(r.app_id, KIND_DEV, "", "", 0, Some(o))
                .unwrap_err()
                .message
        };
        let msg = refuse("DB_MODE", var(None, Some("locl"), false));
        assert!(msg.contains("options: docker, local"), "{msg}");
        let msg = refuse("PORT", var(None, Some("x"), false));
        assert!(msg.contains("not a choice"), "{msg}");
        let msg = refuse("MISSING", var(Some("1"), None, false));
        assert!(msg.contains("pass add"), "{msg}");
        let msg = refuse("PORT", var(Some("1"), Some("x"), false));
        assert!(msg.contains("not both"), "{msg}");
        assert!(!runner.get_status(r.app_id).running);
    }

    fn git(dir: &Path, args: &[&str]) -> std::io::Result<String> {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output()?;
        if !out.status.success() {
            return Err(std::io::Error::other(
                String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned(),
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn same_path(a: &str, b: &Path) -> bool {
        let norm = |p: &str| p.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        let b = b.to_string_lossy();
        if cfg!(windows) {
            norm(a) == norm(&b)
        } else {
            a.trim_end_matches('/') == b.trim_end_matches('/')
        }
    }

    /// An app in a subfolder of the repo runs in the same subfolder of a
    /// worktree, with the app's templates rendered there and restored
    /// afterwards.
    #[test]
    fn start_in_worktree() {
        if Command::new("git").arg("--version").output().is_err() {
            eprintln!("git not installed; skipping");
            return;
        }
        let r = rig();
        let base = tempfile::tempdir().unwrap();
        let repo = base.path().join("repo");
        fs::create_dir(&repo).unwrap();
        let commit = |msg: &str| {
            git(
                &repo,
                &[
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "user.name=t",
                    "commit",
                    "--allow-empty",
                    "-m",
                    msg,
                ],
            )
        };
        git(&repo, &["init", "-b", "main"]).unwrap();
        commit("init").unwrap();
        let web = repo.join("web");
        fs::create_dir(&web).unwrap();
        fs::write(web.join("config.txt"), "original").unwrap();
        git(&repo, &["add", "."]).unwrap();
        git(
            &repo,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-m",
                "web",
            ],
        )
        .unwrap();
        let wt = base.path().join("repo-feat");
        git(
            &repo,
            &["worktree", "add", "-b", "feat", &wt.to_string_lossy()],
        )
        .unwrap();
        // The app lives in repo/web, so it runs in the same folder of the worktree.
        let app_dir = wt.join("web");
        let root = wt.clone();

        let app = r
            .db()
            .with(|q| q.create_app_t(r.ws_id, "web", &web.to_string_lossy()))
            .unwrap();
        let set = r.db().with(|q| q.resolve_active(app.id)).unwrap();
        r.db()
            .with(|q| q.upsert_env_var_by_key(set.id, "PORT", "4000", true))
            .unwrap();
        let tpl = |set_id: i64| CreateTemplateParams {
            config_set_id: set_id,
            file_path: "config.txt".into(),
            content: "port={{PORT}}".into(),
            private: 0,
        };
        r.db().with(|q| q.create_template(&tpl(set.id))).unwrap();
        let command = platform("type config.txt", "cat config.txt");
        r.config(set.id, KIND_BUILD, Some("sequential"), &[command]);

        let runner = Runner::new(r.db().clone(), Some(Arc::new(|_, _| {})), None);
        let app_dir_s = app_dir.to_string_lossy().into_owned();
        let root_s = root.to_string_lossy().into_owned();
        let status = runner
            .start_in(app.id, KIND_BUILD, &app_dir_s, &root_s, 0)
            .unwrap();
        assert!(
            same_path(&status.worktree, &wt),
            "status.worktree = {:?}",
            status.worktree
        );
        wait_until(20, "build did not finish", || {
            !runner.get_status(app.id).running
        });
        let (text, _) = output(&runner, app.id, status.processes[0].command_id);
        assert!(
            text.contains("port=4000"),
            "template was not applied in the worktree:\n{text:?}"
        );
        for f in [web.join("config.txt"), app_dir.join("config.txt")] {
            assert_eq!(
                fs::read_to_string(&f).unwrap(),
                "original",
                "{} not restored",
                f.display()
            );
        }

        // Another config set of the app, not the active one, can run in the worktree.
        let staging = r
            .db()
            .with(|q| q.create_config_set_t(app.id, "staging"))
            .unwrap();
        r.db()
            .with(|q| q.upsert_env_var_by_key(staging.id, "PORT", "5000", true))
            .unwrap();
        r.db()
            .with(|q| q.create_template(&tpl(staging.id)))
            .unwrap();
        r.config(staging.id, KIND_BUILD, Some("sequential"), &[command]);
        let status = runner
            .start_in(app.id, KIND_BUILD, &app_dir_s, &root_s, staging.id)
            .unwrap();
        assert_eq!(status.config_set_id, staging.id);
        wait_until(20, "build did not finish", || {
            !runner.get_status(app.id).running
        });
        let (text, _) = output(&runner, app.id, status.processes[0].command_id);
        assert!(
            text.contains("port=5000"),
            "staging set was not used:\n{text:?}"
        );

        // A config set of another app is refused.
        let other = r
            .db()
            .with(|q| q.create_app_t(r.ws_id, "other", &std::env::temp_dir().to_string_lossy()))
            .unwrap();
        let other_set = r.db().with(|q| q.resolve_active(other.id)).unwrap();
        assert!(
            runner
                .start_in(app.id, KIND_BUILD, &app_dir_s, &root_s, other_set.id)
                .is_err(),
            "starting with another app's config set should fail"
        );
    }

    #[test]
    fn stop_kills_and_restores_and_status_defaults() {
        let r = rig();
        let runner = Runner::new(r.db().clone(), None, None);
        let idle = runner.get_status(r.app_id);
        assert!(!idle.running && idle.processes.is_empty() && idle.event_type == "status");
        assert_eq!(runner.stop(r.app_id).unwrap_err().kind, Kind::NotFound);
        let file = r.dir.path().join("t.txt");
        fs::write(&file, "orig").unwrap();
        r.db()
            .with(|q| {
                q.create_template(&CreateTemplateParams {
                    config_set_id: r.set_id,
                    file_path: "t.txt".into(),
                    content: "changed".into(),
                    private: 0,
                })
            })
            .unwrap();
        r.config(
            r.set_id,
            KIND_DEV,
            None,
            &[platform("ping -n 60 127.0.0.1", "sleep 60")],
        );
        let status = runner.start(r.app_id, KIND_DEV).unwrap();
        assert!(status.running);
        wait_until(20, "process never started", || {
            runner.get_status(r.app_id).processes[0].pid.is_some()
                && fs::read_to_string(&file).unwrap_or_default() == "changed"
        });
        let err = runner.start(r.app_id, KIND_DEV).unwrap_err();
        assert!(err.message.contains("already running"), "{err}");
        let stopped = runner.stop(r.app_id).unwrap();
        assert!(!stopped.running);
        assert_eq!(stopped.processes[0].status, "killed");
        assert_eq!(fs::read_to_string(&file).unwrap(), "orig");
        wait_until(20, "run thread never ended", || {
            runner.session_diagnostics(r.app_id).is_some()
        });
    }

    #[test]
    fn parallel_commands_and_failures() {
        let r = rig();
        r.config(
            r.set_id,
            KIND_BUILD,
            Some("parallel"),
            &["echo one", "echo two"],
        );
        let runner = Runner::new(r.db().clone(), None, None);
        let status = runner.start(r.app_id, KIND_BUILD).unwrap();
        r.wait(&runner);
        for p in &status.processes {
            let (text, _) = output(&runner, r.app_id, p.command_id);
            assert!(text.contains("Process exited with code 0"), "{text:?}");
        }
        let done = runner.get_status(r.app_id);
        assert!(
            done.processes
                .iter()
                .all(|p| p.status == "exited" && p.exit_code == Some(0))
        );
        assert!(done.error.is_empty());

        // A failing sequential command stops the rest and marks the run.
        r.config(
            r.set_id,
            KIND_SETUP,
            Some("sequential"),
            &["exit 3", "echo never"],
        );
        let status = runner.start(r.app_id, KIND_SETUP).unwrap();
        r.wait(&runner);
        let done = runner.get_status(r.app_id);
        assert_eq!(done.processes[0].status, "error");
        assert_eq!(done.processes[0].exit_code, Some(3));
        assert_eq!(done.processes[1].status, "pending");
        assert_eq!(done.error, "Run failed; inspect diagnostics for details");
        let (text, _) = output(&runner, r.app_id, status.processes[0].command_id);
        assert!(
            text.contains("Sequential setup stopped due to non-zero exit"),
            "{text:?}"
        );
        let diag = runner
            .diagnostics(&wm_api::types::DiagnosticsQuery {
                app_id: r.app_id,
                ..Default::default()
            })
            .unwrap();
        assert!(
            diag.items
                .iter()
                .any(|d| d.message.contains("Process failed with code 3")),
            "{diag:?}"
        );
    }

    #[test]
    fn notifications_follow_settings() {
        let r = rig();
        r.config(r.set_id, KIND_BUILD, None, &["echo hi"]);
        let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let sink = sent.clone();
        let runner = Runner::new(
            r.db().clone(),
            None,
            Some(Arc::new(move |t, b| {
                sink.lock().unwrap().push((t.into(), b.into()))
            })),
        );
        runner.start(r.app_id, KIND_BUILD).unwrap();
        r.wait(&runner);
        wait_until(5, "finished notification", || {
            !sent.lock().unwrap().is_empty()
        });
        assert_eq!(sent.lock().unwrap()[0].0, "demo \u{2014} Build finished");
        sent.lock().unwrap().clear();
        r.db()
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO app_settings(key, value) VALUES (?, '0')",
                    [NOTIFY_KEY_FINISHED],
                )?;
                Ok(())
            })
            .unwrap();
        runner.start(r.app_id, KIND_BUILD).unwrap();
        r.wait(&runner);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            sent.lock().unwrap().is_empty(),
            "disabled notification was sent"
        );
    }

    #[test]
    fn runner_event_serializes_as_the_bare_payload() {
        let ev = RunnerEvent::Status(StatusEvent {
            event_type: "status".into(),
            app_id: 4,
            ..Default::default()
        });
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["type"], "status");
        assert_eq!(v["appId"], 4);
        assert!(v["processes"].is_array());
    }
}
