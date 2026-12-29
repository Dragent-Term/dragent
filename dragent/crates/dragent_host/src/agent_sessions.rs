//! Exact provider conversation identity, independent of a daemon PTY lifetime.
//!
//! The launch helper and provider hooks run inside the host-owned terminal,
//! including while the GUI is disconnected. Records are keyed by pane UUID;
//! a generation fences late hooks from a previous invocation. Never discover
//! conversations by cwd, provider name, or "most recent" session.
//!
//! How each agent reports and resumes its conversation is data
//! ([`crate::agent_recovery::SessionRecovery`]): built-ins come from
//! [`crate::agent_recovery::builtin`], custom agents are staged per pane by
//! the GUI before launch ([`stage_custom_agent`]).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent_recovery::{self, HookKind, SessionIdStrategy, SessionRecovery};
use crate::agent_user_hooks;
use crate::chat::Tool;

pub mod step;
mod variables;
use variables::variables_set;

pub const RUN_ARG: &str = "--dragent-agent-run";
/// Holds a terminal's next command until memory allows its agent to start.
pub const WAIT_ARG: &str = "--dragent-agent-wait";
pub const HOOK_ARG: &str = "--dragent-agent-session-hook";
/// How long an agent waits for a hook, in seconds. Generous: launching the
/// helper can take several seconds on Windows (an unsigned binary scanned on
/// every start), and an agent kills a hook that runs past its limit.
pub const HOOK_TIMEOUT_SECS: u64 = 30;
/// A resumed agent that ran this long resumed its conversation: one whose
/// resume fails exits at once. Confirms resumes of agents without hooks.
pub(crate) const RESUME_SETTLED: Duration = Duration::from_secs(30);

const STAGED_AGENT: &str = "custom-agent.json";
/// The agent's last reply, kept for automation runs.
const REPLY: &str = "reply.json";
/// Longest reply kept, in bytes.
const REPLY_LIMIT: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSession {
    #[serde(default = "dragent_paths::local_organisation_id")]
    pub organisation_id: String,
    pub pane_uuid: Uuid,
    pub generation: Uuid,
    /// Built-in executable name, or a custom agent's `custom:<slug>`.
    pub provider: String,
    /// Captured account identity; legacy records remain on the system login.
    #[serde(default)]
    pub account: Option<crate::agent_accounts::Binding>,
    pub cwd: PathBuf,
    pub executable: String,
    /// Only interactive launch options, never the original user prompt.
    pub resume_options: Option<Vec<String>>,
    pub conversation_id: Option<String>,
    pub active: bool,
    #[serde(default)]
    pub resumed: bool,
    /// The resumed agent reported its conversation, so the resume worked: a
    /// later failing exit is a crash to recover from, not a failed resume.
    #[serde(default)]
    pub resume_confirmed: bool,
    #[serde(default)]
    pub last_exit_code: Option<i32>,
    pub workspace_id: String,
    pub terminal_id: String,
    /// Recovery descriptor captured at launch, so a resume after reboot uses
    /// the same mechanism even if the agent's definition changed since.
    /// Absent in records written before descriptors existed.
    #[serde(default)]
    pub recovery: Option<SessionRecovery>,
    /// The conversation received a prompt: given at launch, piped in, typed
    /// into the pane, or reported by a prompt hook. Records from before this
    /// was tracked count as used, so nothing is ever started over by mistake.
    #[serde(default = "assume_used")]
    pub used: bool,
}

fn assume_used() -> bool {
    true
}

/// One provider hook report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEvent {
    pub session_id: String,
    pub event: String,
    pub source: Option<String>,
    pub subagent: bool,
    /// What the agent said last, when the provider reports it on Stop.
    pub last_message: Option<String>,
    /// The tool it is about.
    pub step: Option<Tool>,
}

impl HookEvent {
    fn parse(data: &str) -> Result<Self, String> {
        let value: serde_json::Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
        let text = |key: &str| value.get(key).and_then(|v| v.as_str()).map(str::to_owned);
        Ok(Self {
            session_id: text("session_id").ok_or("missing provider session id")?,
            event: text("hook_event_name").unwrap_or_default(),
            source: text("source"),
            subagent: text("agent_id").or_else(|| text("agentId")).is_some(),
            last_message: text("last_assistant_message").filter(|text| !text.trim().is_empty()),
            step: step::in_report(&value),
        })
    }
}

/// An exit the person caused with Ctrl+C, not a crash: some agents (Gemini)
/// end on it with the interrupt's status, 130 on macOS and Linux
/// (128 + SIGINT) and STATUS_CONTROL_C_EXIT on Windows.
fn quit_with_ctrl_c(code: i32) -> bool {
    code == 130 || code == 0xC000_013A_u32 as i32
}

impl AgentSession {
    pub fn resume_failed(&self) -> bool {
        self.resumed
            && !self.resume_confirmed
            && !self.active
            && self.last_exit_code.is_some_and(|code| code != 0)
    }

    /// The agent of a used, interactive conversation exited with an error
    /// (it crashed or was killed), so the pane can resume that conversation.
    /// A failed resume is not a crash: resuming again would fail again.
    pub fn crashed(&self) -> bool {
        !self.active
            && self
                .last_exit_code
                .is_some_and(|code| code != 0 && !quit_with_ctrl_c(code))
            && !self.resume_failed()
            && self.used
            && self.resume_options.is_some()
            && self.conversation_id.is_some()
            && self.recovery().is_some()
    }

    /// Nothing can be resumed, and nothing would be lost by starting over:
    /// the conversation never received a prompt.
    pub fn nothing_to_resume(&self) -> bool {
        !self.used
            && self.resume_options.is_some()
            && (self.resume_failed() || (self.active && self.conversation_id.is_none()))
    }

