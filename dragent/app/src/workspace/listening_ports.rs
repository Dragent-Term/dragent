//! The TCP ports programs on this computer listen on, with the program and
//! the folder it runs in, so the status bar's Ports tray can list the ones a
//! workspace started. Read every few seconds off the UI thread:
//!   macOS / Linux  `lsof -nP -iTCP -sTCP:LISTEN -F pcn` (Linux falls back
//!                  to `ss -ltnpH` where lsof is missing)
//!   Windows        `netstat -ano -p TCP`
//! Names and folders come from the process table. Every port is kept:
//! the Ports tray lists a workspace's (its programs, its agents, a Dragent
//! built from it) and, folded away, everything else on the computer.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The command names of agents and of Dragent's own helpers. Their ports
/// are theirs (an agent's editor link, Dragent's own services): listed,
/// but never offered Stop, since ending one would end an agent
/// mid-session (and crash recovery would start it again).
fn not_a_dev_server() -> &'static std::collections::HashSet<String> {
    static NAMES: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names: std::collections::HashSet<String> = super::action::PromptAgent::ALL
            .into_iter()
            .filter_map(|agent| agent.cli())
            .map(|cli| cli.to_ascii_lowercase())
            .collect();
        names.insert("dragent".into());
        names
    })
}

/// Whether a process is an agent or Dragent itself, from its name and,
/// for agents that run under Node or Python, the script it runs.
pub(crate) fn is_agent_or_dragent(name: &str, command: &[String]) -> bool {
    let names = not_a_dev_server();
    let base = |word: &str| -> String {
        Path::new(word)
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
            .trim_end_matches(".exe")
            .trim_end_matches(".js")
            .trim_end_matches(".mjs")
            .to_string()
    };
    let name = base(name);
    if names.contains(&name) || name.starts_with("dragent") {
        return true;
    }
    // `node /…/bin/gemini`, `node /…/@openai/codex/bin/codex.js`: the
    // script (first two words after the interpreter) names the agent.
    command.iter().skip(1).take(2).any(|word| {
        let word = base(word);
        names.contains(&word) || word.starts_with("dragent")
    })
}

/// Whose a listening program is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// A program you started (a dev server, a database…).
    Program,
    /// A coding agent, by the name people know it by.
    Agent(String),
    /// Dragent itself.
    Dragent,
}

/// An agent's name from its process: Claude Code's own installer names
/// its program after its version ("2.1.332"), so its path says it too.
pub(crate) fn agent_role(name: &str, command: &[String], exe: Option<&Path>) -> Option<Role> {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("dragent") {
        return Some(Role::Dragent);
    }
    let exe_text = exe.map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if exe_text.contains("/claude/versions/") || exe_text.contains("\\claude\\versions\\") {
        return Some(Role::Agent("Claude Code".into()));
    }
    if !is_agent_or_dragent(name, command) {
        return None;
    }
    let base = |word: &str| Path::new(word).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let words: Vec<String> = std::iter::once(lower.clone()).chain(command.iter().skip(1).take(2).map(|w| base(w))).collect();
    for word in words {
        let word = word.trim_end_matches(".exe").trim_end_matches(".js").trim_end_matches(".mjs").to_string();
        if word.starts_with("dragent") {
            return Some(Role::Dragent);
        }
        if let Some(agent) = super::action::PromptAgent::ALL.into_iter().find(|a| a.cli() == Some(word.as_str())) {
            return Some(Role::Agent(agent.label().to_string()));
        }
    }
    Some(Role::Program)
}

/// One listening port.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListeningPort {
    pub port: u16,
    pub pid: u32,
    /// Where it listens ("127.0.0.1:3000", "*:5173").
    pub address: String,
    pub role: Role,
    /// The program's name ("node", "vite", "python3").
    pub program: String,
    /// The folder it runs in, when the system says.
    pub cwd: Option<PathBuf>,
    /// Started from a Dragent terminal (a Dragent process is among its
    /// parents).
    pub from_dragent: bool,
    /// Its command line, word by word.
    pub command: Vec<String>,
}

