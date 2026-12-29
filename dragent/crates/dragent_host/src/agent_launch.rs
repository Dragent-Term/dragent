//! The launch monitor: `dragent --dragent-agent-run <pane> -- <agent>`.
//!
//! Spawns the provider with its capture installed, waits for it, and records
//! the exit on the pane's [`crate::agent_sessions::AgentSession`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::agent_recovery::{self, HookKind, SessionIdStrategy, SessionRecovery};
use crate::agent_sessions::{
    ancestry_hook, exit_code, hook, index_terminal, launch_account, load, lock, note_hook_failure,
    resolve, save, stage_custom_agent, wait_for_memory, AgentSession, HOOK_ARG, RESUME_SETTLED,
    RUN_ARG, WAIT_ARG,
};
use crate::agent_user_hooks;

/// Upper bound for a provider command that mints a conversation id.
const MINT_TIMEOUT: Duration = Duration::from_secs(20);

/// The program to spawn for an agent invocation. On Windows a bare name only
/// matches `<name>.exe`, but npm installs agents as `.cmd` shims that the
/// shell found through PATHEXT: resolve it the same way, or wrapping would
/// stop those agents from starting.
pub(crate) fn program(executable: &str) -> PathBuf {
    #[cfg(windows)]
    if let Some(found) = resolve_program(
        executable,
        std::env::var_os("PATH")
            .map(|path| std::env::split_paths(&path).collect())
            .unwrap_or_default(),
        &std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()),
        |path| path.is_file(),
    ) {
        return found;
    }
    PathBuf::from(executable)
}

/// The process for an agent invocation. On Windows an npm `.cmd` shim is
/// seen through: it would run under `cmd.exe`, which caps a command line at
/// 8191 characters, and Rust refuses to pass a batch file an argument with a
/// line break (a first prompt often has one). The shim's script runs with
/// `node` instead (or the program it names, when that is an `.exe`), with
/// the same arguments. A shim it can't read is run as it is.
pub(crate) fn agent_command(executable: &str) -> Command {
    let program = program(executable);
    #[cfg(windows)]
    if let Some((runner, script)) = see_through_shim(&program) {
        let mut command = Command::new(runner);
        command.args(script);
        return command;
    }
    Command::new(program)
}

#[cfg(windows)]
fn see_through_shim(program: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    let extension = program.extension()?.to_string_lossy().to_ascii_lowercase();
    if extension != "cmd" && extension != "bat" {
        return None;
    }
    let dir = program.parent()?;
    let text = std::fs::read_to_string(program).ok()?;
    let target = npm_shim_target(&text, dir).filter(|target| target.is_file())?;
    let target_extension = target
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    if target_extension.as_deref() == Some("exe") {
        return Some((target, None));
    }
    let beside = dir.join("node.exe");
    let node = if beside.is_file() {
        beside
    } else {
        resolve_program(
            "node",
            std::env::var_os("PATH")
                .map(|path| std::env::split_paths(&path).collect())
                .unwrap_or_default(),
            ".EXE",
            |path| path.is_file(),
        )?
    };
    Some((node, Some(target)))
}

/// The file an npm shim runs: its quoted `%dp0%\…` (or `%~dp0\…`) path,
/// under `dir`. Only scripts and programs count, so a shim of another shape
/// is left alone.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn npm_shim_target(text: &str, dir: &Path) -> Option<PathBuf> {
    // Every quoted path under the shim's folder; the last that isn't the
    // `node.exe` it looks for beside itself is what it runs.
    let mut found = None;
    for start in ["\"%dp0%\\", "\"%~dp0\\"] {
        for (at, _) in text.match_indices(start) {
            let rest = &text[at + start.len()..];
            let Some(end) = rest.find('"') else { continue };
            let relative = &rest[..end];
            let lower = relative.to_ascii_lowercase();
            let runnable = [".js", ".cjs", ".mjs", ".exe"]
                .iter()
                .any(|e| lower.ends_with(e));
            if relative.is_empty() || relative.contains('%') || !runnable || lower == "node.exe" {
                continue;
            }
            if found.as_ref().is_none_or(|(earlier, _)| at > *earlier) {
                found = Some((at, relative));
            }
        }
    }
    let (_, relative) = found?;
    Some(
        relative
            .split('\\')
            .filter(|part| !part.is_empty())
            .fold(dir.to_path_buf(), |path, part| path.join(part)),
    )
}

