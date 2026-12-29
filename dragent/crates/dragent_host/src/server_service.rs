//! Host service loop and self-exit housekeeping (split from `server`).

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
use super::server::{
    broadcast, generate_host_id, generate_token, now_ms, Shared, HOST_SOCKET_FILENAME,
};
use super::server_agents::*;
use super::server_connection::handle_connection;

/// Counts one authenticated connection for as long as it is served; its end
/// counts as activity too, so the idle clock starts when the last one closes.
pub(crate) struct ActiveConnection<'a>(&'a Shared);

impl<'a> ActiveConnection<'a> {
    pub(crate) fn new(shared: &'a Shared) -> Self {
        shared.connections.fetch_add(1, Ordering::SeqCst);
        shared.activity.fetch_add(1, Ordering::SeqCst);
        Self(shared)
    }
}

impl Drop for ActiveConnection<'_> {
    fn drop(&mut self) {
        self.0.activity.fetch_add(1, Ordering::SeqCst);
        self.0.connections.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Why the host is closing on its own.
#[cfg(not(target_family = "wasm"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SelfExit {
    /// The test process that started it is gone.
    ParentGone,
    /// Its record or data folder: nobody can reach it any more.
    Unreachable(super::service_lifecycle::RecordState),
    /// No client for the idle period and no team at work.
    Idle,
}

/// Should an idle host close? Pure, for tests: nothing connected, nothing
/// heard for `idle_after`, and no work that only this process holds.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn idle_long_enough(
    connections: usize,
    idle: Duration,
    idle_after: Duration,
    at_work: impl FnOnce() -> bool,
) -> bool {
    connections == 0 && idle >= idle_after && !at_work()
}

/// Work that lives in this process and would be lost with it: a team's
/// courier, agent runs (their records and leases are held in memory), agents
/// waiting for their turn, and paused agents, which only a host can resume.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn holds_work(shared: &Shared) -> bool {
    fn is_empty<T>(lock: &Mutex<T>, empty: impl Fn(&T) -> bool) -> bool {
        empty(&lock.lock().unwrap_or_else(|p| p.into_inner()))
    }
    super::team::any_active_team()
        || !waiting_starts(shared).is_empty()
        || !shared.paused_agents.is_empty()
        || !is_empty(&shared.agents, |agents| {
            agents
                .as_ref()
                .is_none_or(|registry| registry.run_count() == 0)
        })
}

/// The host's own housekeeping: closes it when its test parent is gone, when
/// its record says no client can find it (two checks in a row), or when no
/// client has used it for the idle period. Closing for any reason but a gone
/// test parent leaves the terminal service and every shell running.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn watch_for_self_exit(shared: Arc<Shared>) {
    use super::service_lifecycle as life;
    let check_every = life::check_every();
    let idle_after = life::host_idle_exit();
    let mut strikes = life::Strikes::default();
    let mut last_check = std::time::Instant::now();
    let mut clock = life::IdleClock::new(last_check, life::tick());
    let mut seen = shared.activity.load(Ordering::SeqCst);
    let reason = loop {
        std::thread::sleep(life::tick());
        let connections = shared.connections.load(Ordering::SeqCst);
        let activity = shared.activity.load(Ordering::SeqCst);
        let idle = clock.look(
            connections > 0 || activity != seen,
            std::time::Instant::now(),
        );
        seen = activity;
        if shared.shutdown.load(Ordering::SeqCst) {
            return;
        }
        if life::parent_gone() {
            break SelfExit::ParentGone;
        }
        if last_check.elapsed() < check_every {
            continue;
        }
        last_check = std::time::Instant::now();
        let record = discovery::endpoint_path();
        let data_dir = record.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let state = life::record_state(&data_dir, &record, |text| {
            let endpoint: ServiceEndpoint = serde_json::from_str(text).ok()?;
            Some((endpoint.pid, endpoint.token == shared.token))
        });
        if let Some(state) = strikes.observe(state) {
            break SelfExit::Unreachable(state);
        }
        if idle_long_enough(connections, idle, idle_after, || holds_work(&shared)) {
            shared.idle_exit.store(true, Ordering::SeqCst);
            break SelfExit::Idle;
        }
    };
    match &reason {
        SelfExit::ParentGone => {
            log::info!("dragent-host closing: the process that started it is gone")
        }
        SelfExit::Unreachable(state) => {
            log::warn!("dragent-host closing: {}", state.describe())
        }
        SelfExit::Idle => log::info!(
            "dragent-host closing after {}s with no client; the app restarts it on demand",
            idle_after.as_secs()
        ),
    }
    if reason != SelfExit::ParentGone {
        // Shells and agents live in the terminal service; they outlast us.
        shared.preserve_pty_on_exit.store(true, Ordering::SeqCst);
    }
    shared.shutdown.store(true, Ordering::SeqCst);
}