    /// Apply a hook report; returns whether the record changed. `by_ancestry`
    /// reports come from user-level hooks, which also fire for the same agent
    /// run nested inside this one: those only confirm the pane's own id.
    pub fn apply_hook(&mut self, event: &HookEvent, by_ancestry: bool) -> bool {
        let before = (
            self.conversation_id.clone(),
            self.used,
            self.resume_confirmed,
        );
        let id = Some(event.session_id.clone());
        let known = self.conversation_id.is_some();
        match (event.event.as_str(), event.source.as_deref()) {
            ("UserPromptSubmit", _) => {
                if !known || (!by_ancestry && self.conversation_id != id) {
                    self.conversation_id = id.clone();
                }
                if self.conversation_id == id {
                    self.used = true;
                }
            }
            // A cleared conversation starts empty; a picked one exists.
            (_, Some("clear")) => {
                self.conversation_id = id;
                self.used = false;
            }
            (_, Some("resume")) => {
                self.conversation_id = id;
                self.used = true;
            }
            (_, Some("startup")) if by_ancestry && known => {}
            _ => {
                if self.conversation_id != id {
                    self.conversation_id = id;
                }
            }
        }
        // Only the pane's own conversation confirms its resume: a user-level
        // report may come from the same agent run nested inside this one.
        let own = !by_ancestry || before.0.as_deref() == Some(event.session_id.as_str());
        if self.resumed && own && self.conversation_id.as_deref() == Some(event.session_id.as_str())
        {
            self.resume_confirmed = true;
        }
        before
            != (
                self.conversation_id.clone(),
                self.used,
                self.resume_confirmed,
            )
    }

    pub fn recovery(&self) -> Option<SessionRecovery> {
        self.recovery
            .clone()
            .or_else(|| agent_recovery::builtin(&self.provider))
    }
}

/// A custom agent's recovery descriptor, staged by the GUI for one pane.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StagedAgent {
    provider: String,
    executable: String,
    recovery: SessionRecovery,
}

/// Declare the custom agent launched next in `pane`. The launch helper only
/// applies it to an invocation of the same executable.
pub fn stage_custom_agent(
    pane: Uuid,
    provider: &str,
    executable: &str,
    recovery: &SessionRecovery,
) -> Result<(), String> {
    let dir = private_directory(pane)?;
    let staged = StagedAgent {
        provider: provider.to_owned(),
        executable: agent_recovery::executable_name(executable).to_owned(),
        recovery: recovery.clone(),
    };
    write_atomic(
        &dir,
        STAGED_AGENT,
        &serde_json::to_vec(&staged).map_err(|e| e.to_string())?,
    )
}

/// Provider id and recovery descriptor for an invocation of `executable`.
/// Stage an explicit account before the pane's first invocation. No credentials.
pub fn stage_account(pane: Uuid, binding: &crate::agent_accounts::Binding) -> Result<(), String> {
    crate::agent_accounts::Registry::load()?.validate(binding)?;
    if load(pane).is_some() {
        return Err("Account switching requires a new session".into());
    }
    write_atomic(
        &private_directory(pane)?,
        "account.json",
        &serde_json::to_vec(binding).map_err(|_| "Could not stage account")?,
    )
}
pub(crate) fn launch_account(
    pane: Uuid,
    provider: &str,
    cwd: &Path,
) -> Result<crate::agent_accounts::Binding, String> {
    use crate::agent_accounts::{Binding, Registry, Selection};
    let registry = Registry::load()?;
    // A pane is pinned for its lifetime, including fresh/retry/reboot commands.
    let binding = if let Some(previous) = load(pane).filter(|p| p.provider == provider) {
        previous
            .account
            .unwrap_or_else(|| Binding::system(provider))
    } else {
        let inherited = || {
            registry.resolve(
                provider,
                crate::agent_accounts::project_for(cwd, &registry).as_deref(),
                &Selection::Inherit,
            )
        };
        match fs::read(directory(pane).join("account.json")) {
            Ok(bytes) => {
                let staged: Binding =
                    serde_json::from_slice(&bytes).map_err(|_| "Staged account is invalid")?;
                // An account staged for another agent in this pane (Claude
                // launched with a chosen account, then `opencode` typed in
                // the same terminal) doesn't apply: this agent inherits its
                // own default instead of refusing to start.
                if staged.provider == provider {
                    staged
                } else {
                    inherited()?
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => inherited()?,
            Err(_) => return Err("Could not read staged account".into()),
        }
    };
    if binding.provider != provider {
        return Err("Selected account belongs to a different agent".into());
    }
    registry.validate(&binding)?;
    Ok(binding)
}

pub(crate) fn resolve(pane: Uuid, executable: &str) -> Option<(String, SessionRecovery)> {
    let name = agent_recovery::executable_name(executable);
    if let Some(recovery) = agent_recovery::builtin(name) {
        return Some((name.to_owned(), recovery));
    }
    let bytes = fs::read(directory(pane).join(STAGED_AGENT)).ok()?;
    let staged: StagedAgent = serde_json::from_slice(&bytes).ok()?;
    (staged.executable == name).then_some((staged.provider, staged.recovery))
}

pub(crate) fn exit_code(status: &std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
    }
    #[cfg(not(unix))]
    {
        status.code().unwrap_or(1)
    }
}

pub(crate) fn directory(pane: Uuid) -> PathBuf {
    dragent_paths::organisation_dir()
        .join("agent-sessions")
        .join(pane.to_string())
}

/// Marker file of a pane whose agent was put to sleep to free memory.
const ASLEEP: &str = "asleep";

/// Mark a pane's agent as asleep (its process was stopped on purpose and
/// resumes on the same conversation when the pane is opened), or awake.
/// While asleep, restoring the pane never starts its agent by itself.
pub fn set_asleep(pane: Uuid, asleep: bool) -> Result<(), String> {
    let marker = directory(pane).join(ASLEEP);
    if asleep {
        let dir = private_directory(pane)?;
        write_atomic(&dir, ASLEEP, b"1")
    } else {
        match std::fs::remove_file(&marker) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// Whether a pane's agent was put to sleep and hasn't been woken.
pub fn is_asleep(pane: Uuid) -> bool {
    directory(pane).join(ASLEEP).is_file()
}

/// Marker file of a pane whose agent waits for memory before it starts. It
/// names the launch monitor that waits.
const WAITING: &str = "waiting";

/// Whether `pane`'s agent hasn't started yet because it waits for memory.
/// A marker whose monitor is gone (its terminal was closed) doesn't count.
#[cfg(not(target_family = "wasm"))]
pub fn is_waiting(pane: Uuid) -> bool {
    fs::read(directory(pane).join(WAITING))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<crate::agent_memory::Proc>(&bytes).ok())
        .is_some_and(|monitor| monitor.is_running())
}

/// Wait for memory before starting `provider` in `pane`. While it waits the
/// pane has an active record of an unused conversation, so whoever looks for
/// its agent finds one that hasn't begun rather than none. `false`: the
/// person called the start off.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn wait_for_memory(record: &AgentSession) -> Result<bool, String> {
    let pane = record.pane_uuid;
    let previous = load(pane);
    let mut waited = false;
    let outcome = crate::start_wait::wait_for_turn(
        &pane.to_string(),
        &record.terminal_id,
        &record.provider,
        || {
            waited = true;
            let saved = lock(pane).and_then(|_lock| {
                if !record.terminal_id.is_empty() {
                    let _ = index_terminal(&record.terminal_id, pane);
                }
                let dir = private_directory(pane)?;
                let me = crate::agent_memory::Proc::this().ok_or("no process record")?;
                let me = serde_json::to_vec(&me).map_err(|e| e.to_string())?;
                write_atomic(&dir, WAITING, &me)?;
                save(record)
            });
            if let Err(error) = saved {
                eprintln!("Agent session recovery: {error}");
            }
        },
    );
    if waited {
        let _lock = lock(pane)?;
        let _ = fs::remove_file(directory(pane).join(WAITING));
        if outcome == crate::start_wait::Outcome::Cancelled {
            let mut left = previous.unwrap_or_else(|| record.clone());
            left.active = false;
            save(&left)?;
        }
    }
    Ok(outcome == crate::start_wait::Outcome::Start)
}

/// A durable request to wake a sleeping agent, read by the app's sleep
/// sweep. One small file per pane: idempotent, the latest reason wins.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct WakeRequest {
    reason: String,
    at_ms: u64,
}

