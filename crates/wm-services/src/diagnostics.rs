//! Run diagnostics (port of `diagnostics.go`): problems detected in the
//! output of a run, grouped, bounded in memory and persisted as one snapshot
//! per app.

use crate::db_call;
use crate::runner::Runner;
use crate::signal::{Signal, now_millis};
#[cfg(test)]
use crate::terminal::LineTap;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use wm_api::types::{Diagnostic, DiagnosticsQuery, DiagnosticsResult};
use wm_api::{Error, Result};
use wm_db::Db;
use wm_db::queries::BeginRunnerDiagnosticsParams;

pub(crate) const MAX_DIAGNOSTICS: usize = 512;
pub(crate) const MAX_DIAGNOSTIC_CONTEXT: usize = 8192;
const MAX_DIAGNOSTIC_MESSAGE: usize = 1024;
/// How often a snapshot whose groups only changed counts or context is saved.
const PERSIST_SLOW: Duration = Duration::from_secs(5);
const DIAGNOSTIC_DETECTION: &str = "Pattern-based detection; no detected errors does not establish application health. Problems remain historical until a new run; resolution is not inferred.";

fn null_items<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Diagnostic>, D::Error> {
    Ok(Option::<Vec<Diagnostic>>::deserialize(d)?.unwrap_or_default())
}

/// The persisted form (`diagnosticSnapshot`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct DiagnosticSnapshot {
    pub app_id: i64,
    pub session_id: String,
    pub config_set_id: i64,
    pub kind: String,
    pub revision: i64,
    pub occurrences: i64,
    pub dropped: i64,
    pub input_truncated: bool,
    #[serde(deserialize_with = "null_items")]
    pub items: Vec<Diagnostic>,
}

#[derive(Default)]
struct DiagnosticTap {
    /// The line splitter of `feed` (tests); the runner splits lines itself.
    #[cfg(test)]
    lines: Option<LineTap>,
    before: Vec<String>,
    active: i64,
    trace: String,
    trace_truncated: bool,
}

#[derive(Default)]
struct Inner {
    data: DiagnosticSnapshot,
    taps: HashMap<i64, DiagnosticTap>,
    keys: HashMap<String, usize>,
    dirty: bool,
    /// A new group appeared since the last save: save on the next tick
    /// rather than waiting for the slower cadence of count-only changes.
    urgent: bool,
    persistence_error: String,
}

/// Independent of the terminal buffer. Memory and the persisted snapshot are
/// bounded; SQLite retains only the latest run of each app.
pub(crate) struct RunDiagnostics {
    db: Arc<Db>,
    app_id: i64,
    session_id: String,
    inner: Mutex<Inner>,
    persist_mu: Mutex<()>,
}

/// `strings.ToValidUTF8` plus a byte limit that never splits a character.
/// Returns the text and whether it was cut.
pub(crate) fn bounded_text(s: &str, limit: usize) -> (String, bool) {
    if s.len() <= limit {
        return (s.to_string(), false);
    }
    let mut end = limit;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (s[..end].to_string(), true)
}

// Go's RE2 shorthands are ASCII-only; `(?-u:...)` keeps that meaning here.
static SEVERITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:(?-u:\b)(?:fatal|error|panic|exception)(?-u:\b)|(?-u:\b)[0-9A-Za-z_]+(?:Error|Exception)(?-u:\b)|(?-u:\b)ERR_[A-Z_]+(?-u:\b)|(?-u:\b)(?:EADDRINUSE|ECONNREFUSED|ENOENT|EACCES|EPERM)(?-u:\b))",
    )
    .expect("valid regex")
});
static WARNING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?-u:\b)warn(?:ing)?(?-u:\b)").expect("valid regex"));
static NEGATIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?-u:\b)(?:no|zero|0)[\t\n\x0C\r ]+(?:errors?|warnings?)(?-u:\b)|(?-u:\b)(?:errors?|warnings?)[\t\n\x0C\r ]*[:=][\t\n\x0C\r ]*0(?-u:\b)",
    )
    .expect("valid regex")
});
static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.+\.[a-zA-Z0-9]+):([0-9]+)(?::([0-9]+))?:[\t\n\x0C\r ]*(.+)$")
        .expect("valid regex")
});
static TS_LOCATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(.+\.[a-zA-Z0-9]+)\(([0-9]+),([0-9]+)\):[\t\n\x0C\r ]*(.+)$")
        .expect("valid regex")
});
static CONTINUATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[\t\n\x0C\r ]|^Caused by:|^goroutine [0-9]+|^created by |^[0-9A-Za-z_./()*]+\(.*\)$",
    )
    .expect("valid regex")
});