/// The first `name` + extension that exists, searching `dirs` in order (or
/// beside `name` when it is a path). A name with an extension is left to
/// the OS, which resolves it exactly.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn resolve_program(
    name: &str,
    dirs: Vec<PathBuf>,
    extensions: &str,
    exists: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let path = Path::new(name);
    if name.is_empty() || path.extension().is_some() {
        return None;
    }
    let bases = if path.components().count() > 1 || path.is_absolute() {
        vec![path.to_path_buf()]
    } else {
        dirs.into_iter().map(|dir| dir.join(name)).collect()
    };
    bases.into_iter().find_map(|base| {
        extensions
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(|ext| {
                let mut candidate = base.clone().into_os_string();
                candidate.push(ext);
                PathBuf::from(candidate)
            })
            .find(|candidate| exists(candidate))
    })
}

/// Ask the provider for a new conversation id (`cursor-agent create-chat`).
/// Any failure leaves the launch unnamed: it is never matched up later.
fn mint(
    executable: &str,
    command: &[String],
    cwd: &Path,
    recovery: &SessionRecovery,
    account: &crate::agent_accounts::Binding,
) -> Option<String> {
    let mut process = agent_command(executable);
    crate::agent_accounts::configure(&mut process, account).ok()?;
    let mut child = process
        .args(command)
        .current_dir(dunce::simplified(cwd))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + MINT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) | Err(_) => return None,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let mut out = String::new();
    child
        .stdout
        .take()?
        .take(4096)
        .read_to_string(&mut out)
        .ok()?;
    let id = out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .last()?;
    recovery.valid_id(id).then(|| id.to_owned())
}

