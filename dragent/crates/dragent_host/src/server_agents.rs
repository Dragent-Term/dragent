//! Agent/run helpers for the host service (split from `server`).

use super::transport::{Listener, Stream};
use std::collections::HashMap;

use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::RngCore;

use super::discovery;
use super::protocol::*;
use super::server::{broadcast, now_ms, Shared};

/// Live home scoped to one workspace (ownership gate): unknown ids and
/// foreign-workspace ids both report "unknown worktree", never existence.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn owned_home(
    shared: &Shared,
    workspace_id: &str,
    worktree_id: &str,
) -> Result<super::protocol::WorktreeHome, String> {
    let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
    match worktrees.as_ref() {
        Some(manager) => match manager.get(worktree_id) {
            Some(home) if home.workspace_id == workspace_id => Ok(home),
            _ => Err(format!("unknown worktree {worktree_id}")),
        },
        None => Err("worktree authority unavailable".to_string()),
    }
}

/// Drop a deleted checkout's code index, on a detached thread: a down index
/// service must never fail workspace operations. Nothing here adds a checkout
/// to the index; embedding starts when something first searches it.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn forget_index(root: std::path::PathBuf) {
    std::thread::Builder::new()
        .name("dragent-index-hook".to_string())
        .spawn(move || dragent_index::get_manager().remove_index(&root))
        .ok();
}

/// Forward one unary RPC to the supervised PTY daemon (ensuring it is up
/// first). Daemon transport errors surface as-is; shape mismatches are the
/// caller's to report.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn daemon_call(
    shared: &Shared,
    request: DaemonRequest,
) -> Result<DaemonResponse, String> {
    let conn = shared
        .pty
        .ensure()
        .map_err(|e| format!("pty daemon unavailable: {e}"))?;
    match conn.rpc(request.clone()) {
        Err(error) if error == super::protocol::PTY_UPDATE_RETRY => {
            // The predecessor explicitly rejected this request before running
            // it. Retrying here cannot duplicate input or terminal creation.
            shared.pty.ensure()?.rpc(request)
        }
        result => result,
    }
}

/// Agents' sessions as the team courier sees them: their records and hook
/// reports, the PTY daemon for their terminals.
#[cfg(not(target_family = "wasm"))]
pub(crate) struct TeamSessions {
    pub(crate) shared: Arc<Shared>,
}

#[cfg(not(target_family = "wasm"))]
impl super::team_courier::Sessions for TeamSessions {
    fn session(&self, pane: &str) -> Option<super::team_courier::SessionView> {
        if let Some(chat) = super::chat_seat::find(pane) {
            return Some(super::chat_seat::view(&chat));
        }
        let pane = uuid::Uuid::parse_str(pane).ok()?;
        let record = super::agent_sessions::load(pane)?;
        let terminal = daemon_call(
            &self.shared,
            DaemonRequest::GetTerminal {
                session_id: record.terminal_id.clone(),
            },
        );
        let (reachable, exited) = match terminal {
            Ok(DaemonResponse::TerminalSnapshot(session)) => (
                matches!(session.state, super::protocol::TerminalState::Running),
                matches!(session.state, super::protocol::TerminalState::Exited { .. }),
            ),
            _ => (false, false),
        };
        let typed = super::team_courier::last_input(&record.terminal_id);
        Some(super::team_courier::SessionView {
            workspace_id: record.workspace_id.clone(),
            terminal_id: record.terminal_id.clone(),
            active: record.active && !exited,
            reachable,
            lost: false,
            activity: super::agent_sessions::load_activity(pane)
                .map(|activity| (activity.event, activity.at_ms)),
            last_input_ms: typed.map(|(at, _)| at),
            input_sent: typed.is_some_and(|(_, sent)| sent),
            asleep: super::agent_sessions::is_asleep(pane),
            held: super::agent_sessions::is_waiting(pane)
                || self.shared.paused_agents.is_paused(&record.terminal_id),
            paused_holding: self.shared.paused_agents.held_by(&record.terminal_id),
            output_quiet_ms: None,
        })
    }

    fn pane_of_terminal(&self, terminal: &str) -> Option<String> {
        if let Some(chat) = super::chat_seat::find(terminal) {
            return Some(chat.id.to_string());
        }
        super::agent_sessions::pane_for_terminal(terminal).map(|pane| pane.to_string())
    }

    fn identity(&self, pane: &str) -> Option<super::team::SessionIdentity> {
        super::team::session_identity(Some(pane), None)
    }