/// What to call a program: for a runtime (`node`, `python3`, `bun`…), the
/// script it runs (`vite`, `next`, `http.server`), else its own name.
pub(crate) fn program_label(name: &str, command: &[String]) -> String {
    const RUNTIMES: [&str; 6] = ["node", "python", "python3", "bun", "deno", "ruby"];
    if RUNTIMES.contains(&name.to_ascii_lowercase().as_str()) {
        let mut words = command.iter().skip(1).filter(|w| !w.starts_with('-') || w.as_str() == "-m");
        if let Some(word) = words.next() {
            let word = if word == "-m" { words.next().map(String::as_str).unwrap_or("") } else { word.as_str() };
            let base = Path::new(word).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !base.is_empty() {
                return format!("{base} ({name})");
            }
        }
    }
    name.to_string()
}

const SCAN_EVERY: Duration = Duration::from_secs(4);

fn found() -> &'static Mutex<Vec<ListeningPort>> {
    static FOUND: std::sync::OnceLock<Mutex<Vec<ListeningPort>>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| Mutex::new(Vec::new()))
}

/// The ports last found. The first call starts looking.
pub(crate) fn listening() -> Vec<ListeningPort> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("port-scan".into()).spawn(|| {
            use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
            let mut system = System::new();
            loop {
                let pairs = scan();
                if !pairs.is_empty() {
                    system.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        ProcessRefreshKind::nothing()
                            .with_cwd(UpdateKind::OnlyIfNotSet)
                            .with_cmd(UpdateKind::OnlyIfNotSet)
                            .with_exe(UpdateKind::OnlyIfNotSet),
                    );
                }
                let ports: Vec<ListeningPort> = pairs
                    .into_iter()
                    .map(|(port, pid, name, address)| {
                        let process = system.process(sysinfo::Pid::from_u32(pid));
                        let process_name = process
                            .map(|p| p.name().to_string_lossy().into_owned())
                            .filter(|n| !n.is_empty())
                            .unwrap_or(name);
                        let command: Vec<String> = process
                            .map(|p| p.cmd().iter().map(|w| w.to_string_lossy().into_owned()).collect())
                            .unwrap_or_default();
                        // Up its parents: is a Dragent process (the terminal
                        // daemon its shell runs under) one of them?
                        let me = std::process::id();
                        let mut from_dragent = false;
                        let mut next = process.and_then(|p| p.parent());
                        for _ in 0..32 {
                            let Some(parent_pid) = next else { break };
                            let Some(parent) = system.process(parent_pid) else { break };
                            let parent_name = parent.name().to_string_lossy().to_ascii_lowercase();
                            if parent_pid.as_u32() == me || parent_name.starts_with("dragent") {
                                from_dragent = true;
                                break;
                            }
                            next = parent.parent();
                        }
                        let role = if pid == me {
                            Role::Dragent
                        } else {
                            agent_role(&process_name, &command, process.and_then(|p| p.exe())).unwrap_or(Role::Program)
                        };
                        ListeningPort {
                            port,
                            pid,
                            address,
                            program: match &role {
                                Role::Agent(label) => label.clone(),
                                Role::Dragent => "Dragent".into(),
                                Role::Program => program_label(&process_name, &command),
                            },
                            role,
                            cwd: process.and_then(|p| p.cwd()).map(Path::to_path_buf),
                            from_dragent,
                            command,
                        }
                    })
                    .collect();
                if let Ok(mut f) = found().lock() {
                    *f = ports;
                }
                std::thread::sleep(SCAN_EVERY);
            }
        });
    });
    found().lock().map(|f| f.clone()).unwrap_or_default()
}

