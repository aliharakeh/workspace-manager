//! ConPTY pseudo-console (Windows 10 1809+), hand-written because
//! `portable-pty` cannot express what `pty.go` needs: a raw
//! `cmd /d /s /c "..."` command line, a caller-supplied environment block,
//! and the exit/close order (`ClosePseudoConsole` after the process exits
//! ends the output pipe once it has been read).

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows::Win32::System::IO::CancelIoEx;
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

use crate::error::{Error, Result};
use crate::pty::PtyImpl;

/// Buffer size requested for the ConPTY output pipe.
const OUTPUT_PIPE_SIZE: u32 = 1 << 20;

struct WinPty {
    hpc: Mutex<Option<HPCON>>,
    process: HANDLE,
    pid: u32,
    /// We write keystrokes here.
    input: HANDLE,
    /// We read terminal output here.
    output: HANDLE,
    closed: AtomicBool,
    close_once: Once,
}

// Win32 handles are plain kernel object ids, usable from any thread.
unsafe impl Send for WinPty {}
unsafe impl Sync for WinPty {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn win_err(e: windows::core::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Builds a double-NUL terminated UTF-16 environment block.
fn env_block(env: &[String]) -> Vec<u16> {
    let mut block: Vec<u16> = Vec::new();
    for kv in env {
        block.extend(kv.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

pub(crate) fn start(
    command: &str,
    cwd: &str,
    env: Option<&[String]>,
    cols: u16,
    rows: u16,
) -> Result<Box<dyn PtyImpl>> {
    unsafe {
        let (mut in_read, mut in_write) = (HANDLE::default(), HANDLE::default());
        let (mut out_read, mut out_write) = (HANDLE::default(), HANDLE::default());
        CreatePipe(&mut in_read, &mut in_write, None, 0)
            .map_err(|e| Error::Msg(format!("CreatePipe: {e}")))?;
        // A large output buffer lets a chatty process keep writing while the
        // reader hands the previous batch on.
        if let Err(e) = CreatePipe(&mut out_read, &mut out_write, None, OUTPUT_PIPE_SIZE) {
            let _ = CloseHandle(in_read);
            let _ = CloseHandle(in_write);
            return Err(Error::Msg(format!("CreatePipe: {e}")));
        }
        let size = COORD {
            X: cols as i16,
            Y: rows as i16,
        };
        let hpc = CreatePseudoConsole(size, in_read, out_write, 0);
        // The console owns its ends now. Keeping ours open would stop the
        // output pipe from ever reaching EOF.
        let _ = CloseHandle(in_read);
        let _ = CloseHandle(out_write);
        let hpc = match hpc {
            Ok(h) => h,
            Err(e) => {
                let _ = CloseHandle(in_write);
                let _ = CloseHandle(out_read);
                return Err(Error::Msg(format!("ConPTY is not available: {e}")));
            }
        };
        let fail = |err: Error| {
            ClosePseudoConsole(hpc);
            let _ = CloseHandle(in_write);
            let _ = CloseHandle(out_read);
            err
        };

        // Attribute list with the pseudo-console.
        let mut list_size = 0usize;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut list_size);
        let mut list_buf = vec![0u8; list_size];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(list_buf.as_mut_ptr().cast::<c_void>());
        if let Err(e) = InitializeProcThreadAttributeList(Some(list), 1, None, &mut list_size) {
            return Err(fail(Error::Msg(e.to_string())));
        }
        struct ListGuard(LPPROC_THREAD_ATTRIBUTE_LIST);
        impl Drop for ListGuard {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) };
            }
        }
        let _guard = ListGuard(list);
        if let Err(e) = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
            Some(hpc.0 as *const c_void),
            size_of::<HPCON>(),
            None,
            None,
        ) {
            return Err(fail(Error::Msg(e.to_string())));
        }

        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list;
        // Null standard handles: without this a child inherits our own
        // redirected stdio instead of the pseudo-console.
        si.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;

        let shell = std::env::var("ComSpec")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| r"C:\Windows\System32\cmd.exe".to_string());
        // /s makes cmd strip exactly the outer quotes, so the command keeps
        // its own.
        let mut cmdline = wide(&format!("\"{shell}\" /d /s /c \"{command}\""));
        let dir = (!cwd.is_empty()).then(|| wide(cwd));
        let block = env.map(env_block);
        let mut flags = EXTENDED_STARTUPINFO_PRESENT;
        if block.is_some() {
            flags |= CREATE_UNICODE_ENVIRONMENT;
        }
        let mut pi = PROCESS_INFORMATION::default();
        if let Err(e) = CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(cmdline.as_mut_ptr())),
            None,
            None,
            false,
            flags,
            block.as_ref().map(|b| b.as_ptr().cast::<c_void>()),
            dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
            &si.StartupInfo,
            &mut pi,
        ) {
            return Err(fail(Error::Msg(format!(
                "Failed to start {command:?}: {e}"
            ))));
        }
        let _ = CloseHandle(pi.hThread);
        Ok(Box::new(WinPty {
            hpc: Mutex::new(Some(hpc)),
            process: pi.hProcess,
            pid: pi.dwProcessId,
            input: in_write,
            output: out_read,
            closed: AtomicBool::new(false),
            close_once: Once::new(),
        }))
    }
}

impl PtyImpl for WinPty {
    fn pid(&self) -> u32 {
        self.pid
    }

    fn read(&self, buf: &mut [u8]) -> io::Result<usize> {
        if self.closed.load(Ordering::Acquire) {
            return Ok(0);
        }
        let mut n = 0u32;
        let res = unsafe { ReadFile(self.output, Some(buf), Some(&mut n), None) };
        // A broken pipe (the console closed) or a cancelled read is the end
        // of the output, not a failure.
        match res {
            Ok(()) => Ok(n as usize),
            Err(_) if n > 0 => Ok(n as usize),
            Err(_) => Ok(0),
        }
    }

    fn write(&self, data: &[u8]) -> io::Result<usize> {
        let mut n = 0u32;
        unsafe { WriteFile(self.input, Some(data), Some(&mut n), None) }.map_err(win_err)?;
        Ok(n as usize)
    }

    fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let guard = self.hpc.lock().unwrap();
        let Some(hpc) = *guard else {
            return Ok(());
        };
        let size = COORD {
            X: cols as i16,
            Y: rows as i16,
        };
        unsafe { ResizePseudoConsole(hpc, size) }.map_err(win_err)
    }

    fn wait(&self) -> io::Result<i64> {
        unsafe {
            WaitForSingleObject(self.process, INFINITE);
            let mut code = 0u32;
            GetExitCodeProcess(self.process, &mut code).map_err(win_err)?;
            Ok(i64::from(code))
        }
    }

    fn close_console(&self) {
        let hpc = self.hpc.lock().unwrap().take();
        if let Some(hpc) = hpc {
            unsafe { ClosePseudoConsole(hpc) };
        }
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // Unblock a read that is still waiting. Safe to repeat. The output
        // handle itself is released in Drop, after the reader is gone.
        let _ = unsafe { CancelIoEx(self.output, None) };
        self.close_once.call_once(|| unsafe {
            let _ = CloseHandle(self.input);
            let _ = CloseHandle(self.process);
        });
    }
}

impl Drop for WinPty {
    fn drop(&mut self) {
        self.close_console();
        self.close();
        unsafe {
            let _ = CloseHandle(self.output);
        }
    }
}