    fn output_total(&self, terminal: &str) -> Option<u64> {
        <Self as super::agent_quiet::Terminals>::output_total(self, terminal)
    }

    fn wake(&self, pane: &str, reason: &str) {
        let Ok(pane) = uuid::Uuid::parse_str(pane) else {
            return;
        };
        if let Err(error) = super::agent_sessions::request_wake(pane, reason) {
            log::warn!("[team] couldn't ask for {pane} to wake: {error}");
        }
    }

    /// A paste, then Enter in a write of its own once it landed (sent
    /// together, some agents keep the text in their input box).
    fn type_text(
        &self,
        session: &super::team_courier::SessionView,
        text: &str,
    ) -> Result<(), String> {
        if let Some(chat) = super::chat_seat::of_view(session) {
            let message = super::chat_seat::message(chat, text);
            return self.shared.chats.call(&message).map(|_| ());
        }
        let text: String = text
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\n' || *ch == '\t')
            .collect();
        let mut paste = b"\x1b[200~".to_vec();
        paste.extend_from_slice(text.as_bytes());
        paste.extend_from_slice(b"\x1b[201~");
        for data in [paste, b"\r".to_vec()] {
            match daemon_call(
                &self.shared,
                DaemonRequest::SendTerminalInput {
                    session_id: session.terminal_id.clone(),
                    data,
                },
            )? {
                DaemonResponse::Ack => {}
                other => return Err(format!("unexpected response: {other:?}")),
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Ok(())
    }
}

#[cfg(not(target_family = "wasm"))]
impl super::agent_quiet::Terminals for TeamSessions {
    fn output_total(&self, terminal: &str) -> Option<u64> {
        // Asking for no bytes still says how many there have been.
        match daemon_call(
            &self.shared,
            DaemonRequest::ReadTerminalSince {
                session_id: terminal.to_string(),
                offset: u64::MAX,
                max_bytes: 0,
            },
        ) {
            Ok(DaemonResponse::TerminalData {
                total_bytes,
                exit_code: None,
                ..
            }) => Some(total_bytes),
            _ => None,
        }
    }

    fn last_interrupt_ms(&self, terminal: &str) -> Option<i64> {
        super::agent_quiet::last_interrupt_ms(terminal)
    }
}

/// Daemon GetTerminal plus the host workspace gate (unknown ids and
/// foreign-workspace ids both report "unknown terminal", never existence).
#[cfg(not(target_family = "wasm"))]
pub(crate) fn daemon_session(
    shared: &Shared,
    workspace_id: &str,
    session_id: &str,
) -> Result<super::protocol::TerminalSession, String> {
    match daemon_call(
        shared,
        DaemonRequest::GetTerminal {
            session_id: session_id.to_string(),
        },
    ) {
        Ok(DaemonResponse::TerminalSnapshot(session)) if session.workspace_id == workspace_id => {
            Ok(session)
        }
        Ok(_) => Err(format!("unknown terminal {session_id}")),
        Err(error) => Err(error),
    }
}

/// Fill a run record with live terminal state + screen output (the
/// GetTerminal pattern: liveness resolves through the PTY daemon, never from
/// the agents record). `None` when the terminal is gone.
///
/// A run whose agent waits for memory, or is paused, says so.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn agent_snapshot(
    shared: &Shared,
    base: &super::protocol::AgentRun,
) -> Option<super::protocol::AgentRun> {
    let session = match daemon_call(
        shared,
        DaemonRequest::GetTerminal {
            session_id: base.id.clone(),
        },
    ) {
        Ok(DaemonResponse::TerminalSnapshot(session)) => session,
        _ => return None,
    };
    if session.workspace_id != base.workspace_id {
        return None;
    }
    let state = match session.state {
        super::protocol::TerminalState::Running => {
            if shared.paused_agents.is_paused(&base.id) {
                super::protocol::AgentRunState::Paused
            } else if waiting_starts(shared)
                .iter()
                .any(|start| start.terminal_id == base.id)
            {
                super::protocol::AgentRunState::Waiting
            } else {
                super::protocol::AgentRunState::Running
            }
        }
        super::protocol::TerminalState::Exited { code } => {
            super::protocol::AgentRunState::Exited { code }
        }
    };
    let output = match daemon_call(
        shared,
        DaemonRequest::ReadTerminal {
            session_id: base.id.clone(),
            max_lines: None,
        },
    ) {
        Ok(DaemonResponse::TerminalOutput { text, .. }) => text,
        _ => String::new(),
    };
    let memory_bytes = shared
        .agent_memory
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|agent| agent.terminal_id == base.id)
        .map(|agent| agent.bytes);
    Some(super::protocol::AgentRun {
        state,
        output,
        memory_bytes,
        ..base.clone()
    })
}

