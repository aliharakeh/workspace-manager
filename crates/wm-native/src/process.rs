use std::collections::{BTreeMap, HashMap};

use crate::error::{Error, Result};
use crate::run::{RunResult, run};

fn is_process_gone(detail: &str) -> bool {
    let lower = detail.to_lowercase();
    lower.contains("not found")
        || lower.contains("not running")
        || lower.contains("no such process")
        || lower.contains("no matching")
}

fn failure_detail(r: &RunResult) -> String {
    let d = r.stderr.trim();
    if d.is_empty() { r.stdout.trim() } else { d }.to_string()
}

fn kill_unix_tree(pid: i64) -> Result<()> {
    if let Ok(children) = run(&["pgrep", "-P", &pid.to_string()])
        && children.code == 0
    {
        for line in children.stdout.split('\n') {
            if let Ok(child) = line.trim().parse::<i64>()
                && child > 0
            {
                let _ = kill_unix_tree(child);
            }
        }
    }
    let result = run(&["kill", "-9", &pid.to_string()])?;
    if result.code != 0 {
        let mut detail = failure_detail(&result);
        if !is_process_gone(&detail) {
            if detail.is_empty() {
                detail = format!("kill failed for pid {pid}");
            }
            return Err(Error::Msg(detail));
        }
    }
    Ok(())
}

/// Kills a process and its descendants (`taskkill /T /F` on Windows, SIGKILL
/// down the `pgrep -P` tree elsewhere). A process that is already gone is
/// not an error.
pub fn kill_pid(pid: i64) -> Result<()> {
    if pid <= 0 {
        return Err(Error::msg("Invalid pid"));
    }
    if pid == i64::from(std::process::id()) {
        return Err(Error::msg("Refusing to kill the Workspace Manager process"));
    }
    if cfg!(windows) {
        let result = run(&["taskkill", "/PID", &pid.to_string(), "/T", "/F"])?;
        if result.code != 0 {
            let mut detail = failure_detail(&result);
            if is_process_gone(&detail) {
                return Ok(());
            }
            if detail.is_empty() {
                detail = format!("taskkill failed for pid {pid}");
            }
            return Err(Error::Msg(detail));
        }
        return Ok(());
    }
    kill_unix_tree(pid)
}

/// Returns the process environment plus `app_env`, set up for a terminal:
/// colors stay on and TERM tells programs what they can render. Keys match
/// case-insensitively (as Windows does); a replaced entry keeps its position.
pub fn merge_terminal_env(app_env: &HashMap<String, String>) -> Vec<String> {
    merge_env(
        std::env::vars_os()
            .map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.to_string_lossy()))
            .collect(),
        app_env,
    )
}

fn merge_env(mut env: Vec<String>, app_env: &HashMap<String, String>) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, kv) in env.iter().enumerate() {
        if let Some(eq) = kv.find('=')
            && eq > 0
        {
            seen.insert(kv[..eq].to_uppercase(), i);
        }
    }
    let mut set = |key: &str, value: &str| {
        let entry = format!("{key}={value}");
        let k = key.to_uppercase();
        if let Some(&i) = seen.get(&k) {
            env[i] = entry;
        } else {
            seen.insert(k, env.len());
            env.push(entry);
        }
    };
    // Sorted so colliding keys ("path" and "PATH") resolve deterministically.
    let sorted: BTreeMap<_, _> = app_env.iter().collect();
    for (k, v) in sorted {
        set(k, v);
    }
    set("PYTHONUNBUFFERED", "1");
    for (key, value) in [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")] {
        if !app_env.contains_key(key) {
            set(key, value);
        }
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_gone_detection() {
        assert!(is_process_gone("ERROR: The process \"1\" not found."));
        assert!(is_process_gone("kill: (1): No such process"));
        assert!(is_process_gone("No matching processes"));
        assert!(!is_process_gone("Access is denied"));
    }

    #[test]
    fn kill_pid_validates() {
        assert_eq!(kill_pid(0).unwrap_err().to_string(), "Invalid pid");
        assert_eq!(kill_pid(-4).unwrap_err().to_string(), "Invalid pid");
        let own = i64::from(std::process::id());
        assert!(
            kill_pid(own)
                .unwrap_err()
                .to_string()
                .contains("Refusing to kill")
        );
    }

    #[test]
    fn merge_env_overrides_and_defaults() {
        let base = vec![
            "=C:=C:\\x".to_string(),
            "Path=/bin".to_string(),
            "TERM=dumb".to_string(),
        ];
        let app: HashMap<_, _> = [("PATH".to_string(), "/app".to_string())].into();
        let out = merge_env(base, &app);
        assert_eq!(out[0], "=C:=C:\\x");
        assert_eq!(out[1], "PATH=/app");
        assert_eq!(out[2], "TERM=xterm-256color");
        assert!(out.contains(&"PYTHONUNBUFFERED=1".to_string()));
        assert!(out.contains(&"COLORTERM=truecolor".to_string()));
    }

    #[test]
    fn merge_env_keeps_app_term() {
        let app: HashMap<_, _> = [("TERM".to_string(), "vt100".to_string())].into();
        let out = merge_env(vec![], &app);
        assert!(out.contains(&"TERM=vt100".to_string()));
        assert!(!out.iter().any(|e| e == "TERM=xterm-256color"));
    }
}
