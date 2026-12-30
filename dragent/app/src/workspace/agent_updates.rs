//! Updating agents' command-line tools in the background: one after another,
//! with nothing to watch. The Updates icon and popover show the progress; a
//! failure says why, and can be finished in a terminal.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use warpui::ViewContext;

use super::action::PromptAgent;
use super::app_update::UpdateNotice;
use super::status_updates::{self, Job, Outcome, ToolUpdate};
use super::view::WorkspaceView;
use crate::autoupdate::NoticeTone;
use crate::settings::{tool_catalog, AgentUpdates};

/// How long to wait for another update to finish before going ahead: past
/// this, something it left behind holds the lock.
const TURN_WAIT: Duration = Duration::from_secs(30 * 60);
pub(crate) const NEEDS_PASSWORD: &str = "It needs your administrator password. Finish it in a terminal.";
/// Redraw cadence while the icon spins.
const TICK: Duration = Duration::from_millis(100);
/// Longest reason shown from a tool's own output.
const REASON_CHARS: usize = 220;

fn log_path(tool: &str) -> PathBuf {
    dragent_paths::home()
        .join("logs")
        .join(format!("update-{tool}.log"))
}

/// Held while an update installs, by the installer too: one left running when
/// Dragent quit, or started by another Dragent, is waited for rather than
/// joined by a second. `None` where that isn't known, or after a long wait.
fn turn() -> Option<File> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: getuid has no preconditions.
        let name = format!("dragent-agent-update-{}.lock", unsafe { libc::getuid() });
        let file = File::create(std::env::temp_dir().join(name)).ok()?;
        let started = Instant::now();
        // SAFETY: a valid descriptor, open for this whole call.
        while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            if started.elapsed() > TURN_WAIT {
                return None;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Some(file)
    }
    #[cfg(not(unix))]
    None
}