/// The agents that wait to start, first in line first.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn waiting_starts(shared: &Shared) -> Vec<super::protocol::WaitingStart> {
    shared
        .start_gate
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .waiting(std::time::Instant::now())
}

/// Whether `ask`'s agent may start now.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn answer_start(
    shared: &Shared,
    ask: super::protocol::StartAsk,
) -> super::protocol::StartAnswer {
    let org_dir = super::pty_supervisor::org_dir();
    // Read before the line is locked: counting agents looks at processes.
    let capped = super::resources::ResourceLimits::load(&org_dir)
        .max_agents()
        .is_some();
    let held = super::resources::held_now(&org_dir);
    shared
        .start_gate
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .ask(ask, held, capped, std::time::Instant::now())
}

/// `launch`, held in its terminal until memory allows it when new agents
/// wait at the moment. Its run exists either way.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn launch_in_turn(shared: &Shared, label: &str, launch: String) -> String {
    let held = super::resources::held_now(&super::pty_supervisor::org_dir());
    let waits = shared
        .start_gate
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .would_wait(held.as_ref(), std::time::Instant::now());
    if !waits {
        return launch;
    }
    let Ok(helper) = super::agent_sessions::helper_executable() else {
        return launch;
    };
    super::agents::hold_launch(&helper, label, &launch)
}

/// Measure the running agents and pause those over their limit that are
/// resting at their prompt; one in the middle of a turn is left to finish.
/// The app shows what is paused, with Resume and Stop.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn watch_agent_memory(shared: &Shared) {
    let org_dir = super::pty_supervisor::org_dir();
    shared.paused_agents.forget_ended();
    let agents = super::agent_memory::measure(&org_dir.join("agent-sessions"));
    let limits = super::resources::ResourceLimits::load(&org_dir);
    let pressure = super::agent_sleep::gate_pressure();
    let total = super::agent_sleep::memory().total;
    for agent in &agents {
        let allowed = shared.paused_agents.allowed(agent);
        let over = super::resources::should_pause(agent.bytes, &limits, allowed, total, pressure);
        // Only looked up for one over its limit: it reads the agent's record.
        if !super::resources::may_pause(
            over,
            super::agent_sessions::is_waiting(agent.pane),
            over && super::agent_sessions::is_resting(agent.pane),
        ) {
            continue;
        }
        if let Err(error) = shared.paused_agents.pause(agent) {
            log::warn!("[agents] couldn't pause {}: {error}", agent.terminal_id);
        } else {
            log::warn!(
                "[agents] paused {} ({}) holding {} MB",
                agent.terminal_id,
                agent.label,
                agent.bytes >> 20
            );
        }
    }
    *shared
        .agent_memory
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = agents;
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn agent_resources(shared: &Shared) -> super::protocol::AgentResources {
    use super::protocol::AgentMemoryUse;
    let waiting = waiting_starts(shared);
    // A waiting agent's terminal is open, but its agent isn't running yet.
    let waits: std::collections::HashSet<_> = waiting
        .iter()
        .map(|start| start.terminal_id.clone())
        .collect();
    super::protocol::AgentResources {
        waiting,
        paused: shared
            .paused_agents
            .list()
            .into_iter()
            .map(|agent| AgentMemoryUse {
                pane: agent.pane.to_string(),
                terminal_id: agent.terminal_id,
                label: agent.label,
                bytes: agent.bytes,
            })
            .collect(),
        running: shared
            .agent_memory
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|agent| !waits.contains(&agent.terminal_id))
            .map(|agent| AgentMemoryUse {
                pane: agent.pane.to_string(),
                terminal_id: agent.terminal_id.clone(),
                label: agent.label.clone(),
                bytes: agent.bytes,
            })
            .collect(),
    }
}