fn wake_dir() -> PathBuf {
    dragent_paths::organisation_dir()
        .join("agent-sessions")
        .join("wake-requests")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn request_wake_in(wake: &Path, pane: Uuid, reason: &str) -> Result<(), String> {
    fs::create_dir_all(wake).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(wake, fs::Permissions::from_mode(0o700));
    }
    let request = WakeRequest {
        reason: reason.to_owned(),
        at_ms: now_ms(),
    };
    write_atomic(
        wake,
        &format!("{pane}.json"),
        &serde_json::to_vec(&request).map_err(|e| e.to_string())?,
    )
}

fn take_wake_requests_in(wake: &Path) -> Vec<(Uuid, String)> {
    let Ok(entries) = fs::read_dir(wake) else {
        return Vec::new();
    };
    // Rename-then-read: a request written while this runs lands as a fresh
    // file at the original path (or is the content renamed), so it is
    // returned now or left for the next sweep, never deleted unseen.
    let mut taken: Vec<(Uuid, String, u64)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let stem = name.strip_suffix(".json").unwrap_or(&name);
        let Ok(pane) = Uuid::parse_str(stem) else {
            continue;
        };
        let source = entry.path();
        let claimed = wake.join(format!(".taken-{}-{name}", Uuid::new_v4().simple()));
        if fs::rename(&source, &claimed).is_err() {
            continue;
        }
        let contents = fs::read(&claimed);
        let _ = fs::remove_file(&claimed);
        let Ok(bytes) = contents else {
            continue;
        };
        if let Ok(request) = serde_json::from_slice::<WakeRequest>(&bytes) {
            taken.push((pane, request.reason, request.at_ms));
        } else if let Ok(text) = String::from_utf8(bytes) {
            let reason = text.trim().to_owned();
            if !reason.is_empty() {
                taken.push((pane, reason, 0));
            }
        }
    }
    taken.sort_by_key(|(_, _, at_ms)| *at_ms);
    taken
        .into_iter()
        .map(|(pane, reason, _)| (pane, reason))
        .collect()
}

/// Record that sleeping agent `pane` is needed awake. Idempotent: the latest
/// reason and time win. A pane with no session record is a no-op success, so
/// callers never have to check first.
pub fn request_wake(pane: Uuid, reason: &str) -> Result<(), String> {
    if load(pane).is_none() {
        return Ok(());
    }
    request_wake_in(&wake_dir(), pane, reason)
}

/// Return and clear all pending wake requests. A request written while this
/// runs is never lost: it is returned now or left for the next call.
pub fn take_wake_requests() -> Vec<(Uuid, String)> {
    take_wake_requests_in(&wake_dir())
}

