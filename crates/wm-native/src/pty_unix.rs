//! pty(7) through `portable-pty`.

use std::io::{self, Read, Write};
use std::sync::Mutex;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::error::{Error, Result};
use crate::pty::PtyImpl;

struct UnixPty {
    pid: u32,
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    reader: Mutex<Option<Box<dyn Read + Send>>>,
    child: Mutex<Option<Box<dyn Child + Send + Sync>>>,
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        rows,
        cols,
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn pty_err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

pub(crate) fn start(
    command: &str,
    cwd: &str,
    env: Option<&[String]>,
    cols: u16,
    rows: u16,
) -> Result<Box<dyn PtyImpl>> {
    let pair = native_pty_system()
        .openpty(size(cols, rows))
        .map_err(|e| Error::Msg(e.to_string()))?;
    let mut cmd = CommandBuilder::new("sh");
    cmd.args(["-c", command]);
    if !cwd.is_empty() {
        cmd.cwd(cwd);
    }
    if let Some(env) = env {
        cmd.env_clear();
        for kv in env {
            if let Some((k, v)) = kv.split_once('=')
                && !k.is_empty()
            {
                cmd.env(k, v);
            }
        }
    }
    let child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| Error::Msg(format!("Failed to start {command:?}: {e}")))?;
    // Our copy of the slave must go: the master only reports EIO once every
    // slave descriptor is closed.
    drop(pair.slave);
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| Error::Msg(e.to_string()))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|e| Error::Msg(e.to_string()))?;
    Ok(Box::new(UnixPty {
        pid: child.process_id().unwrap_or(0),
        master: Mutex::new(Some(pair.master)),
        writer: Mutex::new(Some(writer)),
        reader: Mutex::new(Some(reader)),
        child: Mutex::new(Some(child)),
    }))
}

impl PtyImpl for UnixPty {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        // Only the stream thread reads, so holding the lock is fine. The
        // master reports EIO once the process and its children are gone.
        let mut guard = self.reader.lock().unwrap();
        match guard.as_mut() {
            Some(r) => r.read(buf),
            None => Ok(0),
        }
    }

    fn write(&self, data: &[u8]) -> io::Result<usize> {
        let mut guard = self.writer.lock().unwrap();
        match guard.as_mut() {
            Some(w) => {
                w.write_all(data)?;
                w.flush()?;
                Ok(data.len())
            }
            None => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        }
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        match self.master.lock().unwrap().as_ref() {
            Some(m) => m.resize(size(cols, rows)).map_err(pty_err),
            None => Ok(()),
        }
    }

    fn wait(&self) -> io::Result<i64> {
        let mut child = self
            .child
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| io::Error::other("already waited"))?;
        let status = child.wait()?;
        Ok(i64::from(status.exit_code()))
    }

    // The master side reports EIO once the process and its children are gone.
    fn close_console(&self) {}

    fn close(&self) {
        self.writer.lock().unwrap().take();
        self.master.lock().unwrap().take();
    }
}
