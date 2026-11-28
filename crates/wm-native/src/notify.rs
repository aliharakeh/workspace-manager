use std::process::Command;

use crate::run::{hide_window, spawn_detached};

/// Sends a best-effort OS notification. It never fails: notification problems
/// must not interrupt the runner. An empty (after trimming) title is ignored.
///
/// Windows shows a balloon through a hidden PowerShell, macOS uses
/// `osascript`, other systems `notify-send`.
pub fn notify(title: &str, body: &str) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    let Some(mut cmd) = command(title, body) else {
        return;
    };
    hide_window(&mut cmd);
    let _ = spawn_detached(&mut cmd);
}

#[cfg(windows)]
fn command(title: &str, body: &str) -> Option<Command> {
    let script = "[reflection.assembly]::LoadWithPartialName('System.Windows.Forms') > $null; \
        [reflection.assembly]::LoadWithPartialName('System.Drawing') > $null; \
        $n = New-Object System.Windows.Forms.NotifyIcon; $n.Icon = [System.Drawing.SystemIcons]::Information; \
        $n.Visible = $true; $n.ShowBalloonTip(10000, $env:WM_NOTIFY_TITLE, $env:WM_NOTIFY_BODY, 'Info'); \
        Start-Sleep -Seconds 10; $n.Dispose()";
    let mut c = Command::new("powershell");
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        script,
    ])
    .env("WM_NOTIFY_TITLE", title)
    .env("WM_NOTIFY_BODY", body);
    Some(c)
}

#[cfg(target_os = "macos")]
fn command(title: &str, body: &str) -> Option<Command> {
    let script = format!(
        "display notification {} with title {}",
        quote_apple_script(body),
        quote_apple_script(title)
    );
    let mut c = Command::new("osascript");
    c.args(["-e", &script]);
    Some(c)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn command(title: &str, body: &str) -> Option<Command> {
    let mut c = Command::new("notify-send");
    c.args([title, body]);
    Some(c)
}

#[cfg(any(target_os = "macos", test))]
fn quote_apple_script(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_script_quoting() {
        assert_eq!(quote_apple_script(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn blank_title_is_ignored() {
        notify("   ", "body");
    }
}