fn private_directory(pane: Uuid) -> Result<PathBuf, String> {
    let dir = directory(pane);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

/// Shared between helpers and restore workers. A process crash releases the
/// OS lock; no stale sentinel can permanently prevent recovery.
pub fn lock(pane: Uuid) -> Result<File, String> {
    let dir = private_directory(pane)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .open(dir.join("session.lock"))
        .map_err(|e| e.to_string())?;
    file.lock().map_err(|e| e.to_string())?;
    Ok(file)
}

pub fn load(pane: Uuid) -> Option<AgentSession> {
    let bytes = fs::read(directory(pane).join("session.json")).ok()?;
    let record: AgentSession = serde_json::from_slice(&bytes).ok()?;
    (record.pane_uuid == pane && record.organisation_id == dragent_paths::organisation_id())
        .then_some(record)
}

/// [`load`] for hot UI paths (every render or sidebar sync): the parsed
/// record is reused until `session.json` changes on disk.
pub fn load_cached(pane: Uuid) -> Option<AgentSession> {
    let record = crate::file_memo::parsed(&directory(pane).join("session.json"), |bytes| {
        serde_json::from_slice::<AgentSession>(bytes).ok()
    })
    .ok()??;
    (record.pane_uuid == pane && record.organisation_id == dragent_paths::organisation_id())
        .then(|| (*record).clone())
}

/// Latest provider activity, bound to a launch generation and conversation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentActivity {
    pub generation: Uuid,
    pub conversation_id: String,
    pub event: String,
    pub at_ms: u64,
}

impl AgentActivity {
    /// Bootstrap snapshots never notify. A new terminal event does, even if
    /// a complete short turn happened between polls and both snapshots say Stop.
    pub fn notification_after(
        &self,
        previous: Option<&(Uuid, u64, String)>,
    ) -> Option<&'static str> {
        let previous = previous?;
        if previous.0 != self.generation
            || previous.1 > self.at_ms
            || (previous.1 == self.at_ms && previous.2 == self.event)
        {
            return None;
        }
        match self.event.as_str() {
            "Stop" => Some("Finished responding"),
            "PermissionRequest" => Some("Needs your input or permission"),
            "Failed" => Some("Encountered an error"),
            _ => None,
        }
    }
}

/// The reply that ended the agent's latest turn, as its provider reported it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentReply {
    pub generation: Uuid,
    pub conversation_id: String,
    pub text: String,
    pub at_ms: u64,
}

/// The pane's launch record and its latest reply, also after the agent
/// exited (a finished automation run still shows what it said). Read on a
/// worker.
pub fn load_reply(pane: Uuid) -> Option<AgentReply> {
    let record = load(pane)?;
    let reply: AgentReply =
        serde_json::from_slice(&fs::read(directory(pane).join(REPLY)).ok()?).ok()?;
    (reply.generation == record.generation
        && record.conversation_id.as_deref() == Some(reply.conversation_id.as_str()))
    .then_some(reply)
}

/// `text` cut to at most `limit` bytes on a character boundary.
fn clip(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text[..end].trim_end())
}

/// When the person last looked at this agent, so what they've already seen
/// stays seen across restarts. The first time the app meets a session,
/// whatever it's doing counts as known: `baseline_ms` is recorded and returned.
/// Read on a worker.
pub fn activity_seen_or(pane: Uuid, baseline_ms: u64) -> u64 {
    if let Some(seen) = activity_seen(pane) {
        return seen;
    }
    mark_activity_seen(pane, baseline_ms);
    baseline_ms
}

/// When the person last looked at this agent, if ever. Read on a worker.
pub fn activity_seen(pane: Uuid) -> Option<u64> {
    fs::read_to_string(directory(pane).join(ACTIVITY_SEEN))
        .ok()
        .and_then(|text| text.trim().parse().ok())
}

/// The person looked at this agent at `at_ms`. Read on a worker.
pub fn mark_activity_seen(pane: Uuid, at_ms: u64) {
    if let Err(error) = write_atomic(
        &directory(pane),
        ACTIVITY_SEEN,
        at_ms.to_string().as_bytes(),
    ) {
        log::warn!("[agent-sessions] couldn't note {pane} as seen: {error}");
    }
}

/// The activity of an agent that stopped without reporting it (see
/// `agent_quiet`): not working, and not known to have finished.
pub const ACTIVITY_QUIET: &str = "Quiet";
const ACTIVITY_SEEN: &str = "activity-seen";

/// An active agent reported as working or asking, which may have stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsettled {
    pub pane: Uuid,
    pub terminal: String,
    pub generation: Uuid,
    pub conversation_id: String,
    pub event: String,
    pub at_ms: u64,
}

/// Every such agent. Read on a worker. Finished sessions cost one small read.
pub fn unsettled() -> Vec<Unsettled> {
    let Ok(entries) = fs::read_dir(dragent_paths::organisation_dir().join("agent-sessions")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pane = Uuid::parse_str(entry.file_name().to_str()?).ok()?;
            let bytes = fs::read(entry.path().join("activity.json")).ok()?;
            let last: AgentActivity = serde_json::from_slice(&bytes).ok()?;
            if !matches!(last.event.as_str(), "Start" | "PermissionRequest") {
                return None;
            }
            let activity = load_activity(pane)?;
            Some(Unsettled {
                pane,
                terminal: load(pane)?.terminal_id,
                generation: activity.generation,
                conversation_id: activity.conversation_id,
                event: activity.event,
                at_ms: activity.at_ms,
            })
        })
        .collect()
}

/// Record that `agent` is now `event`, unless a report came in since it was
/// read.
pub fn mark_activity(agent: &Unsettled, event: &str) -> Result<(), String> {
    let _lock = lock(agent.pane)?;
    let current = load_activity(agent.pane);
    if current.is_none_or(|current| {
        current.generation != agent.generation
            || current.event != agent.event
            || current.at_ms != agent.at_ms
    }) {
        return Ok(());
    }
    let activity = AgentActivity {
        generation: agent.generation,
        conversation_id: agent.conversation_id.clone(),
        event: event.into(),
        at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
    };
    write_atomic(
        &directory(agent.pane),
        "activity.json",
        &serde_json::to_vec(&activity).map_err(|e| e.to_string())?,
    )
}