/// Phase 6.3 launch: resolve home → config → overrides → stage → context →
/// assemble → launch through the SAME [`TerminalRegistry::create`] path
/// `CreateTerminal` uses (no duplicated spawn) → attach → record.
///
/// Never refused for how many agents run: while memory is critically low
/// the run's terminal opens and its agent starts there in its turn.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn run_agent_inner(
    shared: &Shared,
    home: &super::protocol::WorktreeHome,
    agent_ref: &str,
    prompt: &str,
    dispatch: &super::protocol::AgentDispatch,
) -> Result<super::protocol::AgentRun, String> {
    use super::agents as phases;
    let config = {
        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
        match agents.as_ref() {
            Some(registry) => registry
                .resolve(agent_ref)
                .ok_or_else(|| format!("unknown agent {agent_ref}"))?,
            None => return Err("agent authority unavailable".to_string()),
        }
    };
    let mut effective = phases::apply_overrides(&config, &dispatch.overrides);
    // The copy of the agent chosen for this machine (Settings → Machines).
    if let Some(words) = super::host_tools::launch_words(&effective.command) {
        effective.args = words[1..].iter().cloned().chain(effective.args).collect();
        effective.command = words[0].clone();
    }
    let home_dir = std::path::Path::new(&home.path);
    let staged =
        phases::stage_attachments(home_dir, &dispatch.attachments).map_err(|e| format!("{e:#}"))?;
    let budget = phases::clamp_context_chars(dispatch.context_chars);
    let context = phases::read_context(home_dir, &dispatch.context_from, budget);
    let final_prompt = phases::assemble_prompt(&context, &staged, prompt);
    let shell = launch_in_turn(
        shared,
        &effective.label,
        phases::build_launch(&effective, &final_prompt),
    );
    // SAME path CreateTerminal uses: interactive shell in the home with the
    // launch line as the initial command (argv payload or stdin heredoc both
    // ride inside `shell`), via the supervised PTY daemon.
    let created = daemon_call(
        shared,
        DaemonRequest::CreateTerminal {
            home: home.clone(),
            workspace_id: home.workspace_id.clone(),
            command: Some(shell),
            shell: None,
            cwd: None,
            cols: 0,
            rows: 0,
            env: None,
        },
    );
    match created {
        Ok(DaemonResponse::TerminalOpened { session }) => {
            let attached = {
                let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
                match worktrees.as_ref() {
                    Some(manager) => manager.attach_session(&home.id, &session.id),
                    None => Err(anyhow::anyhow!("worktree authority unavailable")),
                }
            };
            match attached {
                Ok(_) => {
                    let meta = phases::RunMeta {
                        agent: effective.id.clone(),
                        label: effective.label.clone(),
                        workspace_id: home.workspace_id.clone(),
                        started_at: now_ms(),
                        instance_id: dispatch.instance_id.clone(),
                        lease_id: dispatch.lease_id.clone(),
                    };
                    let base = {
                        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
                        match agents.as_ref() {
                            Some(registry) => registry.record_run(&session, meta),
                            None => {
                                return Err("agent authority unavailable".to_string());
                            }
                        }
                    };
                    Ok(agent_snapshot(shared, &base).unwrap_or(base))
                }
                Err(error) => {
                    // Attach failed: dispose the orphaned PTY (mirrors
                    // CreateTerminal).
                    shared.pty.close_session(&session.id);
                    Err(format!("{error:#}"))
                }
            }
        }
        Ok(other) => Err(format!("unexpected response: {other:?}")),
        Err(error) => Err(error),
    }
}

/// Run one git command for a client (all of the app's git goes through the
/// host). Stdin is fed from a separate thread so a large patch can't
/// deadlock against git's own output.
pub(crate) fn run_git_process(
    root: &str,
    args: &[String],
    stdin: &[u8],
    env: &[(String, String)],
    env_remove: &[String],
) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    let mut command = crate::git_command();
    command
        .args(args)
        .current_dir(root)
        .stdin(if stdin.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in env {
        command.env(key, value);
    }
    for key in env_remove {
        command.env_remove(key);
    }
    // No console window flashing up for each git call on Windows.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let writer = child.stdin.take().map(|mut pipe| {
        let input = stdin.to_vec();
        std::thread::spawn(move || {
            let _ = std::io::Write::write_all(&mut pipe, &input);
        })
    });
    let output = child.wait_with_output();
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    output
}