fn run(pane: Uuid, argv: Vec<String>) -> Result<i32, String> {
    let executable = argv.first().ok_or("missing executable")?.clone();
    let (provider, recovery) = resolve(pane, &executable).ok_or("unsupported provider")?;
    let mut args = argv[1..].to_vec();
    let cwd = std::env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(|e| e.to_string())?;
    let account = launch_account(pane, &provider, &cwd)?;
    crate::remote_mcp::register_account(&account)?;
    if account.selection != crate::agent_accounts::Selection::System {
        let status = crate::agent_accounts::status(&account, &program(&executable))?;
        if status != "Signed in" {
            return Err("Selected account needs sign-in in Settings → Provider accounts".into());
        }
    }
    let launch = recovery.parse_launch(&args);
    // A prompt given on the command line or piped in (heredoc delivery)
    // starts the conversation immediately.
    let prompted = launch.as_ref().is_some_and(|launch| launch.prompted)
        || !std::io::IsTerminal::is_terminal(&std::io::stdin());
    let resume_options = launch.map(|launch| launch.options);
    let resumed = recovery.is_resume(&args);
    let mut conversation_id = recovery.selected_id(&args);
    // A new agent waits while memory is critically low. One being resumed
    // (woken, or brought back after a restart) was already running here.
    #[cfg(not(target_family = "wasm"))]
    if resume_options.is_some() && !resumed {
        let waiting = AgentSession {
            organisation_id: dragent_paths::organisation_id(),
            pane_uuid: pane,
            generation: Uuid::new_v4(),
            provider: provider.clone(),
            account: Some(account.clone()),
            cwd: cwd.clone(),
            executable: executable.clone(),
            resume_options: resume_options.clone(),
            resumed,
            resume_confirmed: false,
            last_exit_code: None,
            conversation_id: None,
            active: true,
            workspace_id: std::env::var("DRAGENT_HOST_WORKSPACE_ID").unwrap_or_default(),
            terminal_id: std::env::var("DRAGENT_HOST_TERMINAL_ID").unwrap_or_default(),
            recovery: Some(recovery.clone()),
            used: false,
        };
        if !wait_for_memory(&waiting)? {
            return Ok(130);
        }
    }
    // A new interactive conversation gets its exact identity before the
    // provider starts, so it is durable even if the machine dies mid-turn.
    let mut named = Vec::new();
    if resume_options.is_some() && conversation_id.is_none() && !resumed {
        let id = match &recovery.strategy {
            SessionIdStrategy::Preassigned { .. } => Some(Uuid::new_v4().to_string()),
            SessionIdStrategy::Minted { command, .. } => {
                mint(&executable, command, &cwd, &recovery, &account)
            }
            SessionIdStrategy::Hook { .. } => None,
        };
        if let Some(id) = id {
            named = recovery.new_conversation_args(&id);
            conversation_id = Some(id);
        }
    }
    let mut record = AgentSession {
        organisation_id: dragent_paths::organisation_id(),
        pane_uuid: pane,
        generation: Uuid::new_v4(),
        provider,
        account: Some(account.clone()),
        cwd,
        executable,
        resume_options,
        resumed,
        resume_confirmed: false,
        last_exit_code: None,
        conversation_id,
        active: true,
        workspace_id: std::env::var("DRAGENT_HOST_WORKSPACE_ID").unwrap_or_default(),
        terminal_id: std::env::var("DRAGENT_HOST_TERMINAL_ID").unwrap_or_default(),
        recovery: Some(recovery.clone()),
        used: resumed || prompted,
    };
    let mut command = agent_command(&record.executable);
    // The canonical folder is `\\?\C:\…` on Windows, which cmd.exe (npm's
    // `.cmd` shims) rejects for C:\Windows: the agent gets the plain form.
    command.current_dir(dunce::simplified(&record.cwd));
    crate::agent_accounts::configure(&mut command, &account)?;
    {
        let _lock = lock(pane)?;
        // Resuming the pane's own conversation keeps what is known about it.
        if let Some(previous) = load(pane).filter(|previous| {
            record.conversation_id.is_some() && previous.conversation_id == record.conversation_id
        }) {
            record.used = previous.used || prompted;
        }
        // The terminal first: once the record can be seen, a prompt submitted
        // there must be found to belong to it. One that is missed leaves the
        // conversation counting as never used, and a reboot drops it.
        if !record.terminal_id.is_empty() {
            let _ = index_terminal(&record.terminal_id, pane);
        }
        save(&record)?;
    }
    // User-level hooks find this monitor by process ancestry.
    let registered = matches!(
        &recovery.strategy,
        SessionIdStrategy::Hook {
            hook: HookKind::UserConfig { .. }
        }
    ) && record.resume_options.is_some()
        && agent_user_hooks::process_started(std::process::id())
            .map(|started| {
                agent_user_hooks::register(&agent_user_hooks::Monitor {
                    organisation_id: record.organisation_id.clone(),
                    pane,
                    generation: record.generation,
                    started,
                })
                .is_ok()
            })
            .unwrap_or(false);
    #[cfg(unix)]
    let parent = unsafe { libc::getppid() };
    // Inject flags ahead of a `--` separator/initial prompt; adding them after
    // that separator would turn the hook configuration into prompt text.
    let original_len = args.len();
    let capture = match &recovery.strategy {
        SessionIdStrategy::Hook { hook } if record.resume_options.is_some() => {
            crate::agent_capture::install_capture(&mut command, &record, hook, &mut args)
        }
        _ => Ok(()),
    };
    // Codex's generated `-c` overrides must never be able to kill the launch
    // (a Codex config change rejecting one would brick every pane): probe
    // them out of band and, only on positive evidence of a rejection, launch
    // once without Dragent's capture (status falls back to terminal-output
    // heuristics). Never loops: one probe, one decision.
    let injected_len = args.len() - original_len;
    let strip_capture = capture.is_ok()
        && injected_len > 0
        && matches!(
            &recovery.strategy,
            SessionIdStrategy::Hook {
                hook: HookKind::CodexSessionStart
            }
        )
        && crate::agent_capture::codex_config_rejected(
            &record.executable,
            &record.cwd,
            &account,
            &args[original_len..],
        );
    if strip_capture {
        note_hook_failure(
            &pane,
            "codex rejected the generated config overrides; launching without Dragent hook capture",
        );
    }
    args.extend(named);
    // Move injected flags in front of original positional arguments.
    let added = args.split_off(original_len);
    args.splice(0..0, added);
    if strip_capture {
        crate::agent_capture::strip_injected(&mut args, injected_len);
    }
    let spawned = capture.and_then(|_| command.args(&args).spawn().map_err(|e| e.to_string()));
    #[cfg(unix)]
    unsafe {
        // The child already inherited the shell's normal signal disposition.
        // Let Ctrl-C interrupt it while this monitor survives to record exit.
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        // Shutdown and hang-up reach this monitor too: note them and keep
        // waiting, so an agent that exits cleanly on SIGTERM is not mistaken
        // for the user ending the conversation.
        libc::signal(
            libc::SIGTERM,
            note_shutdown as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGHUP,
            note_shutdown as *const () as libc::sighandler_t,
        );
    }
    #[cfg(windows)]
    console_events::install();
    let started = Instant::now();
    let result = spawned.and_then(|mut child| child.wait().map_err(|e| e.to_string()));
    let ran = started.elapsed();
    if registered {
        agent_user_hooks::unregister();
    }
    let code = result.as_ref().map(exit_code).unwrap_or(1);
    #[cfg(unix)]
    let interrupted = result
        .as_ref()
        .is_ok_and(|status| killed_externally(status) || shutting_down(parent));
    #[cfg(windows)]
    let interrupted = (result.is_ok() && console_events::closing())
        || crate::pty_supervisor::session_interrupted_by_update(&record.terminal_id);
    #[cfg(not(any(unix, windows)))]
    let interrupted = false;
    {
        let _lock = lock(pane)?;
        if let Some(current) = load(pane).filter(|r| r.generation == record.generation) {
            record = current;
            // Shutdown/hang-up is not the user ending the conversation: it
            // stays resumable for the next boot.
            record.active = interrupted;
            record.last_exit_code = Some(code);
            if record.resumed && ran >= RESUME_SETTLED {
                record.resume_confirmed = true;
            }
            save(&record)?;
        }
    }
    #[cfg(windows)]
    console_events::recorded();
    result?;
    Ok(code)
}