/// Read on a worker, never from a render callback. Old launches cannot leak state.
pub fn load_activity(pane: Uuid) -> Option<AgentActivity> {
    let record = load(pane)?;
    if !record.active {
        return None;
    }
    // A surviving process may still have the old, incomplete plugin loaded.
    // Its Start alone is not reliable evidence of current activity.
    if fs::read_to_string(directory(pane).join("activity-version"))
        .ok()?
        .trim()
        != record.generation.to_string()
    {
        return None;
    }
    let activity: AgentActivity =
        serde_json::from_slice(&fs::read(directory(pane).join("activity.json")).ok()?).ok()?;
    (activity.generation == record.generation
        && record.conversation_id.as_deref() == Some(activity.conversation_id.as_str()))
    .then_some(activity)
}

/// Whether an agent's reports say it is waiting for a prompt, not working or
/// asking for permission. Without any report, only an agent that was never
/// given a prompt counts: its hooks may simply not be running.
fn between_turns(event: Option<&str>, used: bool) -> bool {
    match event {
        Some("Stop" | "Failed") => true,
        Some(_) => false,
        None => !used,
    }
}

/// Whether the pane's agent is sitting idle at its prompt, for putting it to
/// sleep. Like [`is_between_turns`], and also: an agent resumed into this
/// launch that has reported nothing since. Its hooks report the next prompt,
/// so silence means nobody has asked it anything since it came back (the
/// caller also checks that its terminal is quiet).
pub fn is_resting(pane: Uuid) -> bool {
    let Some(record) = load(pane).filter(|record| record.active) else {
        return false;
    };
    let activity = load_activity(pane);
    resting(
        activity.as_ref().map(|a| a.event.as_str()),
        record.used,
        record.resumed,
    )
}

fn resting(event: Option<&str>, used: bool, resumed: bool) -> bool {
    between_turns(event, used) || (event.is_none() && resumed)
}

/// Whether the pane's agent can be restarted without interrupting anything.
/// Read on a worker.
pub fn is_between_turns(pane: Uuid) -> bool {
    let Some(record) = load(pane).filter(|record| record.active) else {
        return false;
    };
    let activity = load_activity(pane);
    between_turns(activity.as_ref().map(|a| a.event.as_str()), record.used)
}

pub(crate) fn save(record: &AgentSession) -> Result<(), String> {
    write_atomic(
        &directory(record.pane_uuid),
        "session.json",
        &serde_json::to_vec(record).map_err(|e| e.to_string())?,
    )
}

