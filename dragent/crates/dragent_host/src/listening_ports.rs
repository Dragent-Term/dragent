//! Listening TCP ports on this machine, with the program behind each and
//! the folder it runs in.
//!
//! The one scanner, shared by the desktop's local Ports tray (through the
//! app's `listening_ports` module) and the `ListeningPorts` development
//! RPC a remote machine's host answers with: `lsof` on macOS/Linux
//! (`ss` where lsof is missing), `netstat` on Windows, enriched from the
//! process table (name, command line, executable, working folder).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// One listening port on the machine that scanned it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListeningPortInfo {
    pub port: u16,
    pub pid: u32,
    /// Where it listens ("127.0.0.1:3000", "*:5173").
    pub address: String,
    /// The program's name ("node", "vite", "python3").
    pub program: String,
    /// The folder it runs in, when the system says.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The executable's path, when readable.
    #[serde(default)]
    pub exe: Option<String>,
    /// Its command line, word by word.
    #[serde(default)]
    pub command: Vec<String>,
    /// Its parents' command lines, nearest first: they name the dev tool
    /// when the listener is a generic child of it. Empty from a runtime too
    /// old to say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<Vec<String>>,
}

/// How many parents up are reported.
#[cfg(not(target_family = "wasm"))]
const PARENTS: usize = 3;

