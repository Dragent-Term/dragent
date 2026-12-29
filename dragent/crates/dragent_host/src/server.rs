//! Persistent host runtime (Phase 1: foundation only).
//!
//! Owns no agents/workspaces/PTYs yet. Serves identity, a shaped runtime
//! snapshot, heartbeats, and an event stream — enough to prove UI-independent
//! lifetime, discovery, and reconnect.

use super::transport::{Listener, Stream};
use std::collections::HashMap;

/// Host socket file, next to the endpoint file.
pub const HOST_SOCKET_FILENAME: &str = "host.sock";
use std::sync::{
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rand::RngCore;

use super::discovery;
use super::protocol::*;

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn generate_host_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) struct Shared {
    pub(crate) token: String,
    pub(crate) info: HostInfo,
    pub(crate) shutdown: Arc<AtomicBool>,
    pub(crate) preserve_pty_on_exit: AtomicBool,
    /// client_id -> last-seen unix_ms. Informational in Phase 1 (the host
    /// deliberately does NOT exit when clients go away — persistence without
    /// UI is the point).
    pub(crate) clients: Mutex<HashMap<String, u64>>,
    /// Authenticated connections being served right now (event streams,
    /// relayed terminal streams and in-flight requests alike).
    pub(crate) connections: AtomicUsize,
    /// Counts authenticated connections arriving and ending: unchanged means
    /// nobody used this host.
    pub(crate) activity: AtomicU64,
    /// Closing because it was idle: requests that still got in are served.
    pub(crate) idle_exit: AtomicBool,
    /// Subscriber senders for the event stream.
    pub(crate) subscribers: Mutex<Vec<std::sync::mpsc::Sender<Vec<u8>>>>,
    /// Canonical workspace authority (Phase 2). `None` when the persistence
    /// backend failed to open — identity RPCs still serve degraded.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) workspaces: Mutex<Option<super::workspaces::WorkspaceRegistry>>,
    /// Worktree-backed workspace + session authority (Phase 6.1). `None`
    /// when the ledger failed to open — identity RPCs still serve degraded.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) worktrees: Mutex<Option<super::worktrees::WorktreeManager>>,
    /// Agent configs + run records (Phase 6.3). `None` when the store
    /// failed to open — identity RPCs still serve degraded.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) agents: Mutex<Option<super::agents::AgentRegistry>>,
    /// The line new agents wait in for memory (or under the person's cap).
    #[cfg(not(target_family = "wasm"))]
    pub(crate) start_gate: Mutex<super::start_gate::StartGate>,
    /// Agents paused over their memory limit.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) paused_agents: super::agent_memory::PausedAgents,
    /// What each agent held when last measured.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) agent_memory: Mutex<Vec<super::agent_memory::AgentMemory>>,
    /// Supervised PTY daemon owning the terminal sessions (PTY split).
    /// Infallible by construction: spawn failures surface per-RPC, never as
    /// a missing authority.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) pty: Arc<super::pty_supervisor::PtySupervisor>,
    /// The process running agent chats, started with the first of them.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) chats: Arc<super::chat_service::supervisor::ChatSupervisor>,
    /// Project file watcher (git-porcelain polling). Infallible by
    /// construction; per-watch errors surface per-RPC.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) watch: Arc<super::watch::WatchRegistry>,
    /// Headless scheduler driver state (Phase 4).
    pub(crate) scheduler: crate::scheduler::SchedulerDriver,
}

pub(crate) fn broadcast(shared: &Shared, event: &Event) {
    let payload = match super::protocol::encode_message(&EventEnvelope {
        event: event.clone(),
    }) {
        Ok(bytes) => bytes,
        Err(_) => return,
    };
    let mut subs = shared.subscribers.lock().unwrap_or_else(|p| p.into_inner());
    subs.retain(|tx| tx.send(payload.clone()).is_ok());
}

pub(crate) fn reply(stream: &Stream, result: Result<Response, String>) {
    let env = ResponseEnvelope {
        version: PROTOCOL_VERSION,
        result,
    };
    let mut out = stream;
    let _ = super::protocol::write_message(&mut out, &env);
}

/// A request this build doesn't have, from a newer app: say so instead of
/// hanging up.
pub(crate) fn refuse_unknown(stream: &Stream, shared: &Shared, payload: &[u8]) {
    #[derive(serde::Deserialize)]
    struct Envelope {
        token: String,
    }
    let known = super::protocol::decode_message::<Envelope>(payload)
        .is_ok_and(|envelope| super::protocol::tokens_equal(&envelope.token, &shared.token));
    if known {
        reply(stream, Err(super::protocol::TOO_OLD.to_string()));
    }
}

/// Run the host service loop on an ephemeral loopback port. Blocks until a
/// token-gated `Shutdown` arrives.
pub fn run_service() -> anyhow::Result<()> {
    super::server_service::run_service()
}