/// Durable replace: a power loss leaves either the old or the new file.
/// Owner-only permissions (0600 on unix; elsewhere the directory's
/// inherited ACLs, which live under the user's profile): for prompts and
/// other secrets. The temp file carries a fresh uuid, so concurrent writers
/// never share one.
pub(crate) fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let tmp = dir.join(format!("{}.tmp", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp).map_err(|e| e.to_string())?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    drop(file);
    // Windows refuses to replace a file another process has open at that
    // moment (Dragent reads these often): try again briefly before failing.
    let mut attempt = 0;
    loop {
        match fs::rename(&tmp, dir.join(name)) {
            Ok(()) => break,
            Err(error) if cfg!(windows) && attempt < 20 => {
                let _ = error;
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                return Err(error.to_string());
            }
        }
    }
    #[cfg(unix)]
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub fn quote(value: &str, shell: &str) -> String {
    let shell = shell
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(shell)
        .trim_end_matches(".exe");
    if matches!(shell, "pwsh" | "powershell") {
        format!("'{}'", value.replace('\'', "''"))
    } else if shell == "fish" {
        format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

/// Windows GUI executables do not behave as foreground console commands.
/// Use the shipped console host for the monitor so PowerShell waits for it
/// and the agent inherits the original ConPTY console and I/O handles.
pub fn helper_executable() -> Result<PathBuf, String> {
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    #[cfg(windows)]
    if executable
        .file_name()
        .is_some_and(|name| name != "dragent-host.exe")
    {
        let host = executable.with_file_name("dragent-host.exe");
        if !host.is_file() {
            return Err("Missing agent session helper: dragent-host.exe".into());
        }
        return Ok(host);
    }
    Ok(executable)
}

/// Insert a helper before a direct provider invocation. Arguments remain
/// shell syntax, so heredoc/piped prompt delivery and user flags still work.
/// Unsupported executables/compound prefixes are left intact.
pub fn wrap_command(pane: Uuid, shell: &str, command: &str) -> String {
    let Ok(helper) = helper_executable() else {
        return command.to_owned();
    };
    wrap_command_with_helper(pane, shell, command, &helper)
}

pub fn wrap_command_with_helper(pane: Uuid, shell: &str, command: &str, helper: &Path) -> String {
    wrap_command_in_context(
        pane,
        shell,
        command,
        helper,
        Some(&dragent_paths::organisation_arg()),
    )
}

/// The remote launcher selects its own organisation and runtime. A local
/// organisation argument must never redirect a remote helper's storage.
pub fn wrap_remote_command(pane: Uuid, shell: &str, command: &str) -> String {
    wrap_command_in_context(pane, shell, command, Path::new("dragent"), None)
}

/// An explicit app launch can identify a pinned provider whose launcher has
/// another filename. Typed shell commands continue through ordinary detection.
pub fn wrap_remote_provider_command(
    pane: Uuid,
    shell: &str,
    command: &str,
    provider: &str,
) -> String {
    if agent_recovery::builtin(provider).is_none() {
        return command.into();
    }
    format!(
        "{} {RUN_ARG} {pane} --provider {} -- {}",
        quote("dragent", shell),
        quote(provider, shell),
        command.trim_start()
    )
}

fn wrap_command_in_context(
    pane: Uuid,
    shell: &str,
    command: &str,
    helper: &Path,
    organisation: Option<&str>,
) -> String {
    let set = variables_set(command);
    let (set, trimmed) = command.split_at(set);
    let start = if trimmed.starts_with("& ") {
        &trimmed[2..]
    } else {
        trimmed
    };
    let (executable, _) = first_word(start);
    if resolve(pane, &executable).is_none() {
        return command.to_owned();
    }
    let invoke = if matches!(
        shell
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(shell)
            .trim_end_matches(".exe"),
        "pwsh" | "powershell"
    ) {
        "& "
    } else {
        ""
    };
    format!(
        "{set}{invoke}{} {RUN_ARG} {pane}{} -- {start}",
        quote(&helper.to_string_lossy(), shell),
        organisation
            .map(|org| format!(" {}", quote(org, shell)))
            .unwrap_or_default()
    )
}

fn first_word(command: &str) -> (String, usize) {
    let mut word = String::new();
    let mut quoted = None;
    let mut escaped = false;
    for (i, c) in command.char_indices() {
        if escaped {
            word.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quoted != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(q) = quoted {
            if c == q {
                quoted = None;
            } else {
                word.push(c);
            }
        } else if matches!(c, '\'' | '"') {
            quoted = Some(c);
        } else if c.is_whitespace() {
            return (word, i);
        } else {
            word.push(c);
        }
    }
    (word, command.len())
}

/// Command resuming the recorded conversation with its original launch
/// options. `None` without an exact id, a resumable launch, or when `cwd`
/// is not the directory the conversation belongs to.
pub fn resume_command(record: &AgentSession, cwd: &Path, shell: &str) -> Option<String> {
    if !record.active || record.cwd != cwd.canonicalize().ok()? {
        return None;
    }
    let recovery = record.recovery()?;
    let id = record
        .conversation_id
        .as_deref()
        .filter(|id| recovery.valid_id(id))?;
    let argv = recovery.resume_argv(&record.executable, record.resume_options.as_ref()?, id);
    Some(shell_command(&argv, shell))
}

/// Command starting a new conversation with the recorded launch options,
/// for an explicit "Start New Session".
pub fn fresh_command(record: &AgentSession, shell: &str) -> Option<String> {
    let mut argv = vec![record.executable.clone()];
    argv.extend(record.resume_options.clone()?);
    Some(shell_command(&argv, shell))
}

fn shell_command(argv: &[String], shell: &str) -> String {
    argv.iter()
        .enumerate()
        .map(|(i, a)| {
            if i == 0
                && a.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                a.clone()
            } else {
                quote(a, shell)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Command starting the pane's agent again after its unused conversation
/// could not be resumed. A conversation id Dragent chose is reused, so the
/// pane keeps the same identity.
pub fn start_over_command(record: &AgentSession, shell: &str) -> Option<String> {
    let recovery = record.recovery()?;
    let mut argv = vec![record.executable.clone()];
    argv.extend(record.resume_options.clone()?);
    if let (SessionIdStrategy::Preassigned { .. }, Some(id)) = (
        &recovery.strategy,
        record
            .conversation_id
            .as_deref()
            .filter(|id| recovery.valid_id(id)),
    ) {
        argv.extend(recovery.new_conversation_args(id));
    }
    Some(shell_command(&argv, shell))
}

/// The agent session running in host terminal `terminal_id`, if any.
pub fn pane_for_terminal(terminal_id: &str) -> Option<Uuid> {
    let text = fs::read_to_string(terminal_index(terminal_id)?).ok()?;
    Uuid::parse_str(text.trim()).ok()
}

fn terminal_index(terminal_id: &str) -> Option<PathBuf> {
    let safe = !terminal_id.is_empty()
        && terminal_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    safe.then(|| {
        dragent_paths::organisation_dir()
            .join("agent-sessions")
            .join("terminals")
            .join(terminal_id)
    })
}

/// Map a host terminal to the pane whose agent runs in it.
pub(crate) fn index_terminal(terminal_id: &str, pane: Uuid) -> Result<(), String> {
    let path = terminal_index(terminal_id).ok_or("invalid terminal id")?;
    let dir = path.parent().ok_or("invalid terminal index")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    write_atomic(dir, terminal_id, pane.to_string().as_bytes())
}

/// The user submitted a line to a host terminal. The agent running there
/// has now received a prompt, whatever the agent is.
pub fn note_submitted_input(terminal_id: &str) {
    let Some(pane) = terminal_index(terminal_id)
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| Uuid::parse_str(text.trim()).ok())
    else {
        return;
    };
    let unused = |r: &AgentSession| !r.used && r.active && r.terminal_id == terminal_id;
    if !load(pane).is_some_and(|r| unused(&r)) {
        return;
    }
    let Ok(_lock) = lock(pane) else {
        return;
    };
    if let Some(mut record) = load(pane).filter(unused) {
        record.used = true;
        let _ = save(&record);
    }
}

/// Whether an agent executable has a resumable identity mechanism.
pub fn supports_resume(pane: Uuid, executable: &str) -> bool {
    resolve(pane, executable).is_some()
}

/// Transport recovery is deliberately separate from visual restoration. The
/// GUI only applies this result to the original pane; it never activates it.
pub struct RestoreTerminal<'a> {
    pub pane_uuid: Uuid,
    pub workspace_id: &'a str,
    pub home_id: &'a str,
    pub terminal_id: &'a str,
    pub root: &'a str,
    pub cwd: &'a str,
    pub shell: Option<&'a str>,
    pub allow_new_shell: bool,
    /// Monitors a resumed agent. A development build can lack it: terminals
    /// still restore, and an agent resumes unmonitored as [`wrap_command`] does.
    pub helper: Option<&'a Path>,
    /// Extra variables for a recreated session's environment (the
    /// tab's creation env, e.g. `DRAGENT_*`): applied only when
    /// restore actually spawns a new process, never to a surviving
    /// session being reattached.
    pub env: Option<std::collections::BTreeMap<String, String>>,
}

/// Transport chosen for a restored pane. An empty `terminal_id` means no
/// process may be bound: the pane stays explicitly unavailable.
#[derive(Debug, Clone)]
pub struct Restored {
    pub home_id: String,
    pub terminal_id: String,
    /// A new process was started to resume the recorded conversation
    /// (machine reboot), rather than reattaching a surviving one.
    pub resumed: bool,
    /// The pane's agent was put to sleep: nothing was started, and the pane
    /// wakes it when it is opened. `terminal_id` is empty.
    pub asleep: bool,
}

impl Restored {
    fn attached(home_id: String, terminal_id: String) -> Self {
        Self {
            home_id,
            terminal_id,
            resumed: false,
            asleep: false,
        }
    }
}

pub fn restore_terminal(
    client: &crate::HostClient,
    request: RestoreTerminal<'_>,
) -> Result<Restored, String> {
    let _recovery_lock = lock(request.pane_uuid)?;
    let mut record = load(request.pane_uuid);
    // A failed list is a transport failure, never proof that a process died.
    let sessions = client.list_terminals(request.workspace_id)?;
    if let Some(failed) = record.as_ref().filter(|r| {
        !request.allow_new_shell
            && r.resume_failed()
            && r.workspace_id == request.workspace_id
            && Path::new(request.cwd)
                .canonicalize()
                .is_ok_and(|cwd| r.cwd == cwd)
    }) {
        // An agent pane must report a failed exact-ID resume even though
        // its parent shell survived. Ordinary terminals may keep using that
        // shell, so apply this before reattachment only for agent panes.
        let _ = client.close_terminal(request.workspace_id, &failed.terminal_id);
        return Ok(Restored::attached(request.home_id.into(), String::new()));
    }
    if let Some(session) = sessions.iter().find(|session| {
        session.id == request.terminal_id && matches!(session.state, crate::TerminalState::Running)
    }) {
        return Ok(Restored::attached(
            session.worktree_id.clone(),
            session.id.clone(),
        ));
    }
    if let Some(record) = record.as_ref().filter(|r| {
        r.active
            && r.workspace_id == request.workspace_id
            && r.cwd
                == PathBuf::from(request.cwd)
                    .canonicalize()
                    .unwrap_or_default()
    }) {
        if let Some(session) = sessions.iter().find(|session| {
            session.id == record.terminal_id
                && matches!(session.state, crate::TerminalState::Running)
        }) {
            return Ok(Restored::attached(
                session.worktree_id.clone(),
                session.id.clone(),
            ));
        }
    }
    // A sleeping agent stays asleep across restarts: its pane wakes it when
    // it is opened, not every launch (which would undo the memory it saved).
    if !request.allow_new_shell && is_asleep(request.pane_uuid) {
        return Ok(Restored {
            home_id: request.home_id.into(),
            terminal_id: String::new(),
            resumed: false,
            asleep: true,
        });
    }
    let shell_name = request.shell.unwrap_or("sh");
    if let Some(record) = record.as_mut() {
        // A restored agent pane represents the conversation even if its
        // previous process exited. Reopening that pane should resume it.
        if !request.allow_new_shell {
            record.active = true;
        }
        if let Some(command) = resume_command(record, Path::new(request.cwd), shell_name) {
            let home =
                client.ensure_terminal_home(request.workspace_id, request.root, request.cwd)?;
            let tracked = match request.helper {
                Some(helper) => {
                    wrap_command_with_helper(request.pane_uuid, shell_name, &command, helper)
                }
                None => {
                    log::warn!(
                        "resuming {} without the session helper pane={}",
                        record.provider,
                        request.pane_uuid
                    );
                    command
                }
            };
            let session = client.create_terminal_with_env(
                request.workspace_id,
                &home.id,
                Some(&tracked),
                Some(request.cwd),
                80,
                24,
                request.shell,
                request.env.clone(),
            )?;
            if let Err(error) = bind_transport(record, request.workspace_id, &session.id) {
                let _ = client.close_terminal(request.workspace_id, &session.id);
                return Err(error);
            }
            log::info!(
                "resuming persisted {} conversation pane={}",
                record.provider,
                request.pane_uuid
            );
            #[cfg(not(target_family = "wasm"))]
            if let Some(conversation) = record.conversation_id.as_deref() {
                announce_resume_with(
                    client,
                    &request.pane_uuid.to_string(),
                    Some(&session.id),
                    &record.provider,
                    conversation,
                );
            }
            return Ok(Restored {
                home_id: home.id,
                terminal_id: session.id,
                resumed: true,
                asleep: false,
            });
        }
    }
    // An inactive agent record belongs to a command that already finished;
    // it must not strand an otherwise ordinary terminal pane after reboot.
    if request.allow_new_shell && record.as_ref().is_none_or(|record| !record.active) {
        let home = client.ensure_terminal_home(request.workspace_id, request.root, request.cwd)?;
        let session = client.create_terminal_with_env(
            request.workspace_id,
            &home.id,
            None,
            Some(request.cwd),
            80,
            24,
            request.shell,
            request.env.clone(),
        )?;
        return Ok(Restored::attached(home.id, session.id));
    }
    Ok(Restored::attached(request.home_id.into(), String::new()))
}

/// Dragent resumed `conversation` of agent `provider` in `pane`: tell the
/// host, so a team seat the conversation holds moves there at once (the
/// lead's news then goes to its new terminal). Best effort.
#[cfg(not(target_family = "wasm"))]
pub fn announce_resume(pane: &str, terminal: Option<&str>, provider: &str, conversation: &str) {
    match crate::HostClient::connect_existing() {
        Ok(client) => announce_resume_with(&client, pane, terminal, provider, conversation),
        Err(error) => log::debug!("[team] no host to announce a resume to: {error}"),
    }
}

#[cfg(not(target_family = "wasm"))]
fn announce_resume_with(
    client: &crate::HostClient,
    pane: &str,
    terminal: Option<&str>,
    provider: &str,
    conversation: &str,
) {
    let Ok(agent) = crate::team_command_support::agent_key(provider) else {
        return;
    };
    if conversation.is_empty() {
        return;
    }
    let request = crate::team::TeamRequest::Reseat {
        pane: pane.to_string(),
        terminal: terminal.map(str::to_owned),
        identity: crate::team::SessionIdentity {
            conversation: conversation.to_string(),
            agent,
        },
        at_ms: Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0),
        ),
    };
    if let Err(error) = client.team(request) {
        log::warn!("[team] couldn't announce the resume in {pane}: {error}");
    }
}

/// Persist a new transport identity before returning it to the GUI. Called
/// under the pane lock, so a second restoring window adopts this same PTY.
pub fn bind_transport(
    record: &mut AgentSession,
    workspace: &str,
    terminal: &str,
) -> Result<(), String> {
    record.workspace_id = workspace.to_owned();
    record.terminal_id = terminal.to_owned();
    save(record)
}

fn read_hook_event() -> Result<HookEvent, String> {
    let mut data = String::new();
    // Stop reports carry the whole last reply.
    std::io::stdin()
        .take(4 * 1024 * 1024)
        .read_to_string(&mut data)
        .map_err(|e| e.to_string())?;
    HookEvent::parse(&data)
}

/// Keep a hook's failure for diagnosis, in the organisation's logs (never
/// shown to the agent). Best effort, kept small.
pub(crate) fn note_hook_failure(pane: &Uuid, error: &str) {
    let dir = dragent_paths::organisation_dir().join("logs");
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("agent-hooks.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{at} pane={pane} {error}");
    }
}

pub(crate) fn hook(pane: Uuid, generation: Uuid) -> Result<(), String> {
    crate::agent_told::report(pane, generation, &read_hook_event()?, false)
}

/// A user-level hook: the pane is the nearest registered launch monitor
/// above this process. Silent when there is none (agent started elsewhere).
pub(crate) fn ancestry_hook() -> Result<(), String> {
    let event = read_hook_event()?;
    let Some(monitor) = agent_user_hooks::process_table()
        .and_then(|table| agent_user_hooks::owning_monitor(&table, std::process::id()))
    else {
        return Ok(());
    };
    // Hook environments may be cleared: the monitor names its organisation.
    dragent_paths::select_organisation(&monitor.organisation_id);
    crate::agent_told::report(monitor.pane, monitor.generation, &event, true)
}

fn activity_event(event: &HookEvent) -> Option<&'static str> {
    if event.subagent {
        return None;
    }
    match event.event.as_str() {
        "UserPromptSubmit" | "Start" | "PreToolUse" | "PostToolUse" => Some("Start"),
        "Stop" | "SessionIdle" | "SessionEnd" | "Interrupt" => Some("Stop"),
        "PermissionRequest" => Some("PermissionRequest"),
        "Failed" | "StopFailure" => Some("Failed"),
        _ => None,
    }
}

pub(crate) fn apply_hook(
    pane: Uuid,
    generation: Uuid,
    event: &HookEvent,
    by_ancestry: bool,
) -> Result<(), String> {
    if event.subagent {
        return Ok(());
    }
    let _lock = lock(pane)?;
    let Some(mut record) = load(pane).filter(|r| r.generation == generation && r.active) else {
        return Ok(());
    };
    let recovery = record.recovery();
    if by_ancestry
        && !matches!(
            recovery.as_ref().map(|r| &r.strategy),
            Some(SessionIdStrategy::Hook {
                hook: HookKind::UserConfig { .. }
            })
        )
    {
        // A user-level hook of some other agent run inside this pane.
        return Ok(());
    }
    if !recovery.is_some_and(|r| r.valid_id(&event.session_id)) {
        return Err("invalid provider session id".into());
    }
    // Activity hooks from nested sessions must not replace the parent binding.
    let activity = activity_event(event);
    if activity.is_some()
        && event.event != "UserPromptSubmit"
        && record
            .conversation_id
            .as_deref()
            .is_some_and(|id| id != event.session_id)
    {
        return Ok(());
    }
    if record.apply_hook(event, by_ancestry) {
        save(&record)?;
    }
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    match (activity, &event.last_message) {
        (Some("Stop"), Some(text)) => {
            let reply = AgentReply {
                generation,
                conversation_id: event.session_id.clone(),
                text: clip(text, REPLY_LIMIT),
                at_ms: now_ms,
            };
            write_atomic(
                &directory(pane),
                REPLY,
                &serde_json::to_vec(&reply).map_err(|e| e.to_string())?,
            )?;
        }
        // A new turn: the last reply no longer answers it.
        (Some("Start"), _) => {
            let _ = fs::remove_file(directory(pane).join(REPLY));
        }
        _ => {}
    }
    if let Some(event_name) = activity {
        step::keep(&directory(pane), generation, event);
        if load_activity(pane).is_some_and(|last| last.event == event_name) {
            return Ok(());
        }
        let activity = AgentActivity {
            generation,
            conversation_id: event.session_id.clone(),
            event: event_name.into(),
            at_ms: now_ms,
        };
        write_atomic(
            &directory(pane),
            "activity.json",
            &serde_json::to_vec(&activity).map_err(|e| e.to_string())?,
        )?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) use crate::agent_capture::{
    claude_dragent_tools, codex_capture_config, codex_dragent_args, codex_probe_args,
    config_rejection_in, strip_injected,
};
pub(crate) use crate::agent_launch::program;
pub use crate::agent_launch::run_if_requested;
#[cfg(test)]
pub(crate) use crate::agent_launch::{npm_shim_target, resolve_program};

#[cfg(test)]
mod tests;
