use std::io;
use std::process::Command;

/// Exit code as Go reports it: Windows codes are unsigned (0xC000013A stays
/// positive), -1 means killed by a signal.
pub(crate) fn exit_code(status: std::process::ExitStatus) -> i64 {
    match status.code() {
        #[cfg(windows)]
        Some(c) => i64::from(c as u32),
        #[cfg(not(windows))]
        Some(c) => i64::from(c),
        None => -1,
    }
}

/// Output of a finished command. `code` is -1 when the process was killed by
/// a signal (as Go's `ExitCode`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunResult {
    pub stdout: String,
    pub stderr: String,
    pub code: i64,
}

/// `CREATE_NO_WINDOW`: no console window for a child on Windows.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Keeps a child from opening a console window (Windows only; no-op elsewhere).
pub fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Starts a command without waiting for it. The child is reaped on a
/// background thread so it never lingers as a zombie.
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Runs `cmd` (program followed by arguments) to completion, capturing its
/// output. A non-zero exit is not an error; failing to start the program is.
/// An empty command yields an empty result.
pub fn run<S: AsRef<str>>(cmd: &[S]) -> io::Result<RunResult> {
    let Some((program, args)) = cmd.split_first() else {
        return Ok(RunResult::default());
    };
    let mut c = Command::new(program.as_ref());
    c.args(args.iter().map(|a| a.as_ref()));
    hide_window(&mut c);
    let out = c.output()?;
    Ok(RunResult {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: exit_code(out.status),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_command() {
        let none: [&str; 0] = [];
        assert_eq!(run(&none).unwrap(), RunResult::default());
    }

    #[test]
    fn captures_output_and_code() {
        let cmd: Vec<&str> = if cfg!(windows) {
            vec!["cmd", "/c", "echo out& echo err 1>&2& exit 3"]
        } else {
            vec!["sh", "-c", "echo out; echo err >&2; exit 3"]
        };
        let r = run(&cmd).unwrap();
        assert_eq!(r.code, 3);
        assert!(r.stdout.contains("out"));
        assert!(r.stderr.contains("err"));
    }

    #[test]
    fn missing_program_is_an_error() {
        assert!(run(&["definitely-not-a-program-wm"]).is_err());
    }
}
