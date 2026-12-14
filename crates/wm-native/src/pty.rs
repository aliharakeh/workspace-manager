use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

pub const DEFAULT_PTY_COLS: i32 = 120;
pub const DEFAULT_PTY_ROWS: i32 = 30;
/// How long `stream` waits for the last output after the process has exited.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(3);
/// How long `stream` keeps trying to unblock the reader after closing.
const REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// The per-OS pseudo-terminal: ConPTY on Windows, a pty(7) elsewhere.
pub(crate) trait PtyImpl: Send + Sync {
    fn pid(&self) -> u32;
    /// Reads output; `Ok(0)` means the output ended.
    fn read(&self, buf: &mut [u8]) -> io::Result<usize>;
    fn write(&self, data: &[u8]) -> io::Result<usize>;
    fn resize(&self, cols: u16, rows: u16) -> io::Result<()>;
    /// Blocks until the process exits and returns its exit code.
    fn wait(&self) -> io::Result<i64>;
    /// Tells the terminal the process is gone so the output pipe ends once
    /// everything has been read. It may block until that output is read.
    fn close_console(&self);
    /// Releases handles and unblocks a pending `read`. Safe to call again to
    /// retry unblocking a reader.
    fn close(&self);
}

/// A shell command running attached to a pseudo-terminal, so it behaves as in
/// a real terminal: colors, progress bars, prompts and TUIs all work.
///
/// The API is blocking: call [`Pty::stream`] on a thread of your own; `write`
/// and `resize` may be called concurrently from others.
pub struct Pty {
    imp: Arc<dyn PtyImpl>,
    closed: Mutex<bool>,
}

fn clamp_dim(v: i32) -> u16 {
    v.clamp(1, i32::from(u16::MAX)) as u16
}

impl Pty {
    /// Runs `command` with the platform shell (`sh -c`, or `cmd /d /s /c` on
    /// Windows) on a new pseudo-terminal. `env` is a full `KEY=VALUE`
    /// environment (`None` inherits ours); `cwd` may be empty. Sizes `<= 0`
    /// fall back to 120x30.
    pub fn start(
        command: &str,
        cwd: &str,
        env: Option<&[String]>,
        cols: i32,
        rows: i32,
    ) -> Result<Pty> {
        let cols = if cols <= 0 { DEFAULT_PTY_COLS } else { cols };
        let rows = if rows <= 0 { DEFAULT_PTY_ROWS } else { rows };
        let imp = crate::pty_sys::start(command, cwd, env, clamp_dim(cols), clamp_dim(rows))?;
        Ok(Pty {
            imp: Arc::from(imp),
            closed: Mutex::new(false),
        })
    }

    pub fn pid(&self) -> u32 {
        self.imp.pid()
    }

    /// Sends keystrokes to the process.
    pub fn write(&self, data: &[u8]) -> Result<usize> {
        let closed = self.closed.lock().unwrap();
        if *closed {
            return Err(Error::msg("Terminal is closed"));
        }
        Ok(self.imp.write(data)?)
    }

    /// Changes the terminal size; a closed terminal is ignored.
    pub fn resize(&self, cols: i32, rows: i32) -> Result<()> {
        if cols <= 0 || rows <= 0 {
            return Err(Error::Msg(format!("Invalid terminal size {cols}x{rows}")));
        }
        let closed = self.closed.lock().unwrap();
        if *closed {
            return Ok(());
        }
        Ok(self.imp.resize(clamp_dim(cols), clamp_dim(rows))?)
    }

