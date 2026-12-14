use std::collections::{HashMap, HashSet};

use crate::error::{Error, Result};
use crate::run::{RunResult, run};

pub const USER_PORT_MIN: i64 = 1024;
pub const USER_PORT_MAX: i64 = 49151;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListeningProcess {
    pub port: i64,
    pub pid: i64,
    pub name: String,
}

fn parse_local_port(address: &str) -> Option<i64> {
    let i = address.rfind(':')?;
    address[i + 1..].parse::<i64>().ok()
}

fn is_user_port(port: i64) -> bool {
    (USER_PORT_MIN..=USER_PORT_MAX).contains(&port)
}

/// Drops non-user ports and pid <= 0, removes duplicate (port, pid) pairs and
/// sorts by port, then pid.
fn finalize_entries(entries: Vec<ListeningProcess>) -> Vec<ListeningProcess> {
    let mut seen = HashSet::new();
    let mut out: Vec<ListeningProcess> = entries
        .into_iter()
        .filter(|e| is_user_port(e.port) && e.pid > 0)
        .filter(|e| seen.insert((e.port, e.pid)))
        .collect();
    out.sort_by_key(|e| (e.port, e.pid));
    out
}

/// Parses `tasklist /FO CSV /NH` output into pid -> image name for the
/// wanted pids.
pub fn parse_tasklist(stdout: &str, wanted: &HashSet<i64>) -> HashMap<i64, String> {
    let mut names = HashMap::new();
    for line in stdout.split('\n') {
        let line = line.trim_end_matches('\r');
        if !line.starts_with('"') {
            continue;
        }
        let mut parts = line.splitn(3, "\",\"");
        let (Some(first), Some(second)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = first.strip_prefix('"').unwrap_or(first);
        let Ok(pid) = second.trim_matches('"').parse::<i64>() else {
            continue;
        };
        if wanted.contains(&pid) {
            names.insert(pid, name.to_string());
        }
    }
    names
}

fn windows_process_names(pids: &[i64]) -> HashMap<i64, String> {
    let wanted: HashSet<i64> = pids.iter().copied().collect();
    if wanted.is_empty() {
        return HashMap::new();
    }
    match run(&["tasklist", "/FO", "CSV", "/NH"]) {
        Ok(res) if !(res.code != 0 && res.stdout.trim().is_empty()) => {
            parse_tasklist(&res.stdout, &wanted)
        }
        _ => HashMap::new(),
    }
}

/// Parses `netstat -ano -p TCP` output into (port, pid) of LISTENING sockets.
pub fn parse_netstat(stdout: &str) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for line in stdout.split('\n') {
        let parts: Vec<&str> = line.trim_end_matches('\r').split_whitespace().collect();
        if parts.len() < 5 || parts[0] != "TCP" || parts[3] != "LISTENING" {
            continue;
        }
        let Some(port) = parse_local_port(parts[1]) else {
            continue;
        };
        let Ok(pid) = parts[4].parse::<i64>() else {
            continue;
        };
        out.push((port, pid));
    }
    out
}

fn named_entries(raw: Vec<(i64, i64)>, names: &HashMap<i64, String>) -> Vec<ListeningProcess> {
    raw.into_iter()
        .map(|(port, pid)| ListeningProcess {
            port,
            pid,
            name: names
                .get(&pid)
                .filter(|n| !n.is_empty())
                .cloned()
                .unwrap_or_else(|| "Unknown".to_string()),
        })
        .collect()
}

/// Native listing: IPv4 and IPv6 listeners from `GetExtendedTcpTable`, process
/// names from one Toolhelp snapshot. A port listening on both families with the
/// same pid collapses to one entry in `finalize_entries`.
#[cfg(windows)]
mod native {
    use std::collections::{HashMap, HashSet};