/// Run `command` with nobody to ask: no input and no terminal, so a tool that
/// wants a password fails at once instead of waiting forever. Output goes to
/// `log`, not a pipe, so quitting Dragent doesn't cut an install short. There
/// is no time limit either: an installer stopped halfway leaves a broken tool.
pub(crate) fn run(command: &str, log: &Path, turn: Option<&File>) -> Result<(), String> {
    if let Some(folder) = log.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let output = File::create(log).map_err(|e| crate::i18n::translate_fmt("workspace.agent_updates.couldnt-start-update", "Couldn't start the update: {error}.", &[("error", &e.to_string())]))?;
    let errors = output
        .try_clone()
        .map_err(|e| crate::i18n::translate_fmt("workspace.agent_updates.couldnt-start-update", "Couldn't start the update: {error}.", &[("error", &e.to_string())]))?;
    let mut process = Command::new("sh");
    process
        .arg("-c")
        .arg(command)
        .env("NONINTERACTIVE", "1")
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors);
    // An app opened from the Finder has a narrow PATH.
    if let Ok(path) = std::env::join_paths(dragent_host::host_tools::search_dirs()) {
        process.env("PATH", path);
    }
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        let turn = turn.map(|file| file.as_raw_fd());
        // SAFETY: setsid and fcntl are async-signal-safe. setsid leaves the
        // terminal Dragent may have been started from; clearing the flag lets
        // the installer keep the lock.
        unsafe {
            process.pre_exec(move || {
                libc::setsid();
                if let Some(turn) = turn {
                    libc::fcntl(turn, libc::F_SETFD, 0);
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = turn;
    let status = process
        .status()
        .map_err(|e| crate::i18n::translate_fmt("workspace.agent_updates.couldnt-start-update", "Couldn't start the update: {error}.", &[("error", &e.to_string())]))?;
    if status.success() {
        return Ok(());
    }
    let bytes = std::fs::read(log).unwrap_or_default();
    Err(reason(&String::from_utf8_lossy(&bytes)))
}

/// Why an update failed, from what it printed.
pub(crate) fn reason(output: &str) -> String {
    let lower = output.to_ascii_lowercase();
    if lower.contains("sudo:") {
        return NEEDS_PASSWORD.into();
    }
    if lower.contains("enotfound") || lower.contains("could not resolve host") {
        return crate::i18n::translate("workspace.agent_updates.no-internet", "There's no internet connection.");
    }
    if lower.contains("enospc") || lower.contains("no space left") {
        return crate::i18n::translate("workspace.agent_updates.disk-full", "The disk is full.");
    }
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    // npm leads with a bare code ("npm error code E404"), then the sentence.
    let npm = lines
        .iter()
        .filter_map(|line| line.strip_prefix("npm error "))
        .find(|line| !line.starts_with("code "));
    let named = npm.as_ref().or_else(|| {
        lines
            .iter()
            .find(|line| line.to_ascii_lowercase().starts_with("error"))
    });
    match named.or(lines.last()) {
        Some(line) if line.chars().count() > REASON_CHARS => {
            line.chars().take(REASON_CHARS).chain(['…']).collect()
        }
        Some(line) => line.to_string(),
        None => crate::i18n::translate("workspace.agent_updates.stopped-without-saying-why", "It stopped without saying why."),
    }
}

/// The version of the copy Dragent runs now, or why there is none to read.
fn installed(tool: &str) -> Result<Option<String>, String> {
    use dragent_host::development::ToolStatus;
    let report = dragent_host::host_tools::report_after_install(&tool_catalog::query(tool));
    match report.status {
        ToolStatus::Ready => Ok(report
            .version
            .as_deref()
            .and_then(status_updates::parse_version)
            .map(|version| status_updates::show_version(&version))),
        _ => Err(report.detail.unwrap_or_else(|| crate::i18n::translate("workspace.agent_updates.cant-be-found", "It can't be found."))),
    }
}

/// How an update whose command ended well went, from what runs now.
fn verdict(before: &str, latest: &str, now: Result<Option<String>, String>) -> Job {
    match now {
        // A command can end well without having changed the copy that runs.
        Ok(Some(now)) if now == before => Job::Failed(crate::i18n::translate_fmt("workspace.agent_updates.still-same-version", "The update finished, but version {version} is still the one in use.", &[("version", &before[..])])),
        Ok(Some(now)) => Job::Done(now),
        // It starts, but wouldn't say which version it is.
        Ok(None) => Job::Done(latest.to_string()),
        Err(why) => Job::Failed(crate::i18n::translate_fmt("workspace.agent_updates.finished-but-doesnt-start", "The update finished, but it doesn't start. {why}", &[("why", why.as_str())])),
    }
}

fn update(item: &ToolUpdate) -> Job {
    let (Some(tool), Some(command)) = (item.agent.cli(), item.command.as_deref()) else {
        return Job::Failed(crate::i18n::translate("workspace.agent_updates.doesnt-know-how-to-update", "Dragent doesn't know how to update it."));
    };
    let before = &item.installed;
    let turn = turn();
    // The update waited for may have been this one.
    if let Ok(Some(now)) = installed(tool) {
        if now != *before {
            return Job::Done(now);
        }
    }
    log::info!("[updates] updating {tool} from {before}");
    let job = match run(command, &log_path(tool), turn.as_ref()) {
        Ok(()) => verdict(before, &item.latest, installed(tool)),
        Err(why) => Job::Failed(why),
    };
    match &job {
        Job::Failed(why) => log::warn!("[updates] {tool} failed: {why}"),
        _ => log::info!("[updates] {tool}: {job:?}"),
    }
    job
}

/// Update `agents` one after another, off the UI thread. (Two global npm
/// installs at once can break each other.) An `automatic` update steps aside
/// for a session started meanwhile, and leaves one that needs a password as a
/// reminder instead of an error.
fn start(agents: &[PromptAgent], automatic: bool) {
    let queue = status_updates::queue(agents);
    if queue.is_empty() {
        return;
    }
    crate::bg::detach(move || {
        for item in queue {
            if automatic && in_use(item.agent) {
                status_updates::put_back(item.agent, false);
                continue;
            }
            status_updates::set_job(item.agent, Job::Running);
            let job = update(&item);
            if automatic && job == Job::Failed(NEEDS_PASSWORD.into()) {
                status_updates::put_back(item.agent, true);
            } else {
                status_updates::set_job(item.agent, job);
            }
        }
    });
}

fn in_use(agent: PromptAgent) -> bool {
    agent
        .cli()
        .is_some_and(|tool| !dragent_host::tool_running::running(&[tool]).is_empty())
}

/// Those of `agents` that may be updated without asking now.
fn free_to_update(agents: Vec<PromptAgent>) -> Vec<PromptAgent> {
    let tools: Vec<&str> = agents.iter().filter_map(|agent| agent.cli()).collect();
    let running = dragent_host::tool_running::running(&tools);
    agents
        .into_iter()
        .filter(|agent| {
            agent.cli().is_some_and(|tool| {
                !running.iter().any(|name| name == tool)
                    && !crate::settings::agent_update_optout::opted_out(tool)
            })
        })
        .collect()
}

/// "Claude Code", "Claude Code and Codex", "Claude Code, Codex and Gemini".
fn names(agents: &[PromptAgent]) -> String {
    let labels: Vec<&str> = agents.iter().map(|agent| agent.label()).collect();
    match labels.split_last() {
        None => String::new(),
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => crate::i18n::translate_fmt("workspace.agent_updates.names-and", "{names} and {last}", &[("names", &rest.join(", ")), ("last", last)]),
    }
}

/// What to say once every update has ended.
fn notice(outcomes: &[Outcome], id: u64) -> Option<UpdateNotice> {
    let failed: Vec<&Outcome> = outcomes
        .iter()
        .filter(|outcome| matches!(outcome.job, Job::Failed(_)))
        .collect();
    let (title, detail, tone) = match (failed.as_slice(), outcomes) {
        ([], []) => return None,
        ([], [one]) => (
            crate::i18n::translate_fmt("workspace.agent_updates.agent-updated", "{agent} updated", &[("agent", one.agent.label())]),
            match &one.job {
                Job::Done(version) => crate::i18n::translate_fmt("workspace.agent_updates.now-version", "It's now version {version}.", &[("version", version.as_str())]),
                _ => String::new(),
            },
            NoticeTone::Good,
        ),
        ([], all) => (
            crate::i18n::translate_fmt("workspace.agent_updates.agents-updated-count", "{count} agents updated", &[("count", &all.len().to_string())]),
            names(&all.iter().map(|o| o.agent).collect::<Vec<_>>()),
            NoticeTone::Good,
        ),
        ([one], _) => (
            crate::i18n::translate_fmt("workspace.agent_updates.agent-not-updated", "{agent} wasn't updated", &[("agent", one.agent.label())]),
            match &one.job {
                Job::Failed(why) => why.clone(),
                _ => String::new(),
            },
            NoticeTone::Bad,
        ),
        (many, _) => (
            crate::i18n::translate_fmt("workspace.agent_updates.agents-not-updated-count", "{count} agents weren't updated", &[("count", &many.len().to_string())]),
            crate::i18n::translate_fmt("workspace.agent_updates.open-updates-to-see-why", "{names}. Open Updates in the bottom bar to see why.", &[("names", &names(&many.iter().map(|o| o.agent).collect::<Vec<_>>()))]),
            NoticeTone::Bad,
        ),
    };
    Some(UpdateNotice {
        title,
        detail,
        tone,
        id,
        button: None,
    })
}

impl WorkspaceView {
    pub(crate) fn update_agent_tools(
        &mut self,
        agents: &[PromptAgent],
        ctx: &mut ViewContext<Self>,
    ) {
        // The update commands are POSIX shell; Windows runs them in the
        // terminal, which brings a shell that can.
        if cfg!(windows) {
            for agent in agents {
                self.update_agent_in_terminal(*agent, ctx);
            }
            return;
        }
        self.begin_agent_updates(agents, false, ctx);
    }

    fn begin_agent_updates(
        &mut self,
        agents: &[PromptAgent],
        automatic: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let following = status_updates::updating();
        start(agents, automatic);
        if !following {
            self.follow_agent_updates(ctx);
        }
        ctx.notify();
    }

    /// With automatic updates on, install what is waiting for agents nobody
    /// is using. Called often; looks at what runs only now and then.
    pub(crate) fn auto_update_agents(&mut self, ctx: &mut ViewContext<Self>) {
        let choice = crate::settings::AppSettings::global().agent.agent_updates;
        if choice != AgentUpdates::Auto || cfg!(windows) {
            return;
        }
        let waiting = status_updates::waiting_for_auto();
        if waiting.is_empty() {
            return;
        }
        // Looking at every process is work for a background thread.
        ctx.spawn(
            crate::bg::run_result(move || Ok(free_to_update(waiting))),
            |view, free: Result<_, String>, ctx| {
                if let Some(free) = free.ok().filter(|free| !free.is_empty()) {
                    view.begin_agent_updates(&free, true, ctx);
                }
            },
        );
    }

    /// Redraw while updates run, then say how they went.
    fn follow_agent_updates(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.notify();
        if status_updates::updating() {
            ctx.spawn(warpui::r#async::Timer::after(TICK), |view, _, ctx| {
                view.follow_agent_updates(ctx)
            });
            return;
        }
        let id = self.update_notice.as_ref().map_or(1, |n| n.id + 1);
        if let Some(notice) = notice(&status_updates::take_outcomes(), id) {
            self.show_notice(notice, ctx);
        }
    }

    /// Run one update where the person can answer it (a password).
    pub(crate) fn update_agent_in_terminal(
        &mut self,
        agent: PromptAgent,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(command) = status_updates::hand_over(agent) else {
            return;
        };
        self.updates_menu_open = false;
        self.open_page_command_terminal(&crate::i18n::translate_fmt("workspace.action_menus.update-agent", "Update {agent}", &[("agent", agent.label())]), None, &command, ctx);
        ctx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(agent: PromptAgent, job: Job) -> Outcome {
        Outcome { agent, job }
    }

    #[test]
    fn a_failure_says_why_in_plain_words() {
        let _guard = crate::i18n::test_lock().lock().unwrap();
        crate::i18n::set_active_locale_for_test("en");
        assert_eq!(
            reason("sudo: a terminal is required to read the password"),
            "It needs your administrator password. Finish it in a terminal."
        );
        assert_eq!(
            reason("npm error code ENOTFOUND\nnpm error network"),
            "There's no internet connection."
        );
        assert_eq!(
            reason("==> Upgrading\nError: Cask 'claude-code' is broken.\nmore"),
            "Error: Cask 'claude-code' is broken."
        );
        assert_eq!(
            reason("npm error code E404\nnpm error 404 Not Found - GET x\nnpm error more"),
            "404 Not Found - GET x"
        );
        assert_eq!(reason("one\ntwo\n\n"), "two");
        assert_eq!(reason(""), "It stopped without saying why.");
        assert!(reason(&"x".repeat(900)).chars().count() <= REASON_CHARS + 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_command_runs_unattended() {
        let folder = tempfile::tempdir().unwrap();
        let log = folder.path().join("update.log");
        assert_eq!(run("echo fine", &log, None), Ok(()));
        // Nobody can answer, so reading input ends at once.
        assert_eq!(
            run(
                "read answer || { echo 'error: no answer'; exit 3; }",
                &log,
                None
            ),
            Err("error: no answer".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_installer_keeps_its_turn_when_dragent_lets_go() {
        use std::os::fd::AsRawFd;
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let free = |file: &File| unsafe {
            libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0
        };
        let ours = File::create(&path).unwrap();
        assert!(free(&ours));
        let log = folder.path().join("update.log");
        // The shell ends at once; what it started goes on, as an installer
        // does when Dragent quits.
        assert_eq!(run("sleep 2 >/dev/null 2>&1 &", &log, Some(&ours)), Ok(()));
        drop(ours);
        let next = File::create(&path).unwrap();
        assert!(!free(&next), "the installer still holds it");
        // Its two seconds may take longer on a busy machine.
        let started = std::time::Instant::now();
        while !free(&next) {
            assert!(started.elapsed() < Duration::from_secs(20), "it never let go");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn an_update_is_judged_by_what_runs_afterwards() {
        let now = |version: &str| Ok(Some(version.to_string()));
        assert_eq!(verdict("1.0", "2.0", now("2.0")), Job::Done("2.0".into()));
        assert!(matches!(verdict("1.0", "2.0", now("1.0")), Job::Failed(_)));
        // Too slow to say: the install went well and it starts.
        assert_eq!(verdict("1.0", "2.0", Ok(None)), Job::Done("2.0".into()));
        assert!(matches!(
            verdict("1.0", "2.0", Err("It crashed.".into())),
            Job::Failed(_)
        ));
    }

    #[test]
    fn the_notice_leads_with_what_failed() {
        assert_eq!(notice(&[], 1), None);
        let good = notice(
            &[outcome(PromptAgent::Claude, Job::Done("2.1.352".into()))],
            1,
        )
        .unwrap();
        assert_eq!(good.detail, "It's now version 2.1.352.");
        assert_eq!(good.tone, NoticeTone::Good);
        let mixed = notice(
            &[
                outcome(PromptAgent::Claude, Job::Done("2.1.352".into())),
                outcome(PromptAgent::Codex, Job::Failed("The disk is full.".into())),
            ],
            1,
        )
        .unwrap();
        assert_eq!(mixed.title, "Codex wasn't updated");
        assert_eq!(mixed.detail, "The disk is full.");
        assert_eq!(mixed.tone, NoticeTone::Bad);
    }
}