/// Whether `line` is a problem, and which. A JSON log line is judged by its
/// `level`/`severity`, anything else by patterns.
pub(crate) fn parse_diagnostic(line: &str) -> (Diagnostic, bool) {
    let mut d = Diagnostic {
        message: line.trim().to_string(),
        source: "pattern".into(),
        ..Default::default()
    };
    // Prefer explicit levels in JSON logs to guessing from the message text.
    // Only an object can parse, so other lines skip the parser.
    if line.trim_start().starts_with('{')
        && let Ok(log) = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(line)
    {
        let mut level = log.get("level").and_then(|v| v.as_str()).unwrap_or("");
        if level.is_empty() {
            level = log.get("severity").and_then(|v| v.as_str()).unwrap_or("");
        }
        match level.to_lowercase().as_str() {
            "error" | "fatal" | "panic" => d.severity = "error".into(),
            "warn" | "warning" => d.severity = "warning".into(),
            _ => return (d, false),
        }
        d.source = "structured".into();
        for key in ["message", "msg"] {
            if let Some(m) = log.get(key).and_then(|v| v.as_str()) {
                d.message = m.to_string();
                break;
            }
        }
        return (d, true);
    }
    if NEGATIVE.is_match(line) {
        return (d, false);
    }
    if SEVERITY.is_match(line) {
        d.severity = "error".into();
    } else if WARNING.is_match(line) {
        d.severity = "warning".into();
    }
    let trimmed = line.trim();
    let location = LOCATION
        .captures(trimmed)
        .or_else(|| TS_LOCATION.captures(trimmed));
    if let Some(loc) = location {
        d.file = loc[1].to_string();
        d.line = loc[2].parse().unwrap_or(0);
        d.column = loc.get(3).map_or(0, |m| m.as_str().parse().unwrap_or(0));
        d.source = "compiler".into();
        // Go diagnostics have file:line:column without an "error" prefix.
        if d.severity.is_empty() {
            d.severity = "error".into();
        }
    }
    if trimmed.starts_with("Traceback (most recent call last):") {
        d.severity = "error".into();
        d.source = "runtime".into();
    }
    if trimmed.starts_with("panic:") || trimmed.split(':').next().unwrap_or("").contains("Error") {
        d.source = "runtime".into();
    }
    let detected = !d.severity.is_empty();
    (d, detected)
}

impl Inner {
    fn changed(&mut self) {
        self.data.revision += 1;
        self.dirty = true;
    }

    /// Records a problem; `context` is only built for a new group.
    fn add(&mut self, command_id: i64, mut d: Diagnostic, context: impl FnOnce() -> String) -> i64 {
        let key = format!("{command_id}\0{}\0{}\0{}", d.severity, d.source, d.message);
        self.data.occurrences += 1;
        self.changed();
        if let Some(&index) = self.keys.get(&key) {
            let revision = self.data.revision;
            let item = &mut self.data.items[index];
            item.count += 1;
            item.last_seen = now_millis();
            item.revision = revision;
            return item.id;
        }
        if self.data.items.len() >= MAX_DIAGNOSTICS {
            self.data.dropped += 1;
            return 0;
        }
        // A new group is worth saving soon; repeats only bump counts.
        self.urgent = true;
        let (message, truncated) = bounded_text(&d.message, MAX_DIAGNOSTIC_MESSAGE);
        d.id = self.data.items.len() as i64 + 1;
        d.command_id = command_id;
        d.message = message;
        let (ctx, cut) = bounded_text(&context(), MAX_DIAGNOSTIC_CONTEXT);
        d.context = ctx;
        d.context_truncated = cut || truncated;
        let now = now_millis();
        d.count = 1;
        d.first_seen = now;
        d.last_seen = now;
        d.revision = self.data.revision;
        self.keys.insert(key, self.data.items.len());
        let id = d.id;
        self.data.items.push(d);
        id
    }