/// Windows delivers Ctrl+C and console close/logoff/shutdown to every process
/// on the console. The monitor leaves interrupts to the agent (otherwise the
/// shell would take the console back while the agent still runs), and notes
/// a closing console so an agent that then exits cleanly stays resumable.
#[cfg(windows)]
mod console_events {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_C_EVENT, CTRL_LOGOFF_EVENT,
        CTRL_SHUTDOWN_EVENT,
    };

    static CLOSING: AtomicBool = AtomicBool::new(false);
    static RECORDED: AtomicBool = AtomicBool::new(false);

    unsafe extern "system" fn handle(event: u32) -> i32 {
        match event {
            CTRL_C_EVENT | CTRL_BREAK_EVENT => 1,
            CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT | CTRL_SHUTDOWN_EVENT => {
                CLOSING.store(true, Ordering::SeqCst);
                // The process ends when this returns: first let the monitor
                // record that its agent was interrupted rather than ended.
                let deadline = Instant::now() + Duration::from_secs(3);
                while !RECORDED.load(Ordering::SeqCst) && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
                1
            }
            _ => 0,
        }
    }

    pub fn install() {
        unsafe {
            SetConsoleCtrlHandler(Some(handle), 1);
        }
    }

    /// A close/shutdown event arrived, allowing it the same grace as Unix.
    pub fn closing() -> bool {
        let deadline = Instant::now() + super::SHUTDOWN_GRACE;
        while !CLOSING.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    pub fn recorded() {
        RECORDED.store(true, Ordering::SeqCst);
    }
}