/// (port, pid, program, address) for every listening TCP port, one per port.
#[cfg(not(target_family = "wasm"))]
pub fn scan_listening_ports() -> Vec<ListeningPortInfo> {
    let pairs = scan_raw();
    if pairs.is_empty() {
        return Vec::new();
    }
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut system = System::new();
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_cwd(UpdateKind::Always)
            .with_cmd(UpdateKind::Always)
            .with_exe(UpdateKind::Always),
    );
    pairs
        .into_iter()
        .map(|(port, pid, name, address)| {
            let process = system.process(sysinfo::Pid::from_u32(pid));
            let program = process
                .map(|p| p.name().to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or(name);
            let command: Vec<String> = process
                .map(|p| {
                    p.cmd()
                        .iter()
                        .map(|w| w.to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            let exe = process
                .and_then(|p| p.exe())
                .filter(|e| !e.as_os_str().is_empty())
                .map(|e| e.to_string_lossy().into_owned());
            // Its own folder, else the nearest parent's (a server its
            // launcher started from the project folder).
            let mut cwd = process
                .and_then(|p| p.cwd())
                .map(|c| c.to_string_lossy().into_owned());
            let mut up = process.and_then(|p| p.parent());
            for _ in 0..8 {
                if cwd.is_some() {
                    break;
                }
                let Some(parent) = up.and_then(|pid| system.process(pid)) else {
                    break;
                };
                cwd = parent.cwd().map(|c| c.to_string_lossy().into_owned());
                up = parent.parent();
            }
            let mut parents = Vec::new();
            let mut up = process.and_then(|p| p.parent());
            while let Some(parent) = up.and_then(|pid| system.process(pid)) {
                if parents.len() == PARENTS {
                    break;
                }
                parents.push(
                    parent
                        .cmd()
                        .iter()
                        .map(|w| w.to_string_lossy().into_owned())
                        .collect(),
                );
                up = parent.parent();
            }
            ListeningPortInfo {
                port,
                pid,
                address,
                program,
                cwd,
                exe,
                command,
                parents,
            }
        })
        .collect()
}

/// The raw scan, before process-table enrichment.
#[cfg(not(target_family = "wasm"))]
fn scan_raw() -> Vec<(u16, u32, String, String)> {
    #[cfg(unix)]
    {
        let lsof = crate::host_tools::command("lsof")
            .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pcn"])
            .output();
        if let Ok(out) = lsof.as_ref() {
            if out.status.success() || !out.stdout.is_empty() {
                return parse_lsof(&String::from_utf8_lossy(&out.stdout));
            }
        }
        #[cfg(target_os = "linux")]
        if let Ok(out) = crate::host_tools::command("ss").args(["-ltnpH"]).output() {
            return parse_ss(&String::from_utf8_lossy(&out.stdout));
        }
        Vec::new()
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("netstat")
            .args(["-ano", "-p", "TCP"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|out| parse_netstat(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or_default()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

/// The port at the end of an address ("*:3000", "127.0.0.1:5173",
/// "[::1]:8080", "0.0.0.0:80").
fn port_of(address: &str) -> Option<u16> {
    address
        .rsplit(':')
        .next()?
        .trim()
        .parse()
        .ok()
        .filter(|p| *p != 0)
}

fn dedupe(mut ports: Vec<(u16, u32, String, String)>) -> Vec<(u16, u32, String, String)> {
    let mut by_port: BTreeMap<u16, (u32, String, String)> = BTreeMap::new();
    for (port, pid, name, address) in ports.drain(..) {
        by_port.entry(port).or_insert((pid, name, address));
    }
    by_port
        .into_iter()
        .map(|(port, (pid, name, address))| (port, pid, name, address))
        .collect()
}

/// `lsof -F pcn` output: a `p<pid>` line, then `c<command>`, then one
/// `n<address>` line per socket.
pub fn parse_lsof(text: &str) -> Vec<(u16, u32, String, String)> {
    let mut out = Vec::new();
    let (mut pid, mut name) = (0u32, String::new());
    for line in text.lines() {
        let (tag, rest) = line.split_at(line.len().min(1));
        match tag {
            "p" => pid = rest.parse().unwrap_or(0),
            "c" => name = rest.to_string(),
            "n" => {
                if let Some(port) = port_of(rest) {
                    if pid != 0 {
                        out.push((port, pid, name.clone(), rest.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    dedupe(out)
}

/// `ss -ltnpH`: `LISTEN 0 511 *:3000 *:* users:(("node",pid=4242,fd=23))`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_ss(text: &str) -> Vec<(u16, u32, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(port) = fields.get(3).and_then(|a| port_of(a)) else {
            continue;
        };
        let users = line.split("users:((").nth(1).unwrap_or("");
        let name = users.split('"').nth(1).unwrap_or("").to_string();
        let pid = users
            .split("pid=")
            .nth(1)
            .and_then(|r| r.split(',').next())
            .and_then(|p| p.parse().ok())
            .unwrap_or(0);
        if pid != 0 {
            out.push((port, pid, name, fields[3].to_string()));
        }
    }
    dedupe(out)
}

/// `netstat -ano -p TCP`: `TCP 0.0.0.0:3000 0.0.0.0:0 LISTENING 4242`.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_netstat(text: &str) -> Vec<(u16, u32, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 5
            && fields[0].eq_ignore_ascii_case("TCP")
            && fields[3].eq_ignore_ascii_case("LISTENING")
        {
            if let (Some(port), Ok(pid)) = (port_of(fields[1]), fields[4].parse::<u32>()) {
                if pid != 0 {
                    out.push((port, pid, String::new(), fields[1].to_string()));
                }
            }
        }
    }
    dedupe(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::development::{DevelopmentRequest, DevelopmentResponse};

    #[test]
    fn a_live_scan_has_sane_rows() {
        // Whatever this machine happens to listen on (possibly nothing
        // in a sandbox), every row is usable and ports are unique.
        let ports = scan_listening_ports();
        let mut seen = std::collections::HashSet::new();
        for port in &ports {
            assert!(port.port != 0 && port.pid != 0, "{port:?}");
            assert!(seen.insert(port.port), "duplicate port {}", port.port);
        }
    }

    #[test]
    fn lsof_lists_one_row_per_port() {
        let text = "p4242\ncnode\nn*:3000\nn[::1]:3000\np99\ncpython3\nn127.0.0.1:8000\n";
        assert_eq!(
            parse_lsof(text),
            [
                (3000, 4242, "node".to_string(), "*:3000".to_string()),
                (
                    8000,
                    99,
                    "python3".to_string(),
                    "127.0.0.1:8000".to_string()
                )
            ]
        );
    }

    #[test]
    fn ss_and_netstat_read_too() {
        let ss = "LISTEN 0 511 *:5173 *:* users:((\"vite\",pid=77,fd=21))\n";
        assert_eq!(
            parse_ss(ss),
            [(5173, 77, "vite".to_string(), "*:5173".to_string())]
        );
        let netstat = "  TCP    0.0.0.0:3000    0.0.0.0:0    LISTENING    4242\n  TCP    0.0.0.0:445    0.0.0.0:0    LISTENING    4\n  TCP    1.2.3.4:5    6.7.8.9:10    ESTABLISHED    5\n";
        assert_eq!(
            parse_netstat(netstat),
            [
                (445, 4, String::new(), "0.0.0.0:445".to_string()),
                (3000, 4242, String::new(), "0.0.0.0:3000".to_string())
            ]
        );
    }

    #[test]
    fn malformed_and_zero_pid_rows_are_dropped() {
        assert!(parse_lsof("p0\ncnode\nn*:3000\n").is_empty());
        assert!(parse_lsof("xgarbage\nnnot-a-port\n").is_empty());
        assert!(parse_ss("").is_empty());
        assert!(parse_netstat("TCP 0.0.0.0:0 0.0.0.0:0 LISTENING 9\n").is_empty());
    }

    #[test]
    fn the_wire_variant_round_trips_and_legacy_requests_still_parse() {
        let request = DevelopmentRequest::ListeningPorts;
        let encoded = serde_json::to_string(&request).unwrap();
        assert!(
            matches!(
                serde_json::from_str::<DevelopmentRequest>(&encoded).unwrap(),
                DevelopmentRequest::ListeningPorts
            ),
            "{encoded}"
        );
        // Requests an older runtime sends parse unchanged.
        assert!(matches!(
            serde_json::from_str::<DevelopmentRequest>("\"Environment\"").unwrap(),
            DevelopmentRequest::Environment
        ));
        let response = DevelopmentResponse::ListeningPorts(vec![ListeningPortInfo {
            port: 3000,
            pid: 42,
            address: "*:3000".into(),
            program: "node".into(),
            cwd: Some("/srv/app".into()),
            exe: None,
            command: vec!["node".into(), "server.js".into()],
            parents: vec![vec!["npm".into(), "run".into(), "dev".into()]],
        }]);
        let encoded = serde_json::to_string(&response).unwrap();
        match serde_json::from_str::<DevelopmentResponse>(&encoded).unwrap() {
            DevelopmentResponse::ListeningPorts(ports) => {
                assert_eq!(ports.len(), 1);
                assert_eq!(ports[0].cwd.as_deref(), Some("/srv/app"));
                assert_eq!(ports[0].command, ["node", "server.js"]);
            }
            other => panic!("unexpected {other:?}"),
        }
        // Minimal rows from a scanner that cannot read cwd/cmd still parse.
        let minimal: ListeningPortInfo = serde_json::from_str(
            r#"{"port":8000,"pid":7,"address":"127.0.0.1:8000","program":"python3"}"#,
        )
        .unwrap();
        assert_eq!(minimal.cwd, None);
        assert!(minimal.command.is_empty());
        assert!(minimal.parents.is_empty());
    }
}
