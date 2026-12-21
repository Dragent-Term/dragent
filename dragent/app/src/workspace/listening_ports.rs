//! The TCP ports programs on this computer listen on, with the program and
//! the folder it runs in, so the status bar's Ports tray can list the ones a
//! workspace started. Read every few seconds off the UI thread:
//!   macOS / Linux  `lsof -nP -iTCP -sTCP:LISTEN -F pcn` (Linux falls back
//!                  to `ss -ltnpH` where lsof is missing)
//!   Windows        `netstat -ano -p TCP`
//! Names and folders come from the process table. Every port is kept:
//! the Ports tray lists a workspace's (its programs, its agents, a Dragent
//! built from it) and, folded away, everything else on the computer.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

mod dev_servers;
pub(crate) use dev_servers::{dev_server_kind, servers_in, DevServer};

/// The command names of agents and of Dragent's own helpers. Their ports
/// are theirs (an agent's editor link, Dragent's own services): listed,
/// but never offered Stop, since ending one would end an agent
/// mid-session (and crash recovery would start it again).
fn not_a_dev_server() -> &'static std::collections::HashSet<String> {
    static NAMES: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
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
    let exe_text = exe
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if exe_text.contains("/claude/versions/") || exe_text.contains("\\claude\\versions\\") {
        return Some(Role::Agent("Claude Code".into()));
    }
    if !is_agent_or_dragent(name, command) {
        return None;
    }
    let base = |word: &str| {
        Path::new(word)
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let words: Vec<String> = std::iter::once(lower.clone())
        .chain(command.iter().skip(1).take(2).map(|w| base(w)))
        .collect();
    for word in words {
        let word = word
            .trim_end_matches(".exe")
            .trim_end_matches(".js")
            .trim_end_matches(".mjs")
            .to_string();
        if word.starts_with("dragent") {
            return Some(Role::Dragent);
        }
        if let Some(agent) = super::action::PromptAgent::ALL
            .into_iter()
            .find(|a| a.cli() == Some(word.as_str()))
        {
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
    /// The dev tool it runs ("Vite", "Next.js"), read from its own and its
    /// parents' command lines; `None` when it isn't a dev server.
    pub kind: Option<String>,
}

impl ListeningPort {
    /// Whether this is a server someone started to work on (a dev server,
    /// a static server, an API), as the Environment Servers lists show:
    /// never an agent's or Dragent's own port, never a desktop app's
    /// internal one (editors, browsers, chat apps and their Electron or
    /// Chromium helpers), never a system service below 1024.
    pub(crate) fn is_local_server(&self) -> bool {
        if self.role != Role::Program || self.port < 1024 {
            return false;
        }
        let name = self.program.to_ascii_lowercase();
        let line = self.command.join(" ").to_ascii_lowercase();
        // Chromium marks its child processes (renderers, GPU, utility…).
        if line.contains("--type=")
            && [
                "renderer", "gpu", "utility", "zygote", "plugin", "broker", "crashpad",
            ]
            .iter()
            .any(|kind| line.contains(&format!("--type={kind}")))
        {
            return false;
        }
        if name.contains(" helper") || name.starts_with("electron") {
            return false;
        }
        const APPS: [&str; 22] = [
            "cursor",
            "code helper",
            "visual studio code",
            "windsurf",
            "zed",
            "figma",
            "google chrome",
            "chrome",
            "safari",
            "firefox",
            "arc",
            "spotify",
            "slack",
            "discord",
            "raycast",
            "linear",
            "notion",
            "rapportd",
            "controlcenter",
            "airplayxpchelper",
            "logioptionsplus",
            "1password",
        ];
        let first = self
            .command
            .first()
            .map(|word| word.to_ascii_lowercase())
            .unwrap_or_default();
        if APPS
            .iter()
            .any(|app| name == *app || name.starts_with(&format!("{app} ")))
        {
            return false;
        }
        // A desktop app's own binary (`/Applications/Cursor.app/…`, an
        // agent GUI's helper): dev servers never run from an app bundle.
        // Python is the exception: macOS runs it from inside `Python.app`.
        if (first.contains(".app/contents/")
            && !first.ends_with("/python.app/contents/macos/python"))
            || APPS.iter().any(|app| first.contains(&format!("\\{app}\\")))
        {
            return false;
        }
        // Agents' own helpers run under Node with the agent's package path.
        const AGENT_PATHS: [&str; 7] = [
            "@anthropic-ai/claude-code",
            "@openai/codex",
            "opencode-ai",
            "/.opencode/",
            "cursor-agent",
            "@google/gemini-cli",
            "/claude/versions/",
        ];
        !AGENT_PATHS.iter().any(|path| line.contains(path))
    }
}

/// What to call a program: for a runtime (`node`, `python3`, `bun`…), the
/// script it runs (`vite`, `next`, `http.server`), else its own name.
pub(crate) fn program_label(name: &str, command: &[String]) -> String {
    const RUNTIMES: [&str; 6] = ["node", "python", "python3", "bun", "deno", "ruby"];
    if RUNTIMES.contains(&name.to_ascii_lowercase().as_str()) {
        let mut words = command
            .iter()
            .skip(1)
            .filter(|w| !w.starts_with('-') || w.as_str() == "-m");
        if let Some(word) = words.next() {
            let word = if word == "-m" {
                words.next().map(String::as_str).unwrap_or("")
            } else {
                word.as_str()
            };
            let base = Path::new(word)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if !base.is_empty() {
                return format!("{base} ({name})");
            }
        }
    }
    name.to_string()
}

const SCAN_EVERY: Duration = Duration::from_secs(4);

/// Bumped whenever a scan finds a different set of ports, or a server's
/// title is read.
static SCAN_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The first scan has finished.
static SCANNED: AtomicBool = AtomicBool::new(false);

pub(crate) fn scan_generation() -> u64 {
    SCAN_GENERATION.load(Ordering::Relaxed)
}

/// When a list of servers was last shown: their pages are only asked for a
/// title while someone looks.
static SHOWN_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn titles_wanted() -> bool {
    SHOWN_AT
        .lock()
        .is_ok_and(|at| at.is_some_and(|at| at.elapsed() < Duration::from_secs(60)))
}

/// Read the titles of the servers last found. Blocking.
fn read_titles() {
    for server in servers_in(&listening()) {
        let before = crate::browser::local_servers::known_title(server.pid, server.ports[0]);
        if crate::browser::local_servers::page_title(&server) != before {
            SCAN_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Every development server on this computer, with the titles read so far.
/// Never waits.
pub(crate) fn dev_servers() -> Vec<DevServer> {
    if let Ok(mut at) = SHOWN_AT.lock() {
        *at = Some(Instant::now());
    }
    let mut servers = servers_in(&listening());
    for server in &mut servers {
        server.title = crate::browser::local_servers::known_title(server.pid, server.ports[0]);
    }
    servers
}

/// Wait (off the UI thread) until the first scan has finished.
pub(crate) fn wait_for_first_scan() {
    let _ = listening();
    let started = Instant::now();
    while !SCANNED.load(Ordering::Acquire) && started.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn found() -> &'static Mutex<Vec<ListeningPort>> {
    static FOUND: std::sync::OnceLock<Mutex<Vec<ListeningPort>>> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| Mutex::new(Vec::new()))
}

/// The ports last found. The first call starts looking.
pub(crate) fn listening() -> Vec<ListeningPort> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("port-scan".into())
            .spawn(|| {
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
                                .map(|p| {
                                    p.cmd()
                                        .iter()
                                        .map(|w| w.to_string_lossy().into_owned())
                                        .collect()
                                })
                                .unwrap_or_default();
                            // Its own and its parents' command lines name the
                            // dev tool; a parent's folder stands in when the
                            // listener's own can't be read.
                            let mut lineage: Vec<Vec<String>> = vec![command.clone()];
                            let mut cwd = process.and_then(|p| p.cwd()).map(Path::to_path_buf);
                            let mut up = process.and_then(|p| p.parent());
                            while lineage.len() < dev_servers::LINEAGE_DEPTH {
                                let Some(parent) = up.and_then(|pid| system.process(pid)) else {
                                    break;
                                };
                                lineage.push(
                                    parent
                                        .cmd()
                                        .iter()
                                        .map(|w| w.to_string_lossy().into_owned())
                                        .collect(),
                                );
                                if cwd.is_none() {
                                    cwd = parent.cwd().map(Path::to_path_buf);
                                }
                                up = parent.parent();
                            }
                            // Up its parents: is a Dragent process (the terminal
                            // daemon its shell runs under) one of them?
                            let me = std::process::id();
                            let mut from_dragent = false;
                            let mut next = process.and_then(|p| p.parent());
                            for _ in 0..32 {
                                let Some(parent_pid) = next else { break };
                                let Some(parent) = system.process(parent_pid) else {
                                    break;
                                };
                                let parent_name =
                                    parent.name().to_string_lossy().to_ascii_lowercase();
                                if parent_pid.as_u32() == me || parent_name.starts_with("dragent") {
                                    from_dragent = true;
                                    break;
                                }
                                next = parent.parent();
                            }
                            let role = if pid == me {
                                Role::Dragent
                            } else {
                                agent_role(&process_name, &command, process.and_then(|p| p.exe()))
                                    .unwrap_or(Role::Program)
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
                                kind: matches!(role, Role::Program)
                                    .then(|| dev_servers::dev_server_kind(&lineage))
                                    .flatten()
                                    .map(str::to_string),
                                role,
                                cwd,
                                from_dragent,
                                command,
                            }
                        })
                        .collect();
                    if let Ok(mut f) = found().lock() {
                        if *f != ports {
                            *f = ports;
                            SCAN_GENERATION.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    SCANNED.store(true, Ordering::Release);
                    if titles_wanted() {
                        read_titles();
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
        if let Ok(out) = dragent_host::host_tools::command("ss")
            .args(["-ltnpH"])
            .output()
        {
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

/// The scan-output parsers live in `dragent_host::listening_ports`, the
/// one scanner the local scan above and a remote machine's host both use.
pub(crate) use dragent_host::listening_ports::{parse_lsof, parse_netstat, parse_ss};

/// A port, placed: the workspace it belongs to (None: external).
pub(crate) type Placed = (Option<String>, ListeningPort);

/// Place each port the way people expect a workspace's ports to be found:
/// in the workspace (`roots`: folder → name) whose folder its program runs
/// in (the deepest match), else whose folder its command line names;
/// anything else is external. Nothing else counts: not an open tab's
/// folder, not which terminal started it.
/// [`place`] applied to the ports last found, reused until the scan finds
/// something new or the workspaces change. The status bar asks on every
/// render; matching every port's command line against every workspace
/// folder each time was a visible share of frame time.
pub(crate) fn placed_listening(roots: &[(PathBuf, String)]) -> Vec<Placed> {
    type Memo = Option<(u64, Vec<(PathBuf, String)>, Vec<Placed>)>;
    thread_local! {
        static MEMO: std::cell::RefCell<Memo> = const { std::cell::RefCell::new(None) };
    }
    // Read the generation before the ports: a scan landing in between only
    // makes the next call place again.
    let generation = SCAN_GENERATION.load(Ordering::Relaxed);
    if let Some(placed) = MEMO.with(|memo| {
        memo.borrow()
            .as_ref()
            .and_then(|(cached, cached_roots, placed)| {
                (*cached == generation && cached_roots.as_slice() == roots).then(|| placed.clone())
            })
    }) {
        return placed;
    }
    let placed = place(&listening(), roots);
    MEMO.with(|memo| *memo.borrow_mut() = Some((generation, roots.to_vec(), placed.clone())));
    placed
}

pub(crate) fn place(ports: &[ListeningPort], roots: &[(PathBuf, String)]) -> Vec<Placed> {
    let usable: Vec<&(PathBuf, String)> = roots
        .iter()
        .filter(|(root, _)| root.components().count() > 2)
        .collect();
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
            let by_folder = p
                .cwd
                .as_ref()
                .and_then(|cwd| deepest(&|root: &Path| cwd.starts_with(root)));
            let by_command = || {
                let line = p.command.join(" ");
                deepest(&|root: &Path| {
                    let root = root.to_string_lossy();
                    // The folder as a whole path: followed by a separator,
                    // a space or the end, never a longer folder's prefix.
                    line.match_indices(root.as_ref()).any(|(at, _)| {
                        matches!(
                            line[at + root.len()..].chars().next(),
                            None | Some('/') | Some('\\') | Some(' ') | Some('"') | Some('\'')
                        )
                    })
                })
            };
            (by_folder.or_else(by_command), p.clone())
        })
        .collect()
}

const SHELLS: [&str; 10] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "pwsh",
];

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
        Path::new(name.trim_start_matches('-'))
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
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
    let Ok(out) = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,pgid=,comm="])
        .output()
    else {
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
/// Returns at once; its ports leave the list right away (a later scan puts
/// them back if it wouldn't stop).
pub(crate) fn stop(pid: u32) {
    if let Ok(mut f) = found().lock() {
        f.retain(|p| p.pid != pid);
        SCAN_GENERATION.fetch_add(1, Ordering::Relaxed);
    }
    #[cfg(unix)]
    std::thread::spawn(move || {
        let target = match job_of(pid, &process_table()) {
            Some(group) => format!("-{group}"),
            None => pid.to_string(),
        };
        let _ = std::process::Command::new("kill")
            .args(["-TERM", "--", &target])
            .status();
        std::thread::sleep(Duration::from_secs(2));
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success());
        if alive {
            let _ = std::process::Command::new("kill")
                .args(["-KILL", "--", &target])
                .status();
        }
    });
    #[cfg(windows)]
    std::thread::spawn(move || {
        use std::os::windows::process::CommandExt;
        // /T: the process and everything it started.
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(0x0800_0000)
            .status();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn agents_and_dragent_are_never_dev_servers() {
        let none: Vec<String> = Vec::new();
        assert!(is_agent_or_dragent("claude", &none));
        assert!(is_agent_or_dragent("dragent-host", &none));
        let node = |script: &str| vec!["node".to_string(), script.to_string()];
        assert!(is_agent_or_dragent(
            "node",
            &node("/usr/local/lib/node_modules/@google/gemini-cli/bin/gemini")
        ));
        assert!(is_agent_or_dragent(
            "node",
            &node("/x/@openai/codex/bin/codex.js")
        ));
        assert!(!is_agent_or_dragent(
            "node",
            &node("/w/app/node_modules/.bin/vite")
        ));
        assert!(!is_agent_or_dragent(
            "python3",
            &["python3".into(), "-m".into(), "http.server".into()]
        ));
    }

    #[test]
    fn only_started_servers_are_local_servers() {
        let port = |port: u16, role: Role, program: &str, command: &[&str]| ListeningPort {
            port,
            pid: 1,
            address: format!("127.0.0.1:{port}"),
            role,
            program: program.into(),
            cwd: None,
            from_dragent: false,
            command: command.iter().map(|w| w.to_string()).collect(),
            kind: None,
        };
        assert!(port(
            3000,
            Role::Program,
            "next-server (v16.4.6)",
            &["next-server (v16.4.6)"]
        )
        .is_local_server());
        assert!(port(
            5173,
            Role::Program,
            "vite (node)",
            &["node", "/w/node_modules/.bin/vite"]
        )
        .is_local_server());
        assert!(!port(
            55080,
            Role::Agent("OpenCode".into()),
            "OpenCode",
            &["/u/.opencode/bin/opencode", "serve"]
        )
        .is_local_server());
        assert!(!port(
            55080,
            Role::Program,
            "node",
            &["node", "/u/lib/node_modules/opencode-ai/bin/opencode"]
        )
        .is_local_server());
        assert!(!port(
            49612,
            Role::Program,
            "Cursor Helper (Plugin)",
            &["/Applications/Cursor.app/Contents/Frameworks/x"]
        )
        .is_local_server());
        assert!(!port(
            3773,
            Role::Program,
            "Desktop Helper",
            &["/Applications/Desktop Helper.app/Contents/MacOS/Desktop Helper"]
        )
        .is_local_server());
        assert!(!port(
            5000,
            Role::Program,
            "ControlCenter",
            &["/System/Library/CoreServices/ControlCenter.app/Contents/MacOS/ControlCenter"]
        )
        .is_local_server());
        assert!(port(
            8000,
            Role::Program,
            "Python",
            &[
                "/opt/Python.framework/Versions/3.14/Resources/Python.app/Contents/MacOS/Python",
                "-m",
                "http.server"
            ]
        )
        .is_local_server());
        assert!(!port(80, Role::Program, "nginx", &["nginx"]).is_local_server());
        assert!(!port(48335, Role::Dragent, "Dragent", &["dragent"]).is_local_server());
    }

    #[test]
    fn ports_are_placed_in_their_workspace_or_external() {
        let port =
            |p: u16, cwd: Option<&str>, command: &[&str], from_dragent: bool| ListeningPort {
                port: p,
                pid: 1,
                address: format!("127.0.0.1:{p}"),
                role: Role::Program,
                program: "x".into(),
                cwd: cwd.map(PathBuf::from),
                from_dragent,
                command: command.iter().map(|w| w.to_string()).collect(),
                kind: None,
            };
        let ports = vec![
            port(3000, Some("/w/app/web"), &[], false),
            // Started from a Dragent terminal, but outside every workspace.
            port(4000, Some("/elsewhere"), &[], true),
            port(5432, Some("/usr/local"), &[], false),
            port(6000, Some("/"), &["node", "/w/app/server.js"], false),
            port(
                6001,
                Some("/"),
                &["node", "/w/application/server.js"],
                false,
            ),
            port(7000, Some("/w/app/sub/x"), &[], false),
        ];
        let roots = vec![
            (PathBuf::from("/w/app"), "app".to_string()),
            (PathBuf::from("/w/app/sub"), "sub".to_string()),
            // Too broad to claim anything (a home or root folder).
            (PathBuf::from("/"), "root".to_string()),
            (PathBuf::from("/Users"), "home".to_string()),
        ];
        let placed: Vec<(Option<String>, u16)> = place(&ports, &roots)
            .into_iter()
            .map(|(w, p)| (w, p.port))
            .collect();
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
        assert_eq!(
            agent_role("2.1.332", &none, Some(&exe)),
            Some(Role::Agent("Claude Code".into()))
        );
        assert_eq!(
            agent_role("codex", &none, None),
            Some(Role::Agent("Codex".into()))
        );
        assert_eq!(agent_role("dragent", &none, None), Some(Role::Dragent));
        assert_eq!(agent_role("vite", &none, None), None);
    }

    #[test]
    fn stop_takes_the_whole_job_but_never_a_terminal_shell() {
        let t = |rows: &[(u32, u32, u32, &str)]| {
            rows.iter()
                .map(|r| (r.0, r.1, r.2, r.3.to_string()))
                .collect::<Vec<_>>()
        };
        // `npm run dev` typed at zsh (under Dragent's terminal): its own group.
        let npm = t(&[
            (10, 1, 10, "dragent"),
            (20, 10, 20, "-zsh"),
            (30, 20, 30, "npm"),
            (31, 30, 30, "node"),
        ]);
        assert_eq!(job_of(31, &npm), Some(30));
        // A restart loop: a bash script leads the job; stopping only the
        // server would let the loop start it again.
        let looped = t(&[
            (10, 1, 10, "dragent"),
            (20, 10, 20, "zsh"),
            (40, 20, 40, "bash"),
            (41, 40, 40, "python3"),
        ]);
        assert_eq!(job_of(41, &looped), Some(40));
        // No job control: the server shares the terminal shell's group.
        let shared = t(&[
            (10, 1, 10, "dragent"),
            (20, 10, 20, "zsh"),
            (50, 20, 20, "python3"),
        ]);
        assert_eq!(job_of(50, &shared), None);
        // Under tmux / login: same rule.
        let tmux = t(&[(5, 1, 5, "tmux"), (6, 5, 6, "bash"), (7, 6, 6, "vite")]);
        assert_eq!(job_of(7, &tmux), None);
        assert_eq!(job_of(999, &npm), None);
    }

    #[test]
    fn runtimes_are_named_by_what_they_run() {
        let cmd = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(
            program_label(
                "node",
                &cmd(&["node", "/w/app/node_modules/.bin/vite", "--port", "5173"])
            ),
            "vite (node)"
        );
        assert_eq!(
            program_label("python3", &cmd(&["python3", "-m", "http.server", "8000"])),
            "http.server (python3)"
        );
        assert_eq!(
            program_label("postgres", &cmd(&["postgres", "-D", "/data"])),
            "postgres"
        );
    }
}