/// (port, pid, program, address) for every listening TCP port, one per port.
fn scan() -> Vec<(u16, u32, String, String)> {
    #[cfg(unix)]
    {
        let lsof = dragent_host::host_tools::command("lsof")
            .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pcn"])
            .output();
        if let Ok(out) = lsof.as_ref() {
            if out.status.success() || !out.stdout.is_empty() {
                return parse_lsof(&String::from_utf8_lossy(&out.stdout));
            }
        }
        #[cfg(target_os = "linux")]
        if let Ok(out) = dragent_host::host_tools::command("ss").args(["-ltnpH"]).output() {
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
    address.rsplit(':').next()?.trim().parse().ok().filter(|p| *p != 0)
}

fn dedupe(mut ports: Vec<(u16, u32, String, String)>) -> Vec<(u16, u32, String, String)> {
    let mut by_port: BTreeMap<u16, (u32, String, String)> = BTreeMap::new();
    for (port, pid, name, address) in ports.drain(..) {
        by_port.entry(port).or_insert((pid, name, address));
    }
    by_port.into_iter().map(|(port, (pid, name, address))| (port, pid, name, address)).collect()
}

/// `lsof -F pcn` output: a `p<pid>` line, then `c<command>`, then one
/// `n<address>` line per socket.
pub(crate) fn parse_lsof(text: &str) -> Vec<(u16, u32, String, String)> {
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
pub(crate) fn parse_ss(text: &str) -> Vec<(u16, u32, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let Some(port) = fields.get(3).and_then(|a| port_of(a)) else { continue };
        let users = line.split("users:((").nth(1).unwrap_or("");
        let name = users.split('"').nth(1).unwrap_or("").to_string();
        let pid = users.split("pid=").nth(1).and_then(|r| r.split(',').next()).and_then(|p| p.parse().ok()).unwrap_or(0);
        if pid != 0 {
            out.push((port, pid, name, fields[3].to_string()));
        }
    }
    dedupe(out)
}

/// `netstat -ano -p TCP`: `TCP 0.0.0.0:3000 0.0.0.0:0 LISTENING 4242`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_netstat(text: &str) -> Vec<(u16, u32, String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 5 && fields[0].eq_ignore_ascii_case("TCP") && fields[3].eq_ignore_ascii_case("LISTENING") {
            if let (Some(port), Ok(pid)) = (port_of(fields[1]), fields[4].parse::<u32>()) {
                if pid != 0 {
                    out.push((port, pid, String::new(), fields[1].to_string()));
                }
            }
        }
    }
    dedupe(out)
}

/// A port, placed: the workspace it belongs to (None: external).
pub(crate) type Placed = (Option<String>, ListeningPort);

/// Place each port the way people expect a workspace's ports to be found:
/// in the workspace (`roots`: folder → name) whose folder its program runs
/// in (the deepest match), else whose folder its command line names;
/// anything else is external. Nothing else counts: not an open tab's
/// folder, not which terminal started it.
pub(crate) fn place(ports: &[ListeningPort], roots: &[(PathBuf, String)]) -> Vec<Placed> {
    let usable: Vec<&(PathBuf, String)> = roots.iter().filter(|(root, _)| root.components().count() > 2).collect();
    let deepest = |matches: &dyn Fn(&Path) -> bool| {
        usable
            .iter()
            .filter(|(root, _)| matches(root))
            .max_by_key(|(root, _)| root.components().count())
            .map(|(_, name)| name.clone())
    };
    ports
        .iter()
        .map(|p| {
            let by_folder = p.cwd.as_ref().and_then(|cwd| deepest(&|root: &Path| cwd.starts_with(root)));
            let by_command = || {
                let line = p.command.join(" ");
                deepest(&|root: &Path| {
                    let root = root.to_string_lossy();
                    // The folder as a whole path: followed by a separator,
                    // a space or the end, never a longer folder's prefix.
                    line.match_indices(root.as_ref()).any(|(at, _)| {
                        matches!(line[at + root.len()..].chars().next(), None | Some('/') | Some('\\') | Some(' ') | Some('"') | Some('\''))
                    })
                })
            };
            (by_folder.or_else(by_command), p.clone())
        })
        .collect()
}