    /// Passes the process output to `on_data` until the process has exited and
    /// its output is drained, then returns the exit code. `on_data` runs on one
    /// thread, in order. Call it once.
    pub fn stream<F>(&self, mut on_data: F) -> Result<i64>
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        // The reader only moves bytes from the pipe into `pending`; the
        // consumer hands everything that accumulated to `on_data` in one
        // call. The pipe keeps draining while `on_data` works, and `pending`
        // is bounded (the reader waits when it is full).
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let stop = Arc::new(AtomicBool::new(false));
        let queue = Arc::new(Queue::default());
        {
            let imp = Arc::clone(&self.imp);
            let stop = Arc::clone(&stop);
            let queue = Arc::clone(&queue);
            std::thread::spawn(move || {
                let mut buf = vec![0u8; READ_CHUNK];
                loop {
                    let n = match imp.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    if stop.load(Ordering::Acquire) || !queue.push(&buf[..n], &stop) {
                        break;
                    }
                }
                queue.finish();
            });
        }
        let consumer = {
            let queue = Arc::clone(&queue);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let _done = done_tx;
                let mut spare = Vec::new();
                while let Some(batch) = queue.take(&mut spare, &stop) {
                    on_data(&batch);
                    spare = batch;
                    spare.clear();
                }
            })
        };

        let code = self.imp.wait();
        // The process is gone: closing the console ends the output pipe once
        // the reader has consumed everything the process printed.
        {
            let imp = Arc::clone(&self.imp);
            std::thread::spawn(move || imp.close_console());
        }
        let mut reader_done = matches!(
            done_rx.recv_timeout(DRAIN_TIMEOUT),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );

        *self.closed.lock().unwrap() = true;
        self.imp.close();
        let start = Instant::now();
        while !reader_done {
            if !matches!(
                done_rx.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ) {
                reader_done = true;
                continue;
            }
            if start.elapsed() > REAP_TIMEOUT {
                // A reader still blocked (a grandchild keeps the pty open on
                // unix): deliver what was read, stop forwarding and let the
                // reader end on its own.
                stop.store(true, Ordering::Release);
                queue.wake();
                let _ = consumer.join();
                return Ok(code?);
            }
            self.imp.close();
        }
        // The consumer ends after the reader, once everything was delivered.
        let _ = consumer.join();
        Ok(code?)
    }
}

/// Size of one pipe read.
const READ_CHUNK: usize = 32 * 1024;
/// The reader waits while this much output is waiting for `on_data`, so one
/// batch is at most this plus one read.
const MAX_PENDING: usize = 128 * 1024;

/// Output read but not yet delivered, shared by the reader and the consumer.
#[derive(Default)]
struct Queue {
    state: Mutex<QueueState>,
    cond: Condvar,
}

#[derive(Default)]
struct QueueState {
    data: Vec<u8>,
    finished: bool,
}

impl Queue {
    fn lock(&self) -> std::sync::MutexGuard<'_, QueueState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Appends output, waiting while the queue is full. False when stopped.
    fn push(&self, bytes: &[u8], stop: &AtomicBool) -> bool {
        let mut g = self.lock();
        while g.data.len() >= MAX_PENDING {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            g = self.cond.wait(g).unwrap_or_else(|e| e.into_inner());
        }
        g.data.extend_from_slice(bytes);
        drop(g);
        self.cond.notify_all();
        true
    }

    /// The output has ended.
    fn finish(&self) {
        self.lock().finished = true;
        self.cond.notify_all();
    }

    fn wake(&self) {
        let _g = self.lock();
        self.cond.notify_all();
    }