    use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        TCP_TABLE_OWNER_PID_LISTENER,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    /// The raw table of one address family; `None` when the call fails.
    fn table(family: u32) -> Option<Vec<u64>> {
        let mut size = 0u32;
        for _ in 0..4 {
            // u64 storage keeps the table aligned for its u32 fields.
            let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
            let mut len = (buf.len() * 8) as u32;
            // SAFETY: `buf` holds `len` writable bytes.
            let rc = unsafe {
                GetExtendedTcpTable(
                    Some(buf.as_mut_ptr().cast()),
                    &mut len,
                    false,
                    family,
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                )
            };
            if rc == NO_ERROR.0 {
                return Some(buf);
            }
            if rc != ERROR_INSUFFICIENT_BUFFER.0 {
                return None;
            }
            size = len + 1024;
        }
        None
    }

    fn port_of(dw: u32) -> i64 {
        i64::from(u16::from_be(dw as u16))
    }

    /// (port, pid) of every TCP listener, IPv4 then IPv6.
    pub fn listeners() -> Option<Vec<(i64, i64)>> {
        let mut out = Vec::new();
        let v4 = table(u32::from(AF_INET.0))?;
        // SAFETY: the API filled a MIB_TCPTABLE_OWNER_PID with dwNumEntries rows.
        unsafe {
            let t = &*(v4.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
            let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
            out.extend(
                rows.iter()
                    .map(|r| (port_of(r.dwLocalPort), i64::from(r.dwOwningPid))),
            );
        }
        // IPv6 may be unavailable; IPv4 alone is still a valid answer.
        if let Some(v6) = table(u32::from(AF_INET6.0)) {
            // SAFETY: as above, for MIB_TCP6TABLE_OWNER_PID.
            unsafe {
                let t = &*(v6.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
                out.extend(
                    rows.iter()
                        .map(|r| (port_of(r.dwLocalPort), i64::from(r.dwOwningPid))),
                );
            }
        }
        Some(out)
    }

    /// Image file names (like tasklist's) of the wanted pids.
    pub fn process_names(wanted: &HashSet<i64>) -> HashMap<i64, String> {
        let mut names = HashMap::new();
        if wanted.is_empty() {
            return names;
        }
        // SAFETY: plain Toolhelp calls on a snapshot handle we close.
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return names;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut entry).is_ok();
            while ok {
                let pid = i64::from(entry.th32ProcessID);
                if wanted.contains(&pid) {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    names.insert(pid, String::from_utf16_lossy(&entry.szExeFile[..len]));
                }
                ok = Process32NextW(snap, &mut entry).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        names
    }
}

#[cfg(windows)]
fn list_listening_processes_win() -> Result<Vec<ListeningProcess>> {
    match native::listeners() {
        Some(raw) => {
            let wanted: HashSet<i64> = raw.iter().map(|r| r.1).collect();
            let names = native::process_names(&wanted);
            Ok(finalize_entries(named_entries(raw, &names)))
        }
        None => list_listening_processes_netstat(),
    }
}

#[cfg(not(windows))]
fn list_listening_processes_win() -> Result<Vec<ListeningProcess>> {
    list_listening_processes_netstat()
}

/// Fallback: `netstat` and `tasklist`.
fn list_listening_processes_netstat() -> Result<Vec<ListeningProcess>> {
    let res = run(&["netstat", "-ano", "-p", "TCP"])?;
    let raw = parse_netstat(&res.stdout);
    let pids: Vec<i64> = raw.iter().map(|r| r.1).collect();
    let names = windows_process_names(&pids);
    Ok(finalize_entries(named_entries(raw, &names)))
}

/// Parses `lsof -nP -iTCP -sTCP:LISTEN` output (header line first).
///
/// The local address is the last column, or the one before it when lsof
/// appends the `(LISTEN)` state (the Go code only handled the former, which
/// lost every row on macOS).
pub fn parse_lsof(stdout: &str) -> Vec<ListeningProcess> {
    let mut entries = Vec::new();
    for line in stdout.split('\n').skip(1) {
        let parts: Vec<&str> = line.trim_end_matches('\r').split_whitespace().collect();
        if parts.len() < 9 {
            continue;
        }
        let Ok(pid) = parts[1].parse::<i64>() else {
            continue;
        };
        let mut addr = parts[parts.len() - 1];
        if addr.starts_with('(') {
            addr = parts[parts.len() - 2];
        }
        if let Some(i) = addr.find('(') {
            addr = addr[..i].trim();
        }
        let Some(port) = parse_local_port(addr) else {
            continue;
        };
        entries.push(ListeningProcess {
            port,
            pid,
            name: parts[0].to_string(),
        });
    }
    entries
}

/// Parses `ss -lntp` output.
pub fn parse_ss(stdout: &str) -> Vec<ListeningProcess> {
    const USERS: &str = "users:((\"";
    let mut entries = Vec::new();
    for line in stdout.split('\n') {
        let line = line.trim_end_matches('\r').trim();
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(first) = parts.first() else {
            continue;
        };
        if !first.starts_with("LISTEN") && *first != "tcp" {
            continue;
        }
        let mut local = parts
            .iter()
            .find(|p| p.contains(':') && parse_local_port(p).is_some())
            .copied()
            .unwrap_or("");
        if local.is_empty() && parts.len() > 3 {
            local = parts[3];
        }
        let Some(port) = parse_local_port(local) else {
            continue;
        };
        let mut name = "Unknown".to_string();
        let mut pid = 0i64;
        if let Some(i) = line.find(USERS) {
            let rest = &line[i + USERS.len()..];
            if let Some(j) = rest.find('"') {
                name = rest[..j].to_string();
            }
            if let Some(k) = rest.find("pid=") {
                let n = &rest[k + 4..];
                let digits: String = n.chars().take_while(char::is_ascii_digit).collect();
                pid = digits.parse().unwrap_or(0);
            }
        }
        if pid <= 0 {
            continue;
        }
        entries.push(ListeningProcess { port, pid, name });
    }
    entries
}

fn run_or_default(cmd: &[&str]) -> RunResult {
    run(cmd).unwrap_or(RunResult {
        code: 1,
        ..RunResult::default()
    })
}

fn list_listening_processes_unix() -> Result<Vec<ListeningProcess>> {
    let lsof = run_or_default(&["lsof", "-nP", "-iTCP", "-sTCP:LISTEN"]);
    if lsof.code == 0 || !lsof.stdout.trim().is_empty() {
        let entries = parse_lsof(&lsof.stdout);
        if !entries.is_empty() || lsof.code == 0 {
            return Ok(finalize_entries(entries));
        }
    }
    let ss = run_or_default(&["ss", "-lntp"]);
    if ss.code == 0 || !ss.stdout.trim().is_empty() {
        let entries = parse_ss(&ss.stdout);
        if !entries.is_empty() || ss.code == 0 {
            return Ok(finalize_entries(entries));
        }
    }
    Err(Error::msg(
        "Could not list listening processes (need netstat on Windows, or lsof/ss on Unix)",
    ))
}

/// Lists TCP listeners on user ports (1024-49151), sorted by port then pid.
pub fn list_listening_processes() -> Result<Vec<ListeningProcess>> {
    if cfg!(windows) {
        list_listening_processes_win()
    } else {
        list_listening_processes_unix()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lp(port: i64, pid: i64, name: &str) -> ListeningProcess {
        ListeningProcess {
            port,
            pid,
            name: name.into(),
        }
    }

    #[test]
    fn local_port() {
        assert_eq!(parse_local_port("0.0.0.0:3000"), Some(3000));
        assert_eq!(parse_local_port("[::]:5173"), Some(5173));
        assert_eq!(parse_local_port("*:8080"), Some(8080));
        assert_eq!(parse_local_port("nocolon"), None);
        assert_eq!(parse_local_port("1.2.3.4:*"), None);
    }

    #[test]
    fn netstat_sample() {
        let out = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:135            0.0.0.0:0              LISTENING       1180\r\n  TCP    0.0.0.0:5173           0.0.0.0:0              LISTENING       4242\r\n  TCP    [::]:5173              [::]:0                 LISTENING       4242\r\n  TCP    127.0.0.1:3000         127.0.0.1:50000        ESTABLISHED     4242\r\n  TCP    127.0.0.1:3000         0.0.0.0:0              LISTENING       777\r\n  TCP    0.0.0.0:60000          0.0.0.0:0              LISTENING       9\r\n";
        let raw = parse_netstat(out);
        assert_eq!(
            raw,
            vec![
                (135, 1180),
                (5173, 4242),
                (5173, 4242),
                (3000, 777),
                (60000, 9)
            ]
        );
        let entries = raw
            .into_iter()
            .map(|(port, pid)| lp(port, pid, "x"))
            .collect();
        let got: Vec<(i64, i64)> = finalize_entries(entries)
            .iter()
            .map(|e| (e.port, e.pid))
            .collect();
        assert_eq!(got, vec![(3000, 777), (5173, 4242)]);
    }

    #[test]
    fn tasklist_sample() {
        let out = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\"node.exe\",\"4242\",\"Console\",\"1\",\"50,000 K\"\r\n\"Code - Insiders.exe\",\"777\",\"Console\",\"1\",\"1 K\"\r\ngarbage\r\n";
        let wanted: HashSet<i64> = [4242, 777, 5].into();
        let names = parse_tasklist(out, &wanted);
        assert_eq!(names.len(), 2);
        assert_eq!(names[&4242], "node.exe");
        assert_eq!(names[&777], "Code - Insiders.exe");
    }

    #[test]
    fn lsof_sample() {
        let out = "COMMAND   PID USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME\nnode    1234 ali   23u  IPv4 0x1234567890      0t0  TCP *:3000 (LISTEN)\nnode    1234 ali   24u  IPv6 0x1234567891      0t0  TCP [::1]:3000 (LISTEN)\nControlCe 500 ali    8u  IPv4 0x1234567892      0t0  TCP *:7000 (LISTEN)\npostgres 99 ali    7u  IPv4 0x1234567893      0t0  TCP 127.0.0.1:5432\nshort 1 2\n";
        let got = finalize_entries(parse_lsof(out));
        assert_eq!(
            got,
            vec![
                lp(3000, 1234, "node"),
                lp(5432, 99, "postgres"),
                lp(7000, 500, "ControlCe"),
            ]
        );
    }

    #[test]
    fn ss_sample() {
        let out = "State  Recv-Q Send-Q Local Address:Port Peer Address:Port Process\nLISTEN 0      511          0.0.0.0:3000      0.0.0.0:*     users:((\"node\",pid=4242,fd=19))\nLISTEN 0      4096         0.0.0.0:22        0.0.0.0:*\nLISTEN 0      128             [::]:8080         [::]:*     users:((\"python3\",pid=31,fd=3),(\"python3\",pid=32,fd=3))\n";
        let got = finalize_entries(parse_ss(out));
        assert_eq!(got, vec![lp(3000, 4242, "node"), lp(8080, 31, "python3")]);
    }

    #[cfg(windows)]
    #[test]
    fn native_lists_own_listeners() {
        // Ephemeral ports sit above the user range on Windows: take a user port.
        let v4 = (41000..41500)
            .find_map(|p| std::net::TcpListener::bind(("127.0.0.1", p)).ok())
            .expect("a free user port");
        let port = i64::from(v4.local_addr().unwrap().port());
        let pid = i64::from(std::process::id());
        let v6 = std::net::TcpListener::bind("[::1]:0").ok();
        let got = list_listening_processes().unwrap();
        let e = got.iter().find(|e| e.port == port && e.pid == pid);
        let e = e.expect("own IPv4 listener listed");
        assert!(e.name.to_ascii_lowercase().ends_with(".exe"), "{}", e.name);
        let raw = native::listeners().unwrap();
        assert!(raw.contains(&(port, pid)));
        if let Some(v6) = v6 {
            let p6 = i64::from(v6.local_addr().unwrap().port());
            assert!(raw.contains(&(p6, pid)), "IPv6 listener listed");
        }
    }

    #[test]
    fn finalize_sorts_and_filters() {
        let got = finalize_entries(vec![
            lp(8000, 5, "b"),
            lp(80, 1, "low"),
            lp(8000, 2, "a"),
            lp(8000, 2, "dup"),
            lp(9000, 0, "nopid"),
            lp(50000, 3, "high"),
        ]);
        assert_eq!(got, vec![lp(8000, 2, "a"), lp(8000, 5, "b")]);
    }
}