/// Run the host service loop on an ephemeral loopback port. Blocks until a
/// token-gated `Shutdown` arrives.
pub(crate) fn run_service() -> anyhow::Result<()> {
    /// How long a closing idle host serves what got in meanwhile.
    const IDLE_DRAIN: Duration = Duration::from_secs(15);
    let _authority = discovery::acquire_host_authority()?
        .ok_or_else(|| anyhow::anyhow!("another dragent host owns this endpoint"))?;
    // Unix domain socket next to the endpoint file (macOS/Linux; the
    // authority lock above makes this host its only owner), loopback TCP on
    // Windows or if the socket can't be created.
    let listener = Listener::bind_local(
        Some(&super::pty_supervisor::org_dir().join(HOST_SOCKET_FILENAME)),
        &[],
    )
    .map_err(|e| anyhow::anyhow!("host bind: {e}"))?;
    let port = listener.port();
    let token = generate_token();
    let host_id = generate_host_id();
    let info = HostInfo {
        host_id: host_id.clone(),
        version: PROTOCOL_VERSION,
        pid: std::process::id(),
        started_at_unix_ms: now_ms(),
        combined_terminal_create: true,
    };
    let endpoint = ServiceEndpoint {
        version: PROTOCOL_VERSION,
        build_id: super::build_identity::current().to_owned(),
        port,
        socket: listener.socket_path(),
        token: token.clone(),
        pid: std::process::id(),
        host_id: host_id.clone(),
        started_at_unix_ms: info.started_at_unix_ms,
    };
    discovery::write_endpoint(&endpoint).map_err(|e| anyhow::anyhow!("{e}"))?;
    log::info!(
        "dragent-host up id={host_id} pid={} port={port}",
        std::process::id()
    );
    #[cfg(not(target_family = "wasm"))]
    let workspaces = match open_workspaces() {
        Ok(registry) => Some(registry),
        Err(error) => {
            log::warn!("workspace authority unavailable: {error:#}");
            None
        }
    };
    #[cfg(not(target_family = "wasm"))]
    let worktrees = match super::discovery::endpoint_path()
        .parent()
        .map(|p| p.to_path_buf())
    {
        Some(org_dir) => match super::worktrees::WorktreeManager::open_deferred_reconcile(&org_dir)
        {
            Ok(manager) => Some(manager),
            Err(error) => {
                log::warn!("worktree authority unavailable: {error:#}");
                None
            }
        },
        None => {
            log::warn!("worktree authority unavailable: endpoint path has no parent");
            None
        }
    };
    #[cfg(not(target_family = "wasm"))]
    let agents = match super::discovery::endpoint_path()
        .parent()
        .map(|p| p.to_path_buf())
    {
        Some(org_dir) => match super::agents::AgentRegistry::open(&org_dir) {
            Ok(registry) => Some(registry),
            Err(error) => {
                log::warn!("agent authority unavailable: {error:#}");
                None
            }
        },
        None => {
            log::warn!("agent authority unavailable: endpoint path has no parent");
            None
        }
    };
    #[cfg(not(target_family = "wasm"))]
    let pty = {
        let org_dir = super::pty_supervisor::org_dir();
        // Both service entry points support PTY_SERVICE_ARG. Use this exact
        // build: a sibling dragent-host may be left over from an older cargo
        // build and speak a different daemon protocol, causing a crash loop.
        let exe =
            std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("dragent-host"));
        Arc::new(super::pty_supervisor::PtySupervisor::new(org_dir, exe))
    };
    #[cfg(not(target_family = "wasm"))]
    let chats = Arc::new(super::chat_service::supervisor::ChatSupervisor::new(
        super::pty_supervisor::org_dir(),
        std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("dragent-host")),
    ));
    let shared = Arc::new(Shared {
        token,
        info,
        shutdown: Arc::new(AtomicBool::new(false)),
        preserve_pty_on_exit: AtomicBool::new(false),
        clients: Mutex::new(HashMap::new()),
        connections: AtomicUsize::new(0),
        activity: AtomicU64::new(0),
        idle_exit: AtomicBool::new(false),
        subscribers: Mutex::new(Vec::new()),
        #[cfg(not(target_family = "wasm"))]
        workspaces: Mutex::new(workspaces),
        #[cfg(not(target_family = "wasm"))]
        worktrees: Mutex::new(worktrees),
        #[cfg(not(target_family = "wasm"))]
        agents: Mutex::new(agents),
        #[cfg(not(target_family = "wasm"))]
        start_gate: Mutex::new(super::start_gate::StartGate::new(
            std::time::Instant::now(),
            now_ms(),
        )),
        #[cfg(not(target_family = "wasm"))]
        paused_agents: super::agent_memory::PausedAgents::load(super::pty_supervisor::org_dir()),
        #[cfg(not(target_family = "wasm"))]
        agent_memory: Mutex::new(Vec::new()),
        #[cfg(not(target_family = "wasm"))]
        pty,
        #[cfg(not(target_family = "wasm"))]
        chats,
        #[cfg(not(target_family = "wasm"))]
        watch: Arc::new(super::watch::WatchRegistry::new()),
        scheduler: crate::scheduler::SchedulerDriver::default(),
    });
    #[cfg(not(target_family = "wasm"))]
    {
        let worktrees = shared.worktrees.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(manager) = worktrees.as_ref() {
            let report = manager.reconcile_with(|sessions, home_id| {
                for session_id in sessions {
                    shared.pty.close_session(session_id);
                }
                if let Ok(conn) = shared.pty.ensure() {
                    let _ = conn.rpc(DaemonRequest::PurgeHomeHistory {
                        home_id: home_id.to_string(),
                    });
                }
            });
            if report.resumed > 0 || report.stranded > 0 || !report.warnings.is_empty() {
                log::info!(
                    "worktree reconcile: resumed={} stranded={} warnings={:?}",
                    report.resumed,
                    report.stranded,
                    report.warnings
                );
            }
        }
    }
    // Project file watcher: one git-poll loop for all watched roots.
    // Changes fan out as WorkspaceFilesChanged events. Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let watch_registry = shared.watch.clone();
        let watch_down = shared.shutdown.clone();
        let watch_shared = shared.clone();
        std::thread::spawn(move || {
            super::watch::drive(watch_registry, watch_down, move |workspace_id, paths| {
                broadcast(
                    &watch_shared,
                    &Event::WorkspaceFilesChanged {
                        workspace_id,
                        paths,
                    },
                );
            });
        });
    }
    // PTY daemon watcher (owns no sessions itself — adopt/respawn only).
    // Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let watch_sup = shared.pty.clone();
        let watch_down = shared.shutdown.clone();
        std::thread::spawn(move || {
            super::pty_supervisor::PtySupervisor::watch(watch_sup, watch_down)
        });
    }
    // Chat service watcher. Stops with the host; the service goes on.
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || shared.chats.watch(&shared.shutdown));
    }
    // Team courier: carries a team's news and messages into its agents'
    // sessions while they sit idle. Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let sessions = TeamSessions {
                shared: shared.clone(),
            };
            super::team_courier::run(&sessions, &|| shared.shutdown.load(Ordering::SeqCst));
        });
    }
    // Agents that stopped without reporting it: their terminals fall silent.
    // Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            let terminals = TeamSessions {
                shared: shared.clone(),
            };
            let mut watch = super::agent_quiet::Watch::default();
            while !shared.shutdown.load(Ordering::SeqCst) {
                let agents = super::agent_sessions::unsettled();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis() as i64)
                    .unwrap_or(0);
                let stopped = watch.stopped(now, &agents, &terminals);
                for agent in agents.iter().filter(|agent| stopped.contains(&agent.pane)) {
                    super::agent_quiet::settle(agent);
                }
                std::thread::sleep(Duration::from_millis(super::agent_quiet::POLL_MS));
            }
        });
    }
    // Measure the agents, and pause any that runs away. Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            while !shared.shutdown.load(Ordering::SeqCst) {
                watch_agent_memory(&shared);
                std::thread::sleep(super::agent_memory::WATCH_EVERY);
            }
        });
    }
    // Headless driver loop (Phase 4): evaluates every managed workspace on a
    // tick with zero UI required. Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || {
            while !shared.shutdown.load(Ordering::SeqCst) {
                drive_all_workspaces(&shared);
                std::thread::sleep(crate::scheduler::DRIVER_TICK);
            }
        });
    }
    #[cfg(not(target_family = "wasm"))]
    {
        let shared = shared.clone();
        std::thread::spawn(move || watch_for_self_exit(shared));
    }
    // MCP gateway: agents sign in once in Dragent and reach servers through a
    // loopback address. Stops with the host.
    #[cfg(not(target_family = "wasm"))]
    {
        super::mcp_gateway::start_background(shared.shutdown.clone());
    }
    broadcast(&shared, &Event::HostReady { host_id });
    listener
        .set_nonblocking(true)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    loop {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok(stream) => {
                // Local-only enforcement (always true for a Unix socket).
                if !stream.is_local_peer() {
                    continue;
                }
                let shared = shared.clone();
                std::thread::spawn(move || handle_connection(stream, shared));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                #[cfg(unix)]
                if listener.wait_readable(Duration::from_millis(100)).is_err() {
                    std::thread::sleep(Duration::from_millis(20));
                }
                #[cfg(not(unix))]
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                if shared.shutdown.load(Ordering::SeqCst) {
                    break;
                }
            }
        }
    }
    // Drain: give in-flight handlers a moment, then exit.
    std::thread::sleep(Duration::from_millis(250));
    // A request can arrive just as an idle host decides to close: finish it
    // rather than cutting it off half done.
    let drain = std::time::Instant::now() + IDLE_DRAIN;
    while shared.idle_exit.load(Ordering::SeqCst)
        && shared.connections.load(Ordering::SeqCst) > 0
        && std::time::Instant::now() < drain
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    #[cfg(not(target_family = "wasm"))]
    if !shared.preserve_pty_on_exit.load(Ordering::SeqCst) {
        shared.pty.stop_owned();
        shared.chats.stop();
    }
    // The socket path is per data folder: once the record names another host,
    // the file there is that host's, and it stays reachable only through it.
    // A leftover file of ours is replaced by whoever binds next.
    if discovery::read_endpoint().is_some_and(|endpoint| endpoint.token == shared.token) {
        listener.remove_socket_file();
    }
    discovery::remove_owned_endpoint(&shared.token);
    log::info!("dragent-host exiting id={}", shared.info.host_id);
    Ok(())
}