    fn line(&mut self, command_id: i64, tap: &mut DiagnosticTap, raw: &str) {
        let (line, truncated) = bounded_text(raw, MAX_DIAGNOSTIC_CONTEXT);
        if truncated {
            self.data.input_truncated = true;
            self.changed();
        }
        let (mut d, detected) = parse_diagnostic(&line);
        if line
            .trim()
            .starts_with("Traceback (most recent call last):")
        {
            self.flush_trace(command_id, tap);
            tap.active = 0;
            let mut joined = tap.before.clone();
            joined.push(line.clone());
            (tap.trace, tap.trace_truncated) =
                bounded_text(&joined.join("\n"), MAX_DIAGNOSTIC_CONTEXT);
            return;
        }
        if !tap.trace.is_empty() {
            let (text, cut) =
                bounded_text(&format!("{}\n{line}", tap.trace), MAX_DIAGNOSTIC_CONTEXT);
            tap.trace = text;
            tap.trace_truncated = tap.trace_truncated || cut || truncated;
            if !line.starts_with(' ') && !line.starts_with('\t') {
                // The final exception names the group, so different tracebacks
                // are not merged.
                d.severity = "error".into();
                d.source = "runtime".into();
                let id = self.add(command_id, d, || tap.trace.clone());
                if id > 0 {
                    let item = &mut self.data.items[id as usize - 1];
                    item.context_truncated = item.context_truncated || tap.trace_truncated;
                }
                tap.trace.clear();
                tap.trace_truncated = false;
            }
            return;
        }
        let mut continuation = CONTINUATION.is_match(&line) && !detected;
        if tap.active > 0
            && line.trim() != line
            && d.source == "compiler"
            && self.data.items[tap.active as usize - 1].source == "runtime"
        {
            continuation = true;
        }
        if tap.active > 0 && continuation {
            self.changed();
            let revision = self.data.revision;
            let item = &mut self.data.items[tap.active as usize - 1];
            let (text, cut) =
                bounded_text(&format!("{}\n{line}", item.context), MAX_DIAGNOSTIC_CONTEXT);
            item.context = text;
            item.context_truncated = item.context_truncated || cut || truncated;
            item.revision = revision;
        } else if detected {
            let before = &tap.before;
            let line = &line;
            tap.active = self.add(command_id, d, || {
                let mut joined = before.join("\n");
                if !joined.is_empty() {
                    joined.push('\n');
                }
                joined.push_str(line);
                joined
            });
        } else {
            tap.active = 0;
        }
        tap.before.push(bounded_text(&line, 512).0);
        if tap.before.len() > 3 {
            tap.before.remove(0);
        }
    }

    fn flush_trace(&mut self, command_id: i64, tap: &mut DiagnosticTap) {
        if tap.trace.is_empty() {
            return;
        }
        let id = self.add(
            command_id,
            Diagnostic {
                message: "Incomplete Python traceback".into(),
                severity: "error".into(),
                source: "runtime".into(),
                ..Default::default()
            },
            || tap.trace.clone(),
        );
        if id > 0 {
            self.data.items[id as usize - 1].context_truncated = true;
        }
        tap.trace.clear();
        tap.trace_truncated = false;
    }
}