#[cfg(unix)]
static SHUTDOWN_SIGNALLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn note_shutdown(_: libc::c_int) {
    SHUTDOWN_SIGNALLED.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// How long a clean agent exit waits for signs of a system shutdown. The OS
/// signals every process nearly at once, so an agent that handled its own
/// SIGTERM may exit a moment before this monitor hears about it.
#[cfg(any(unix, windows))]
const SHUTDOWN_GRACE: Duration = Duration::from_millis(150);

/// This monitor was signalled to terminate or hang up, or its shell died.
#[cfg(unix)]
fn shutting_down(parent: libc::pid_t) -> bool {
    let signalled = || {
        SHUTDOWN_SIGNALLED.load(std::sync::atomic::Ordering::SeqCst)
            || unsafe { libc::getppid() } != parent
    };
    let deadline = Instant::now() + SHUTDOWN_GRACE;
    while !signalled() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// The agent was killed from outside (system shutdown, terminal hang-up),
/// rather than exiting or being interrupted by the user.
#[cfg(unix)]
fn killed_externally(status: &std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status
        .signal()
        .is_some_and(|signal| matches!(signal, libc::SIGHUP | libc::SIGTERM | libc::SIGKILL))
}

/// Dispatch before GUI initialization, storage migrations, and logger setup.
/// Hooks are silent; launching an agent inherits the original terminal I/O.
pub fn run_if_requested() -> Option<i32> {
    // Older hooks and launches carry no organisation argument: `local`.
    let mut args =
        dragent_paths::take_organisation_arg(std::env::args().skip(1).collect()).into_iter();
    let mode = args.next()?;
    if mode == "--dragent-agent-account-login" {
        return Some(
            match args
                .next()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| "Missing account ID".to_string())
                .and_then(crate::agent_accounts::login)
            {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("Provider accounts: {error}");
                    1
                }
            },
        );
    }
    if mode == "--dragent-account-run" {
        // An account's terminal command (`claude-work …`): its CLI, in its
        // environment, with the person's arguments.
        let id = args.next().and_then(|s| s.parse().ok());
        return Some(
            match id
                .ok_or_else(|| "Missing account ID".to_string())
                .and_then(|id| crate::agent_accounts::run(id, args.collect()))
            {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("Provider account: {error}");
                    1
                }
            },
        );
    }
    #[cfg(not(target_family = "wasm"))]
    if mode == crate::agent_usage::STATUS_LINE_ARG {
        // Claude Code's status line: never fails, prints what it shows.
        let account = args.next().unwrap_or_else(|| "system".into());
        return Some(crate::agent_usage::run_status_line(&account));
    }
    #[cfg(not(target_family = "wasm"))]
    if mode == WAIT_ARG {
        return Some(crate::start_wait::run_wait(
            &args.next().unwrap_or_else(|| "The agent".into()),
        ));
    }
    if mode == agent_user_hooks::ANCESTRY_HOOK_ARG {
        // Runs for every agent that has the user-level hook, inside Dragent
        // or not: never fail, the agent may surface hook errors. Prints only
        // what an agent Dragent started reads (`agent_told`).
        let _ = ancestry_hook();
        return Some(0);
    }
    if mode != RUN_ARG && mode != HOOK_ARG {
        return None;
    }
    let result = (|| {
        let pane =
            Uuid::parse_str(&args.next().ok_or("missing pane uuid")?).map_err(|e| e.to_string())?;
        if mode == HOOK_ARG {
            // The agent runs this on every prompt, tool use and stop, and
            // shows a failing hook as an error each time ("hook failed"). A
            // missed report only delays Dragent's status (the next one
            // catches up), so it never fails toward the agent: the reason
            // goes to Dragent's own log.
            let generation = args.next().and_then(|g| Uuid::parse_str(&g).ok());
            let outcome = match generation {
                Some(generation) => hook(pane, generation),
                None => Err("missing generation".into()),
            };
            if let Err(error) = outcome {
                note_hook_failure(&pane, &error);
            }
            Ok(0)
        } else {
            let separator = args.next();
            let provider = if separator.as_deref() == Some("--provider") {
                let provider = args.next().ok_or("Missing provider")?;
                if args.next().as_deref() != Some("--") {
                    return Err("missing argv separator".into());
                }
                Some(provider)
            } else {
                if separator.as_deref() != Some("--") {
                    return Err("missing argv separator".into());
                }
                None
            };
            let argv: Vec<String> = args.collect();
            if let Some(provider) = provider {
                let recovery =
                    agent_recovery::builtin(&provider).ok_or("Unsupported remote provider")?;
                stage_custom_agent(
                    pane,
                    &provider,
                    argv.first().ok_or("Missing executable")?,
                    &recovery,
                )?;
            }
            run(pane, argv)
        }
    })();
    Some(match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Agent session recovery: {error}");
            1
        }
    })
}