/// Relay one daemon output stream to a client until either side ends.
///
/// Backpressure passes straight through: while the client is slow this
/// thread blocks writing to it and stops reading the daemon, so the daemon's
/// queue for this subscriber grows and it pauses the PTY. The write timeout
/// sits just above the daemon's stuck-subscriber limit so that limit, not
/// this relay, decides when a slow client is dropped.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn relay_terminal_stream(client: &Stream, daemon: &Stream) {
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(Some(
        crate::fanout::STUCK_SUBSCRIBER_TIMEOUT + Duration::from_secs(5),
    ));
    loop {
        let env: DaemonResponseEnvelope = match super::protocol::read_message(&mut &*daemon) {
            Ok(env) => env,
            Err(error) => {
                log::info!("terminal relay: daemon stream ended: {error}");
                break;
            }
        };
        let (result, last) = match env.result {
            Ok(DaemonResponse::TerminalData {
                data,
                base_offset,
                total_bytes,
                exit_code,
                ..
            }) => (
                Ok(Response::TerminalData {
                    data,
                    base: base_offset,
                    total: total_bytes,
                    exit_code,
                }),
                exit_code.is_some(),
            ),
            Ok(DaemonResponse::TerminalOperations { frame }) => {
                (Ok(Response::TerminalOperations { frame }), false)
            }
            Ok(other) => (Err(format!("unexpected daemon response: {other:?}")), true),
            Err(error) => (Err(error), true),
        };
        let envelope = ResponseEnvelope {
            version: PROTOCOL_VERSION,
            result,
        };
        let mut out = client;
        if let Err(error) = super::protocol::write_message(&mut out, &envelope) {
            log::info!("terminal relay: client write failed: {error}");
            break;
        }
        if last {
            break;
        }
    }
    // Dropping the daemon connection ends the subscription there.
    daemon.shutdown();
}

/// One headless scheduler pass over every managed workspace. Pure
/// evaluations; broadcasts fire only on decision change.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn drive_all_workspaces(shared: &Shared) {
    let snapshots: Vec<(String, dragent_workspace_model::WorkspaceState)> = {
        let workspaces = shared.workspaces.lock().unwrap_or_else(|p| p.into_inner());
        match workspaces.as_ref() {
            Some(registry) => registry.snapshots(),
            None => return,
        }
    };
    for (id, projection) in crate::scheduler::drive_once(&shared.scheduler, &snapshots) {
        broadcast(
            shared,
            &Event::SchedulerEvaluated {
                workspace_id: id,
                ready_tasks: projection.ready_task_ids.len(),
                launchable_tasks: projection.launchable_task_ids.len(),
                work_complete: projection.work_complete,
            },
        );
    }
    enforce_lease_expiry(shared, &snapshots);
}

/// Close runs whose execution lease is spent. Only runs carrying a
/// lease id are ever touched (unmanaged runs are invisible here); a
/// lease that cannot be parsed or resolved in canonical state is left
/// alone — absence of evidence is not evidence of expiry, and the
/// capacity gate already bounds the unmanaged.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn enforce_lease_expiry(
    shared: &Shared,
    snapshots: &[(String, dragent_workspace_model::WorkspaceState)],
) {
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let tracked: Vec<(String, String, Option<String>)> = {
        let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
        match agents.as_ref() {
            Some(registry) => registry
                .all_tracked_runs()
                .into_iter()
                .map(|(workspace_id, session_id)| {
                    let lease_id = registry
                        .run_meta(&session_id)
                        .and_then(|meta| meta.lease_id.clone());
                    (workspace_id, session_id, lease_id)
                })
                .collect(),
            None => return,
        }
    };
    let by_workspace: std::collections::HashMap<&str, &dragent_workspace_model::WorkspaceState> =
        snapshots
            .iter()
            .map(|(id, state)| (id.as_str(), state))
            .collect();
    for (workspace_id, session_id, lease_id) in tracked {
        let Some(lease_id) = lease_id else {
            continue;
        };
        let Ok(lease_uuid) = lease_id.parse::<uuid::Uuid>() else {
            continue;
        };
        let lease_id = dragent_workspace_model::ExecutionLeaseId(lease_uuid);
        let spent = match by_workspace.get(workspace_id.as_str()) {
            Some(state) => match state.execution_lease(lease_id) {
                Some(lease) => crate::scheduler::lease_is_spent(lease, now),
                // Workspace exists but the lease is gone (revoked/
                // never committed): the run has no authority.
                None => true,
            },
            // Workspace itself gone: nothing to judge by — leave it.
            None => false,
        };
        if spent {
            log::info!("lease {lease_id:?} spent — closing run {session_id}");
            shared.pty.close_session(&session_id);
            let agents = shared.agents.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(registry) = agents.as_ref() {
                registry.drop_run(&session_id);
            }
        }
    }
}