impl RunDiagnostics {
    /// Starts the retained snapshot of a new session, replacing the app's
    /// previous one.
    pub fn new(
        db: Arc<Db>,
        app_id: i64,
        session_id: &str,
        config_set_id: i64,
        kind: &str,
    ) -> Result<Arc<Self>> {
        let data = DiagnosticSnapshot {
            app_id,
            session_id: session_id.to_string(),
            config_set_id,
            kind: kind.to_string(),
            ..Default::default()
        };
        let raw = serde_json::to_string(&data).map_err(|e| Error::failed(e.to_string()))?;
        db_call(&db, |q| {
            q.begin_runner_diagnostics(&BeginRunnerDiagnosticsParams {
                app_id,
                session_id: session_id.to_string(),
                snapshot: raw,
            })
        })?;
        Ok(Arc::new(RunDiagnostics {
            db,
            app_id,
            session_id: session_id.to_string(),
            inner: Mutex::new(Inner {
                data,
                ..Default::default()
            }),
            persist_mu: Mutex::new(()),
        }))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves the snapshot until `cancel` fires: within a second of a new
    /// group, every `PERSIST_SLOW` for count/context-only changes. The run's
    /// end saves the rest (`persist` from the runner). A running session's
    /// queries read memory, so the cadence only bounds what a daemon crash
    /// loses.
    pub fn persist_loop(&self, cancel: &Signal) {
        let mut last = Instant::now();
        while !cancel.wait_timeout(Duration::from_secs(1)) {
            let due = {
                let g = self.lock();
                g.dirty && (g.urgent || last.elapsed() >= PERSIST_SLOW)
            };
            if due {
                self.persist();
                last = Instant::now();
            }
        }
    }

    /// Writes the snapshot if it changed. A failure is kept and reported by
    /// queries until a later save succeeds.
    pub fn persist(&self) {
        let _serial = self.persist_mu.lock().unwrap_or_else(|e| e.into_inner());
        // Copy under the lock (the output readers need it), serialize after.
        let (revision, data) = {
            let mut g = self.lock();
            if !g.dirty {
                return;
            }
            g.urgent = false;
            (g.data.revision, g.data.clone())
        };
        let raw = serde_json::to_string(&data);
        drop(data);
        let saved = match raw {
            Ok(raw) => db_call(&self.db, |q| {
                q.save_runner_diagnostics(&raw, self.app_id, &self.session_id)
            }),
            Err(e) => Err(Error::failed(e.to_string())),
        };
        let mut g = self.lock();
        match saved {
            Err(e) => {
                g.persistence_error = e.message;
                // Retry on the next tick, as before.
                g.urgent = true;
            }
            Ok(()) => {
                g.persistence_error.clear();
                if g.data.revision == revision {
                    g.dirty = false;
                }
            }
        }
    }

    /// Scans a chunk of a command's output. `flush` also processes the
    /// unfinished last line and any open traceback (the command ended).
    #[cfg(test)]
    pub fn feed(&self, command_id: i64, chunk: &[u8], flush: bool) {
        let mut lines = {
            let mut g = self.lock();
            let tap = g.taps.entry(command_id).or_default();
            tap.lines.take().unwrap_or_else(LineTap::keeping_start)
        };
        let mut done = lines.feed(chunk);
        if flush {
            done.extend(lines.flush());
        }
        let truncated = std::mem::take(&mut lines.truncated);
        self.lock()
            .taps
            .get_mut(&command_id)
            .expect("tap exists")
            .lines = Some(lines);
        self.feed_lines(command_id, &done, truncated, flush);
    }

    /// Scans lines of a command's output already split by the runner's
    /// `LineTap` (shared with ready-URL detection). `input_truncated`: the
    /// tap cut an oversized line. `end`: the command ended (closes an open
    /// traceback).
    pub fn feed_lines(&self, command_id: i64, lines: &[String], input_truncated: bool, end: bool) {
        if lines.is_empty() && !input_truncated && !end {
            return;
        }
        let mut g = self.lock();
        let mut tap = g.taps.remove(&command_id).unwrap_or_default();
        for line in lines {
            g.line(command_id, &mut tap, line);
        }
        if input_truncated {
            g.data.input_truncated = true;
            g.changed();
        }
        if end {
            g.flush_trace(command_id, &mut tap);
        }
        g.taps.insert(command_id, tap);
    }

    /// Records a problem of the runner itself (a command that would not start,
    /// a failed exit).
    pub fn failure(&self, command_id: i64, message: &str) {
        self.lock().add(
            command_id,
            Diagnostic {
                severity: "error".into(),
                source: "runner".into(),
                message: message.to_string(),
                ..Default::default()
            },
            || message.to_string(),
        );
    }

    pub fn query(&self, q: &DiagnosticsQuery) -> Result<DiagnosticsResult> {
        let g = self.lock();
        let mut out = query_diagnostics(&g.data, q);
        if let Ok(r) = &mut out {
            r.persistence_error = g.persistence_error.clone();
        }
        out
    }
}

pub(crate) fn query_diagnostics(
    data: &DiagnosticSnapshot,
    q: &DiagnosticsQuery,
) -> Result<DiagnosticsResult> {
    let mut out = DiagnosticsResult {
        app_id: data.app_id,
        session_id: data.session_id.clone(),
        config_set_id: data.config_set_id,
        kind: data.kind.clone(),
        items: Vec::new(),
        dropped: data.dropped,
        input_truncated: data.input_truncated,
        occurrences: data.occurrences,
        next_cursor: data.revision,
        detection: DIAGNOSTIC_DETECTION.into(),
        ..Default::default()
    };
    if !q.session_id.is_empty() && q.session_id != data.session_id {
        return Err(Error::conflict(
            "diagnostic session changed; query the new run without a cursor",
        ));
    }
    if q.cursor > data.revision {
        return Err(Error::invalid(
            "cursor exceeds the session's latest revision",
        ));
    }
    let mut matches: Vec<Diagnostic> = Vec::new();
    for item in &data.items {
        if item.severity == "error" {
            out.error_groups += 1;
        } else {
            out.warning_groups += 1;
        }
        if q.id != 0 && item.id != q.id {
            continue;
        }
        if q.command_id != 0 && item.command_id != q.command_id {
            continue;
        }
        if !q.severity.is_empty() && item.severity != q.severity {
            continue;
        }
        if q.id == 0 && item.revision <= q.cursor {
            continue;
        }
        let mut item = item.clone();
        if q.id == 0 {
            item.context.clear();
        }
        matches.push(item);
    }
    if q.id != 0 && matches.is_empty() {
        return Err(Error::not_found("diagnostic not found in this session"));
    }
    matches.sort_by_key(|m| m.revision);
    let limit = if q.limit == 0 { 10 } else { q.limit as usize };
    if matches.len() > limit {
        matches.truncate(limit);
        out.has_more = true;
        out.next_cursor = matches[matches.len() - 1].revision;
    }
    out.items.extend(matches);
    Ok(out)
}

impl Runner {
    /// Detected problems of an app's current run, or of its last retained one
    /// after a restart. Blocking (database).
    pub fn diagnostics(&self, q: &DiagnosticsQuery) -> Result<DiagnosticsResult> {
        if q.limit < 0 || q.limit > 20 || q.cursor < 0 || q.id < 0 || q.command_id < 0 {
            return Err(Error::invalid(
                "limit must be 0..20; cursor and ids must be nonnegative",
            ));
        }
        if !q.severity.is_empty() && q.severity != "error" && q.severity != "warning" {
            return Err(Error::invalid("severity must be error or warning"));
        }
        if (q.cursor > 0 || q.id > 0) && q.session_id.is_empty() {
            return Err(Error::invalid(
                "sessionId is required with a cursor or diagnostic id",
            ));
        }
        let db = self.db();
        db_call(db, |c| c.get_app_t(q.app_id))?;
        if let Some(diag) = self.session_diagnostics(q.app_id) {
            return diag.query(q);
        }
        let raw = db_call(db, |c| c.get_runner_diagnostics(q.app_id))?
            .ok_or_else(|| Error::not_found("no retained diagnostic session for this app"))?;
        let data: DiagnosticSnapshot =
            serde_json::from_str(&raw).map_err(|e| Error::failed(e.to_string()))?;
        query_diagnostics(&data, q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Session;
    use crate::testutil::TestEnv;
    use base64::Engine;
    use wm_api::Kind;
    use wm_api::types::KIND_DEV;

    struct Fixture {
        env: TestEnv,
        runner: Runner,
        session: Arc<Session>,
        app_id: i64,
        set_id: i64,
    }

    impl Fixture {
        fn diag(&self) -> &Arc<RunDiagnostics> {
            self.session.diagnostics.as_ref().unwrap()
        }
    }

    fn fixture() -> Fixture {
        let env = TestEnv::new();
        let db = env.db.clone();
        let ws = db
            .with(|q| q.create_workspace_t("diagnostics", None, None))
            .unwrap();
        let app = db
            .with(|q| q.create_app_t(ws.id, "app", &std::env::temp_dir().to_string_lossy()))
            .unwrap();
        let set = db.with(|q| q.resolve_active(app.id)).unwrap();
        let mut s = Session::bare(app.id, "first", set.id, KIND_DEV);
        s.diagnostics =
            Some(RunDiagnostics::new(db.clone(), app.id, "first", set.id, KIND_DEV).unwrap());
        let session = Arc::new(s);
        let runner = Runner::new(db, None, None);
        runner.insert_session(session.clone());
        Fixture {
            env,
            runner,
            session,
            app_id: app.id,
            set_id: set.id,
        }
    }

    fn q(app_id: i64) -> DiagnosticsQuery {
        DiagnosticsQuery {
            app_id,
            ..Default::default()
        }
    }

    #[test]
    fn matchers() {
        struct Case(&'static str, &'static str, &'static str, i64, i64);
        for Case(line, severity, file, row, col) in [
            Case(
                "main.go:12:3: undefined: missing",
                "error",
                "main.go",
                12,
                3,
            ),
            Case(
                r"C:\src\app.ts(4,9): error TS2322: wrong type",
                "error",
                r"C:\src\app.ts",
                4,
                9,
            ),
            Case(
                "src/app.ts:8:2: warning: unused variable",
                "warning",
                "src/app.ts",
                8,
                2,
            ),
            Case("TypeError: cannot read properties", "error", "", 0, 0),
            Case("panic: broken", "error", "", 0, 0),
            Case(
                "listen EADDRINUSE: address already in use",
                "error",
                "",
                0,
                0,
            ),
            Case(
                r#"{"level":"ERROR","msg":"connection refused"}"#,
                "error",
                "",
                0,
                0,
            ),
            Case(r#"{"level":"info","msg":"error count 3"}"#, "", "", 0, 0),
            Case("Found 0 errors. Watching for file changes.", "", "", 0, 0),
            Case("errors: 0", "", "", 0, 0),
            Case("server listening at http://localhost:5174", "", "", 0, 0),
            Case("environment loaded", "", "", 0, 0),
        ] {
            let (d, ok) = parse_diagnostic(line);
            assert!(
                ok == !severity.is_empty()
                    && d.severity == severity
                    && d.file == file
                    && d.line == row
                    && d.column == col,
                "{line}: got {d:?}, detected={ok}"
            );
        }
    }

    #[test]
    fn shutdown_flush_and_persistence_failure() {
        let f = fixture();
        f.diag().failure(1, "captured before shutdown");
        f.runner.stop_all();
        let restarted = Runner::new(f.env.db.clone(), None, None);
        let retained = restarted.diagnostics(&q(f.app_id)).unwrap();
        assert_eq!(retained.items.len(), 1, "shutdown snapshot: {retained:?}");
        f.env
            .db
            .with_conn(|c| {
                c.execute_batch(
                    "CREATE TRIGGER fail_diagnostic_save BEFORE UPDATE ON runner_diagnostics BEGIN SELECT RAISE(FAIL, 'simulated write failure'); END",
                )?;
                Ok(())
            })
            .unwrap();
        f.diag().failure(1, "new error during disk failure");
        f.diag().persist();
        let result = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            !result.persistence_error.is_empty() && result.items.len() == 2,
            "persistence failure hidden: {result:?}"
        );
        f.env
            .db
            .with_conn(|c| {
                c.execute_batch("DROP TRIGGER fail_diagnostic_save")?;
                Ok(())
            })
            .unwrap();
        f.diag().persist();
        let result = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            result.persistence_error.is_empty(),
            "persistence did not recover: {result:?}"
        );
    }

    #[test]
    fn outlive_scrollback_and_persist() {
        let f = fixture();
        let s = &f.session;
        let chunks = [
            "starting\r\n\x1b[3",
            "1mTypeEr",
            "ror: broken\x1b[0m\r\n",
            "    at start (app.js:2:1)\r\n",
            "ready\r\nTypeError: broken\r\n",
        ];
        for chunk in chunks {
            f.runner.emit_output(s, 11, chunk.as_bytes());
            f.diag().feed(11, chunk.as_bytes(), false);
        }
        f.runner
            .emit_output(s, 11, "ordinary output\n".repeat(200_000).as_bytes());
        let output = base64::engine::general_purpose::STANDARD
            .decode(f.runner.get_output(f.app_id, 11).data)
            .unwrap();
        assert!(
            !String::from_utf8_lossy(&output).contains("TypeError"),
            "test did not evict error from terminal"
        );
        let page = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            page.items.len() == 1 && page.items[0].count == 2 && page.items[0].context.is_empty(),
            "summary: {page:?}"
        );
        let detail = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                session_id: "first".into(),
                id: page.items[0].id,
                ..Default::default()
            })
            .unwrap();
        assert!(
            detail.items[0].context.contains("at start"),
            "detail: {detail:?}"
        );
        f.diag().persist();
        let restarted = Runner::new(f.env.db.clone(), None, None);
        let retained = restarted.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            retained.items.len() == 1 && retained.items[0].count == 2,
            "retained: {retained:?}"
        );
        // An old run flushing late cannot overwrite a newer run's snapshot.
        let _newer =
            RunDiagnostics::new(f.env.db.clone(), f.app_id, "second", f.set_id, KIND_DEV).unwrap();
        f.diag().failure(11, "late old error");
        f.diag().persist();
        let retained = restarted.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            retained.session_id == "second" && retained.items.is_empty(),
            "session overwritten: {retained:?}"
        );
        f.env.db.with(|c| c.delete_app(f.app_id)).unwrap();
        assert!(
            f.env
                .db
                .with(|c| c.get_runner_diagnostics(f.app_id))
                .unwrap()
                .is_none(),
            "app deletion retained diagnostics"
        );
    }

    #[test]
    fn incremental_queries_and_limits() {
        let f = fixture();
        let c = f.diag();
        c.feed(1, b"error: first\nwarning: second\n", false);
        let first = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                limit: 1,
                ..Default::default()
            })
            .unwrap();
        assert!(
            first.has_more && first.items.len() == 1,
            "first page {first:?}"
        );
        let second = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                session_id: "first".into(),
                cursor: first.next_cursor,
                ..Default::default()
            })
            .unwrap();
        assert!(
            !second.has_more && second.items.len() == 1,
            "second page {second:?}"
        );
        c.feed(1, b"error: first\n", false);
        let updates = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                session_id: "first".into(),
                cursor: second.next_cursor,
                ..Default::default()
            })
            .unwrap();
        assert!(
            updates.items.len() == 1 && updates.items[0].count == 2,
            "update {updates:?}"
        );
        let filtered = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                severity: "warning".into(),
                command_id: 1,
                ..Default::default()
            })
            .unwrap();
        assert!(
            filtered.items.len() == 1 && filtered.error_groups == 1 && filtered.warning_groups == 1,
            "filtered {filtered:?}"
        );
        let bad = |mut query: DiagnosticsQuery| {
            query.app_id = f.app_id;
            query
        };
        for query in [
            DiagnosticsQuery {
                cursor: 1,
                ..Default::default()
            },
            DiagnosticsQuery {
                id: 1,
                ..Default::default()
            },
            DiagnosticsQuery {
                limit: 21,
                ..Default::default()
            },
            DiagnosticsQuery {
                cursor: -1,
                ..Default::default()
            },
            DiagnosticsQuery {
                command_id: -1,
                ..Default::default()
            },
            DiagnosticsQuery {
                severity: "info".into(),
                ..Default::default()
            },
            DiagnosticsQuery {
                session_id: "old".into(),
                cursor: 1,
                ..Default::default()
            },
            DiagnosticsQuery {
                session_id: "first".into(),
                cursor: 999,
                ..Default::default()
            },
        ] {
            let query = bad(query);
            assert!(f.runner.diagnostics(&query).is_err(), "accepted {query:?}");
        }
        let stale = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                session_id: "old".into(),
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(stale.kind, Kind::Conflict, "stale session: {stale}");
        for i in 0..MAX_DIAGNOSTICS + 5 {
            c.failure(1, &format!("failure {i}"));
        }
        let page = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            page.dropped == 7 && page.occurrences == (MAX_DIAGNOSTICS + 8) as i64,
            "retention {page:?}"
        );
    }

    #[test]
    fn multiline_and_truncation() {
        let f = fixture();
        let c = f.diag();
        c.feed(
            1,
            b"Traceback (most recent call last):\n  File \"a.py\", line 1\n    fail()\nValueError: bad\n",
            false,
        );
        c.feed(
            1,
            b"Traceback (most recent call last):\n  File \"b.py\", line 2\nTypeError: other\n",
            false,
        );
        c.feed(
            2,
            b"panic: broken\n\ngoroutine 1 [running]:\nmain.main()\n\tC:/src/main.go:2 +0x1\n",
            true,
        );
        c.feed(
            3,
            format!("error: {}", "界".repeat(40000)).as_bytes(),
            false,
        );
        c.feed(3, b"", true);
        let page = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            page.items.len() == 4 && page.input_truncated,
            "multiline {page:?}"
        );
        for item in &page.items {
            let detail = f
                .runner
                .diagnostics(&DiagnosticsQuery {
                    app_id: f.app_id,
                    session_id: "first".into(),
                    id: item.id,
                    ..Default::default()
                })
                .unwrap();
            let context = &detail.items[0].context;
            assert!(context.len() <= MAX_DIAGNOSTIC_CONTEXT, "invalid context");
            if item.command_id == 2 {
                assert!(
                    context.contains("main.main()"),
                    "missing Go stack: {context}"
                );
            }
        }
        c.feed(
            4,
            format!("error: long stack\n{}", "    frame\n".repeat(2000)).as_bytes(),
            true,
        );
        let page = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                command_id: 4,
                ..Default::default()
            })
            .unwrap();
        assert!(
            page.items.len() == 1 && page.items[0].context_truncated,
            "missing context truncation flag"
        );
        c.feed(5, b"error: unfinished", true);
        let page = f
            .runner
            .diagnostics(&DiagnosticsQuery {
                app_id: f.app_id,
                command_id: 5,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(page.items.len(), 1, "unfinished last line not captured");
    }

    #[test]
    fn parallel_commands() {
        let f = fixture();
        std::thread::scope(|sc| {
            for command in 1..=4 {
                let diag = f.diag().clone();
                sc.spawn(move || {
                    for _ in 0..30 {
                        diag.feed(command, b"error: repeated\n", false);
                    }
                });
            }
        });
        let page = f.runner.diagnostics(&q(f.app_id)).unwrap();
        assert!(
            page.items.len() == 4 && page.occurrences == 120,
            "parallel {page:?}"
        );
    }

    #[test]
    fn bounded_text_keeps_characters_whole() {
        assert_eq!(bounded_text("abc", 3), ("abc".to_string(), false));
        assert_eq!(bounded_text("a界b", 2), ("a".to_string(), true));
        assert_eq!(bounded_text("a界b", 4), ("a界".to_string(), true));
    }

    #[test]
    fn snapshot_round_trips_with_null_items() {
        let s: DiagnosticSnapshot =
            serde_json::from_str(r#"{"appId":1,"sessionId":"x","items":null}"#).unwrap();
        assert!(s.items.is_empty() && s.app_id == 1);
        let json = serde_json::to_value(&s).unwrap();
        for key in [
            "appId",
            "sessionId",
            "configSetId",
            "kind",
            "revision",
            "occurrences",
            "dropped",
            "inputTruncated",
            "items",
        ] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
    }
}