#[cfg(all(test, not(target_family = "wasm")))]
mod self_exit_tests {
    use super::*;

    #[test]
    fn an_idle_host_closes_only_with_nothing_connected_heard_or_at_work() {
        let after = Duration::from_millis(1_000);
        let long = Duration::from_secs(1_000);
        // Nothing connected, nothing heard for the idle period, no work.
        assert!(idle_long_enough(0, after, after, || false));
        // A connection being served (an app's event stream, a terminal relay,
        // a long request) keeps it up however old the last activity.
        assert!(!idle_long_enough(1, long, after, || false));
        // Heard from too recently.
        assert!(!idle_long_enough(0, after / 2, after, || false));
        // A team's courier runs here, or agents only this host knows.
        assert!(!idle_long_enough(0, long, after, || true));
    }
}

/// On a first start the app may be setting the database up at this very
/// moment. Without the registry no terminal opens until the host restarts,
/// so it is worth another try.
#[cfg(not(target_family = "wasm"))]
fn open_workspaces() -> anyhow::Result<super::workspaces::WorkspaceRegistry> {
    let mut tries = 0;
    loop {
        match super::workspaces::WorkspaceRegistry::open() {
            Err(error) if tries < 10 => {
                tries += 1;
                log::info!("workspace registry isn't ready (try {tries}): {error:#}");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            opened => return opened,
        }
    }
}