const SHELLS: [&str; 10] = ["sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "pwsh"];

/// One row of the process table: (pid, parent, group, name).
type Row = (u32, u32, u32, String);

/// The job to stop for listening process `pid`: its process group (`npm
/// run dev` and the server it started, a restart loop and what it runs —
/// as Ctrl+C in its terminal would stop them) — unless that group holds a
/// terminal's own shell (a shell whose parent isn't a shell: it runs under
/// Dragent's terminal, `login`, `tmux`…), which must never be hit. Then
/// only the process itself. `Some(group)` means signal the group.
pub(crate) fn job_of(pid: u32, table: &[Row]) -> Option<u32> {
    let row = |p: u32| table.iter().find(|r| r.0 == p);
    let base = |name: &str| -> String {
        Path::new(name.trim_start_matches('-')).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let is_shell = |name: &str| SHELLS.contains(&base(name).as_str());
    let group = row(pid)?.2;
    if group <= 1 || group == std::process::id() {
        return None;
    }
    let holds_terminal_shell = table.iter().filter(|r| r.2 == group).any(|r| {
        let parent_is_shell = row(r.1).is_some_and(|p| is_shell(&p.3));
        (is_shell(&r.3) && !parent_is_shell) || base(&r.3).starts_with("dragent")
    });
    (!holds_terminal_shell).then_some(group)
}

#[cfg(unix)]
fn process_table() -> Vec<Row> {
    let Ok(out) = std::process::Command::new("ps").args(["-A", "-o", "pid=,ppid=,pgid=,comm="]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            let parent = words.next()?.parse().ok()?;
            let group = words.next()?.parse().ok()?;
            Some((pid, parent, group, words.collect::<Vec<_>>().join(" ")))
        })
        .collect()
}

/// Stop the program behind a port the normal way: ask its job to quit
/// (SIGTERM), and only if it's still there two seconds later, force it.
pub(crate) fn stop(pid: u32) {
    #[cfg(unix)]
    {
        let target = match job_of(pid, &process_table()) {
            Some(group) => format!("-{group}"),
            None => pid.to_string(),
        };
        let _ = std::process::Command::new("kill").args(["-TERM", "--", &target]).status();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let alive = std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().is_ok_and(|s| s.success());
            if alive {
                let _ = std::process::Command::new("kill").args(["-KILL", "--", &target]).status();
            }
        });
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // /T: the process and everything it started.
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .status();
    }
    if let Ok(mut f) = found().lock() {
        f.retain(|p| p.pid != pid);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lsof_lists_one_row_per_port() {
        let text = "p4242\ncnode\nn*:3000\nn[::1]:3000\np99\ncpython3\nn127.0.0.1:8000\n";
        assert_eq!(
            parse_lsof(text),
            [(3000, 4242, "node".to_string(), "*:3000".to_string()), (8000, 99, "python3".to_string(), "127.0.0.1:8000".to_string())]
        );
    }

    #[test]
    fn ss_and_netstat_read_too() {
        let ss = "LISTEN 0 511 *:5173 *:* users:((\"vite\",pid=77,fd=21))\n";
        assert_eq!(parse_ss(ss), [(5173, 77, "vite".to_string(), "*:5173".to_string())]);
        let netstat = "  TCP    0.0.0.0:3000    0.0.0.0:0    LISTENING    4242\n  TCP    0.0.0.0:445    0.0.0.0:0    LISTENING    4\n  TCP    1.2.3.4:5    6.7.8.9:10    ESTABLISHED    5\n";
        assert_eq!(
            parse_netstat(netstat),
            [(445, 4, String::new(), "0.0.0.0:445".to_string()), (3000, 4242, String::new(), "0.0.0.0:3000".to_string())]
        );
    }

    #[test]
    fn agents_and_dragent_are_never_dev_servers() {
        let none: Vec<String> = Vec::new();
        assert!(is_agent_or_dragent("claude", &none));
        assert!(is_agent_or_dragent("dragent-host", &none));
        let node = |script: &str| vec!["node".to_string(), script.to_string()];
        assert!(is_agent_or_dragent("node", &node("/usr/local/lib/node_modules/@google/gemini-cli/bin/gemini")));
        assert!(is_agent_or_dragent("node", &node("/x/@openai/codex/bin/codex.js")));
        assert!(!is_agent_or_dragent("node", &node("/w/app/node_modules/.bin/vite")));
        assert!(!is_agent_or_dragent("python3", &["python3".into(), "-m".into(), "http.server".into()]));
    }

    #[test]
    fn ports_are_placed_in_their_workspace_or_external() {
        let port = |p: u16, cwd: Option<&str>, command: &[&str], from_dragent: bool| ListeningPort {
            port: p,
            pid: 1,
            address: format!("127.0.0.1:{p}"),
            role: Role::Program,
            program: "x".into(),
            cwd: cwd.map(PathBuf::from),
            from_dragent,
            command: command.iter().map(|w| w.to_string()).collect(),
        };
        let ports = vec![
            port(3000, Some("/w/app/web"), &[], false),
            // Started from a Dragent terminal, but outside every workspace.
            port(4000, Some("/elsewhere"), &[], true),
            port(5432, Some("/usr/local"), &[], false),
            port(6000, Some("/"), &["node", "/w/app/server.js"], false),
            port(6001, Some("/"), &["node", "/w/application/server.js"], false),
            port(7000, Some("/w/app/sub/x"), &[], false),
        ];
        let roots = vec![
            (PathBuf::from("/w/app"), "app".to_string()),
            (PathBuf::from("/w/app/sub"), "sub".to_string()),
            // Too broad to claim anything (a home or root folder).
            (PathBuf::from("/"), "root".to_string()),
            (PathBuf::from("/Users"), "home".to_string()),
        ];
        let placed: Vec<(Option<String>, u16)> = place(&ports, &roots).into_iter().map(|(w, p)| (w, p.port)).collect();
        assert_eq!(
            placed,
            [
                (Some("app".into()), 3000),
                (None, 4000),
                (None, 5432),
                (Some("app".into()), 6000),
                (None, 6001),
                (Some("sub".into()), 7000),
            ]
        );
    }

    #[test]
    fn claude_is_known_by_its_path_not_its_version_name() {
        let none: Vec<String> = Vec::new();
        let exe = PathBuf::from("/Users/me/.local/share/claude/versions/2.1.332");
        assert_eq!(agent_role("2.1.332", &none, Some(&exe)), Some(Role::Agent("Claude Code".into())));
        assert_eq!(agent_role("codex", &none, None), Some(Role::Agent("Codex".into())));
        assert_eq!(agent_role("dragent", &none, None), Some(Role::Dragent));
        assert_eq!(agent_role("vite", &none, None), None);
    }

    #[test]
    fn stop_takes_the_whole_job_but_never_a_terminal_shell() {
        let t = |rows: &[(u32, u32, u32, &str)]| rows.iter().map(|r| (r.0, r.1, r.2, r.3.to_string())).collect::<Vec<_>>();
        // `npm run dev` typed at zsh (under Dragent's terminal): its own group.
        let npm = t(&[(10, 1, 10, "dragent"), (20, 10, 20, "-zsh"), (30, 20, 30, "npm"), (31, 30, 30, "node")]);
        assert_eq!(job_of(31, &npm), Some(30));
        // A restart loop: a bash script leads the job; stopping only the
        // server would let the loop start it again.
        let looped = t(&[(10, 1, 10, "dragent"), (20, 10, 20, "zsh"), (40, 20, 40, "bash"), (41, 40, 40, "python3")]);
        assert_eq!(job_of(41, &looped), Some(40));
        // No job control: the server shares the terminal shell's group.
        let shared = t(&[(10, 1, 10, "dragent"), (20, 10, 20, "zsh"), (50, 20, 20, "python3")]);
        assert_eq!(job_of(50, &shared), None);
        // Under tmux / login: same rule.
        let tmux = t(&[(5, 1, 5, "tmux"), (6, 5, 6, "bash"), (7, 6, 6, "vite")]);
        assert_eq!(job_of(7, &tmux), None);
        assert_eq!(job_of(999, &npm), None);
    }

    #[test]
    fn runtimes_are_named_by_what_they_run() {
        let cmd = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(program_label("node", &cmd(&["node", "/w/app/node_modules/.bin/vite", "--port", "5173"])), "vite (node)");
        assert_eq!(program_label("python3", &cmd(&["python3", "-m", "http.server", "8000"])), "http.server (python3)");
        assert_eq!(program_label("postgres", &cmd(&["postgres", "-D", "/data"])), "postgres");
    }
}