    /// Waits for output and returns all of it (swapped with `spare`), or
    /// `None` once the output ended (or was stopped) and everything was
    /// taken.
    fn take(&self, spare: &mut Vec<u8>, stop: &AtomicBool) -> Option<Vec<u8>> {
        let mut g = self.lock();
        loop {
            if !g.data.is_empty() {
                let batch = std::mem::replace(&mut g.data, std::mem::take(spare));
                drop(g);
                // The reader may be waiting for room.
                self.cond.notify_all();
                return Some(batch);
            }
            if g.finished || stop.load(Ordering::Acquire) {
                return None;
            }
            g = self.cond.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pty_command(windows: &'static str, unix: &'static str) -> &'static str {
        if cfg!(windows) { windows } else { unix }
    }

    fn start(command: &str) -> Arc<Pty> {
        let env = crate::merge_terminal_env(&Default::default());
        let dir = std::env::temp_dir();
        Arc::new(Pty::start(command, &dir.to_string_lossy(), Some(&env), 80, 24).unwrap())
    }

    type Output = Arc<Mutex<Vec<u8>>>;

    fn text(out: &Output) -> String {
        String::from_utf8_lossy(&out.lock().unwrap()).into_owned()
    }

    /// Streams on a thread of its own; the receiver yields the exit code.
    fn spawn_stream(p: &Arc<Pty>) -> (Output, mpsc::Receiver<i64>) {
        let out: Output = Arc::default();
        let (tx, rx) = mpsc::channel();
        let p = Arc::clone(p);
        let sink = Arc::clone(&out);
        std::thread::spawn(move || {
            let code = p
                .stream(move |b| sink.lock().unwrap().extend_from_slice(b))
                .unwrap();
            let _ = tx.send(code);
        });
        (out, rx)
    }

    fn stream_all(p: &Arc<Pty>) -> (String, i64) {
        let (out, rx) = spawn_stream(p);
        let code = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("pty did not finish");
        (text(&out), code)
    }

    #[test]
    fn output_and_exit_code() {
        let p = start(pty_command(
            "echo hello-pty & exit 7",
            "echo hello-pty; exit 7",
        ));
        let (out, code) = stream_all(&p);
        assert!(out.contains("hello-pty"), "output missing: {out:?}");
        assert_eq!(code, 7);
    }

    #[test]
    fn large_output_is_complete_before_exit() {
        let p = start(pty_command(
            "for /L %i in (1,1,3000) do @echo line-%i",
            "i=1; while [ $i -le 3000 ]; do echo line-$i; i=$((i+1)); done",
        ));
        let (out, code) = stream_all(&p);
        assert_eq!(code, 0);
        assert!(out.contains("line-3000"), "last line missing");
    }

    #[test]
    fn queue_batches_and_bounds() {
        let q = Arc::new(Queue::default());
        let stop = AtomicBool::new(false);
        assert!(q.push(b"ab", &stop));
        assert!(q.push(b"cd", &stop));
        let mut spare = Vec::new();
        assert_eq!(q.take(&mut spare, &stop).unwrap(), b"abcd");
        // A full queue blocks the writer until the consumer takes it.
        let writer = {
            let q = Arc::clone(&q);
            std::thread::spawn(move || {
                let stop = AtomicBool::new(false);
                let chunk = vec![1u8; READ_CHUNK];
                for _ in 0..(4 * MAX_PENDING / READ_CHUNK) {
                    assert!(q.push(&chunk, &stop));
                }
                q.finish();
            })
        };
        let mut total = 0;
        while let Some(batch) = q.take(&mut spare, &stop) {
            assert!(batch.len() <= MAX_PENDING + READ_CHUNK);
            total += batch.len();
        }
        writer.join().unwrap();
        assert_eq!(total, 4 * MAX_PENDING);
    }

    #[test]
    fn interactive() {
        // Prompts without a newline, reads a line, then echoes it back.
        let p = start(pty_command(
            "set /p ans=Name: & call echo got-%^ans%",
            "printf 'Name: '; read ans; echo got-$ans",
        ));
        let (out, rx) = spawn_stream(&p);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !text(&out).contains("Name:") {
            assert!(Instant::now() < deadline, "prompt never appeared");
            std::thread::sleep(Duration::from_millis(20));
        }
        p.write(b"bob\r").unwrap();
        let code = rx
            .recv_timeout(Duration::from_secs(20))
            .expect("command did not finish after input");
        let out = text(&out);
        assert!(
            code == 0 && out.contains("got-bob"),
            "code={code} output={out:?}"
        );
    }

    #[test]
    fn kill_ends_the_stream() {
        let p = start(pty_command("ping -n 30 127.0.0.1", "sleep 30"));
        let pid = i64::from(p.pid());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let _ = crate::kill_pid(pid);
        });
        let start = Instant::now();
        let _ = stream_all(&p);
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "kill did not end the stream"
        );
    }

    #[test]
    fn resize() {
        let p = start(pty_command("ping -n 3 127.0.0.1", "sleep 2"));
        p.resize(100, 30).unwrap();
        assert!(p.resize(0, 30).is_err(), "invalid size must be rejected");
        let _ = stream_all(&p);
        p.resize(90, 20).expect("resize after exit must be ignored");
        assert!(p.write(b"x").is_err(), "write after exit must fail");
    }

    #[test]
    fn cwd_and_env_are_applied() {
        let dir = tempfile::tempdir().unwrap();
        let env = crate::merge_terminal_env(
            &[("WM_PTY_TEST".to_string(), "marker-42".to_string())].into(),
        );
        let cmd = pty_command("echo %WM_PTY_TEST% & cd", "echo $WM_PTY_TEST; pwd");
        let p = Arc::new(Pty::start(cmd, &dir.path().to_string_lossy(), Some(&env), 0, 0).unwrap());
        let (out, code) = stream_all(&p);
        assert_eq!(code, 0);
        assert!(out.contains("marker-42"), "{out:?}");
        let leaf = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(out.contains(&leaf), "{out:?}");
    }

    #[test]
    fn quoted_command_keeps_its_quotes() {
        let p = start(pty_command(
            r#"echo "a b" & exit 0"#,
            r#"echo "a b"; exit 0"#,
        ));
        let (out, code) = stream_all(&p);
        assert_eq!(code, 0);
        assert!(out.contains("a b"), "{out:?}");
    }
}
