//! Servers listening on a remote machine, for the Environment panel.
//!
//! A background poll asks the active workspace's machine (its host, over
//! the direct SSH connection — never through Dragent's server) which TCP
//! ports listen there and where their programs run; the result is cached
//! per workspace root and the panel renders only that cache. Opening a
//! server forwards its port over the machine's existing SSH control
//! connection to a free local port, then opens that local address in the
//! sidebar browser. One forward per (machine, remote port); forwards die
//! with their workspace or machine. A runtime too old to know the scan
//! RPC simply leaves the cache empty (with a long retry pause), never an
//! error loop.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use dragent_host::development::{DevelopmentRequest, DevelopmentResponse};
use dragent_host::listening_ports::ListeningPortInfo;
use dragent_host::remote::PortForward;
use dragent_host::{Request, Response};
use warpui::r#async::Timer;
use warpui::ViewContext;

use super::action::WorkspaceAction;
use super::listening_ports::{
    agent_role, dev_server_kind, program_label, servers_in, ListeningPort, Role,
};
use super::local_servers::{Place, ServerRow};
use super::view::WorkspaceView;

/// How often the active remote workspace's machine is asked.
const POLL_EVERY: Duration = Duration::from_secs(4);
/// How long one scan RPC may take before it counts as failed.
const SCAN_TIMEOUT: Duration = Duration::from_secs(10);
/// Pause before asking a machine again after a failed scan. An older
/// runtime fails every scan the same way; this keeps it quiet.
const UNSUPPORTED_PAUSE: Duration = Duration::from_secs(60);

// ── Scan cache ──

/// Scan results by workspace root (the local stand-in path), plus when
/// each machine may be asked again after a failure.
#[derive(Default)]
struct Cache {
    by_root: HashMap<PathBuf, Vec<ListeningPortInfo>>,
    retry_after: HashMap<String, Instant>,
    generation: u64,
}

impl Cache {
    /// Fold one scan outcome in. `Ok` replaces the root's entry and
    /// clears the machine's pause; `Err` empties the root's entry (the
    /// panel shows nothing) and pauses the machine. Returns whether the
    /// visible state changed.
    fn apply(
        &mut self,
        root: &Path,
        machine: &str,
        result: Result<Vec<ListeningPortInfo>, String>,
        now: Instant,
    ) -> bool {
        match result {
            Ok(ports) => {
                self.retry_after.remove(machine);
                let changed = self.by_root.get(root) != Some(&ports);
                if changed {
                    self.by_root.insert(root.to_path_buf(), ports);
                    self.generation = self.generation.wrapping_add(1);
                }
                changed
            }
            Err(_) => {
                self.retry_after
                    .insert(machine.to_string(), now + UNSUPPORTED_PAUSE);
                let changed = self.by_root.remove(root).is_some();
                if changed {
                    self.generation = self.generation.wrapping_add(1);
                }
                changed
            }
        }
    }

    fn due(&self, machine: &str, now: Instant) -> bool {
        self.retry_after
            .get(machine)
            .is_none_or(|until| now >= *until)
    }

    /// Forget a disconnected machine: its cached servers and its pause,
    /// so a reconnect asks again at once.
    fn forget_machine(&mut self, machine: &str) {
        let roots: Vec<PathBuf> = self
            .by_root
            .keys()
            .filter(|root| crate::remote_fs::resolve(root).is_some_and(|r| r.machine_id == machine))
            .cloned()
            .collect();
        for root in roots {
            self.by_root.remove(&root);
            self.generation = self.generation.wrapping_add(1);
        }
        self.retry_after.remove(machine);
    }
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

/// Bumped whenever a scan changes what the panel would show.
pub(crate) fn remote_ports_generation() -> u64 {
    cache().lock().map(|c| c.generation).unwrap_or_default()
}

/// Ask the machine behind a stand-in path which ports listen there.
/// Blocking: callers run it off the UI thread only.
fn fetch_listening_ports(machine_id: &str) -> Result<Vec<ListeningPortInfo>, String> {
    let client = crate::remote_fs::client(machine_id)?;
    match client.rpc_pooled(
        Request::Development(DevelopmentRequest::ListeningPorts),
        SCAN_TIMEOUT,
    )? {
        Response::Development(DevelopmentResponse::ListeningPorts(ports)) => Ok(ports),
        other => Err(crate::i18n::translate_fmt("workspace.remote_ports.unexpected-response", "unexpected response: {response}", &[("response", &format!("{other:?}"))])),
    }
}

/// A scanned port as the local scanner would describe it, so the same
/// rules decide what counts as a server someone started.
fn as_listening(info: &ListeningPortInfo) -> ListeningPort {
    let exe = info.exe.as_ref().map(PathBuf::from);
    let role = agent_role(&info.program, &info.command, exe.as_deref()).unwrap_or(Role::Program);
    let program = match &role {
        Role::Agent(label) => label.clone(),
        Role::Dragent => "Dragent".into(),
        Role::Program => program_label(&info.program, &info.command),
    };
    let kind = (role == Role::Program)
        .then(|| {
            let lineage: Vec<Vec<String>> = std::iter::once(&info.command)
                .chain(&info.parents)
                .cloned()
                .collect();
            dev_server_kind(&lineage).map(str::to_string)
        })
        .flatten();
    ListeningPort {
        port: info.port,
        pid: info.pid,
        address: info.address.clone(),
        role,
        program,
        cwd: info.cwd.as_ref().map(PathBuf::from),
        from_dragent: false,
        command: info.command.clone(),
        kind,
    }
}

/// Whether a remote port belongs to the workspace at `remote_root` (a
/// path on the machine): its program runs under that folder, or its
/// command line names the folder as a whole path — the local scanner's
/// placement rule. A folder too broad to claim anything (`/`, the home
/// folder) claims nothing.
fn in_root(info: &ListeningPortInfo, remote_root: &str) -> bool {
    if Path::new(remote_root).components().count() <= 2 {
        return false;
    }
    let under = |path: &str| -> bool {
        path == remote_root
            || path
                .strip_prefix(remote_root)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    if info.cwd.as_deref().is_some_and(under) {
        return true;
    }
    let line = info.command.join(" ");
    line.match_indices(remote_root).any(|(at, _)| {
        matches!(
            line[at + remote_root.len()..].chars().next(),
            None | Some('/') | Some('\\') | Some(' ') | Some('"') | Some('\'')
        )
    })
}

/// The machine's development servers, wherever they run, as on this
/// computer. A runtime too old to report parents can't always name the
/// tool: there, any server in the workspace's folder counts too.
fn servers_on_machine(
    remote_root: &str,
    ports: &[ListeningPortInfo],
) -> Vec<super::listening_ports::DevServer> {
    let listening: Vec<ListeningPort> = ports
        .iter()
        .map(|info| {
            let mut port = as_listening(info);
            if port.kind.is_none() && info.parents.is_empty() && in_root(info, remote_root) {
                port.kind = Some(port.program.clone());
            }
            port
        })
        .collect();
    servers_in(&listening)
}

/// The cached servers of the machine a workspace root (a stand-in path) is
/// on, with any live forward's local port. Render reads this only.
pub(crate) fn rows_for_root(root: &Path) -> Vec<ServerRow> {
    let Some(remote) = crate::remote_fs::resolve(root) else {
        return Vec::new();
    };
    let scanned = cache()
        .lock()
        .ok()
        .and_then(|c| c.by_root.get(root).cloned())
        .unwrap_or_default();
    servers_on_machine(&remote.path, &scanned)
        .into_iter()
        .map(|server| ServerRow {
            pid: server.pid,
            place: Place::Machine {
                id: remote.machine_id.clone(),
                forwarded: forwarded_local(&remote.machine_id, server.ports[0]),
            },
            ports: server.ports,
            label: server.kind,
            folder: server.folder,
        })
        .collect()
}

/// Forget a machine's cached servers and forwards. Called when the
/// machine disconnects; forward handles are dropped off-thread (ending
/// one asks SSH to cancel it).
pub(crate) fn forget_machine(machine_id: &str) {
    if let Ok(mut c) = cache().lock() {
        c.forget_machine(machine_id);
    }
    let handles = forwards()
        .lock()
        .map(|mut book| book.take_where(|machine, _| machine != machine_id))
        .unwrap_or_default();
    drop_handles(handles);
}

// ── Forwards ──

/// One (machine, remote port) forward: pending while SSH is asked,
/// then the live handle.
struct ForwardEntry<T> {
    /// The workspace root (stand-in path) it was opened from.
    root: PathBuf,
    local: Option<u16>,
    handle: Option<T>,
}

/// Forward bookkeeping: at most one entry per (machine, remote port).
pub(crate) struct ForwardBook<T> {
    entries: HashMap<(String, u16), ForwardEntry<T>>,
}

impl<T> Default for ForwardBook<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

/// What [`ForwardBook::begin`] found.
pub(crate) enum Begin {
    /// Already forwarded; here is the local port.
    Ready(u16),
    /// A forward is being created.
    Pending,
    /// This caller now creates it.
    Started,
}

impl<T> ForwardBook<T> {
    fn begin(&mut self, machine: &str, remote: u16, root: PathBuf) -> Begin {
        match self.entries.get(&(machine.to_string(), remote)) {
            Some(entry) => match entry.local {
                Some(local) => Begin::Ready(local),
                None => Begin::Pending,
            },
            None => {
                self.entries.insert(
                    (machine.to_string(), remote),
                    ForwardEntry {
                        root,
                        local: None,
                        handle: None,
                    },
                );
                Begin::Started
            }
        }
    }

    /// Record a created forward. `Err(handle)` when the entry was
    /// stopped or forgotten while it was being created: the caller
    /// drops the handle (off-thread) instead of storing it.
    fn finish(&mut self, machine: &str, remote: u16, local: u16, handle: T) -> Result<(), T> {
        match self.entries.get_mut(&(machine.to_string(), remote)) {
            Some(entry) if entry.local.is_none() && entry.handle.is_none() => {
                entry.local = Some(local);
                entry.handle = Some(handle);
                Ok(())
            }
            _ => Err(handle),
        }
    }

    fn local(&self, machine: &str, remote: u16) -> Option<u16> {
        self.entries
            .get(&(machine.to_string(), remote))
            .and_then(|entry| entry.local)
    }

    /// Remove one forward, returning its handle if it was live.
    fn take(&mut self, machine: &str, remote: u16) -> Option<T> {
        self.entries
            .remove(&(machine.to_string(), remote))
            .and_then(|entry| entry.handle)
    }

    /// Remove every forward `keep` rejects, returning their handles.
    fn take_where(&mut self, keep: impl Fn(&str, &PathBuf) -> bool) -> Vec<T> {
        let stale: Vec<(String, u16)> = self
            .entries
            .iter()
            .filter(|((machine, _), entry)| !keep(machine, &entry.root))
            .map(|(key, _)| key.clone())
            .collect();
        stale
            .into_iter()
            .filter_map(|key| self.take(&key.0, key.1))
            .collect()
    }
}

fn forwards() -> &'static Mutex<ForwardBook<PortForward>> {
    static FORWARDS: OnceLock<Mutex<ForwardBook<PortForward>>> = OnceLock::new();
    FORWARDS.get_or_init(|| Mutex::new(ForwardBook::default()))
}

fn forwarded_local(machine: &str, remote: u16) -> Option<u16> {
    forwards()
        .lock()
        .ok()
        .and_then(|book| book.local(machine, remote))
}

/// End forwards off the UI thread: dropping one runs an SSH cancel.
fn drop_handles(handles: Vec<PortForward>) {
    if !handles.is_empty() {
        crate::bg::detach(move || drop(handles));
    }
}

/// A local port nothing binds right now. Off-thread only (it binds).
fn free_local_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|e| e.to_string())
}

/// Forward `remote` on `machine` to a free local port over the machine's
/// SSH control connection. Blocking: off-thread only.
fn create_forward(machine_id: &str, remote: u16) -> Result<(u16, PortForward), String> {
    let client = crate::remote_fs::client(machine_id)?;
    let connection = client
        .remote_connection()
        .ok_or_else(|| crate::i18n::translate("workspace.remote_ports.no-ssh-connection", "This machine has no SSH connection to forward over"))?
        .clone();
    // The probe port can be taken between probing and SSH binding it.
    let mut last = String::new();
    for _ in 0..3 {
        let local = free_local_port()?;
        match connection.forward_port(remote, local) {
            Ok(forward) => return Ok((local, forward)),
            Err(error) => last = error,
        }
    }
    Err(last)
}

// ── Polling and actions on the workspace view ──

impl WorkspaceView {
    /// Start the remote-ports poll: one scan now, then every few
    /// seconds, each tick re-reading the active workspace so only its
    /// machine is ever asked.
    pub(crate) fn start_remote_ports_poll(&mut self, ctx: &mut ViewContext<Self>) {
        self.poll_remote_ports(ctx);
        self.schedule_remote_ports_poll(ctx);
    }

    fn schedule_remote_ports_poll(&mut self, ctx: &mut ViewContext<Self>) {
        if self.remote_ports_scheduled {
            return;
        }
        self.remote_ports_scheduled = true;
        ctx.spawn(Timer::after(POLL_EVERY), |view, _, ctx| {
            view.remote_ports_scheduled = false;
            view.poll_remote_ports(ctx);
            view.schedule_remote_ports_poll(ctx);
        });
    }

    fn poll_remote_ports(&mut self, ctx: &mut ViewContext<Self>) {
        self.close_stale_remote_forwards();
        let generation = remote_ports_generation();
        if generation != self.remote_ports_generation {
            self.remote_ports_generation = generation;
            ctx.notify();
        }
        // Servers started or stopped on this computer show up too.
        let local = super::listening_ports::scan_generation();
        if local != self.servers_ui.drawn {
            self.servers_ui.drawn = local;
            ctx.notify();
        }
        if self.remote_ports_in_flight {
            return;
        }
        let Some(root) = self.active_project_root() else {
            return;
        };
        let Some(remote) = crate::remote_fs::resolve(&root) else {
            return;
        };
        if !crate::remote_fs::is_connected(&remote.machine_id) {
            return;
        }
        let now = Instant::now();
        if !cache().lock().is_ok_and(|c| c.due(&remote.machine_id, now)) {
            return;
        }
        self.remote_ports_in_flight = true;
        let machine = remote.machine_id.clone();
        let for_scan = machine.clone();
        let for_result = root.clone();
        ctx.spawn(
            async move {
                match tokio::task::spawn_blocking(move || fetch_listening_ports(&for_scan)).await {
                    Ok(result) => result,
                    Err(_) => Err(crate::i18n::translate("workspace.remote_ports.port-scan-stopped", "port scan stopped")),
                }
            },
            move |view, result, ctx| {
                view.remote_ports_in_flight = false;
                let changed = cache()
                    .lock()
                    .map(|mut c| c.apply(&for_result, &machine, result, Instant::now()))
                    .unwrap_or(false);
                if changed {
                    view.remote_ports_generation = remote_ports_generation();
                    ctx.notify();
                }
            },
        );
    }

    /// The workspace roots still open: recorded workspaces, every
    /// pane's project, the active one included.
    fn open_roots(&self) -> HashSet<PathBuf> {
        let mut roots: HashSet<PathBuf> = self
            .workspaces
            .iter()
            .map(|workspace| workspace.root.clone())
            .collect();
        let mut add_tab = |tab: &super::view::PaneTab| {
            if let Some(root) = &tab.project_root {
                roots.insert(root.clone());
            }
        };
        for tab in &self.tabs {
            add_tab(tab);
        }
        for surface in &self.parked_workspace_tabs {
            for tab in &surface.panes {
                add_tab(tab);
            }
        }
        for tab in &self.dock_browsers {
            add_tab(tab);
        }
        if let Some(root) = self.selected_project_root() {
            roots.insert(root);
        }
        if let Some(root) = &self.document_owner_root {
            roots.insert(root.clone());
        }
        if let Some(root) = self.active_project_root() {
            roots.insert(root);
        }
        roots
    }

    /// Close forwards whose workspace has closed or whose machine is
    /// no longer connected. Runs on every poll tick, so closing a
    /// workspace by any path is picked up.
    fn close_stale_remote_forwards(&mut self) {
        let open = self.open_roots();
        let handles = forwards()
            .lock()
            .map(|mut book| {
                book.take_where(|machine, root| {
                    crate::remote_fs::is_connected(machine) && open.contains(root)
                })
            })
            .unwrap_or_default();
        drop_handles(handles);
    }

    /// An open root belonging to `machine_id`, for opening a server
    /// from: the active workspace's, else any open workspace's.
    fn open_root_for_machine(&self, machine_id: &str) -> Option<PathBuf> {
        let belongs = |root: &Path| {
            crate::remote_fs::resolve(root).is_some_and(|remote| remote.machine_id == machine_id)
        };
        self.active_project_root()
            .filter(|root| belongs(root))
            .or_else(|| self.open_roots().into_iter().find(|root| belongs(root)))
    }

    /// Open a remote server: forward its port (once per machine and
    /// port), then show the forwarded address in the sidebar browser.
    fn open_remote_server(&mut self, machine_id: &str, remote: u16, ctx: &mut ViewContext<Self>) {
        let Some(root) = self.open_root_for_machine(machine_id) else {
            return;
        };
        let begin = forwards()
            .lock()
            .map(|mut book| book.begin(machine_id, remote, root.clone()));
        match begin {
            Ok(Begin::Ready(local)) => self.open_forwarded_browser(root, local, ctx),
            Ok(Begin::Pending) => {}
            Ok(Begin::Started) => {
                let machine = machine_id.to_string();
                let for_create = machine.clone();
                let for_done = root.clone();
                ctx.spawn(
                    async move {
                        match tokio::task::spawn_blocking(move || {
                            create_forward(&for_create, remote)
                        })
                        .await
                        {
                            Ok(result) => result,
                            Err(_) => Err(crate::i18n::translate("workspace.remote_ports.port-forward-stopped", "port forward stopped")),
                        }
                    },
                    move |view, result, ctx| match result {
                        Ok((local, forward)) => match forwards().lock() {
                            Ok(mut book) => match book.finish(&machine, remote, local, forward) {
                                Ok(()) => view.open_forwarded_browser(for_done, local, ctx),
                                Err(handle) => drop_handles(vec![handle]),
                            },
                            Err(_) => drop_handles(vec![forward]),
                        },
                        Err(error) => {
                            log::warn!("[remote] port forward: {error}");
                            if let Ok(mut book) = forwards().lock() {
                                book.take(&machine, remote);
                            }
                            ctx.notify();
                        }
                    },
                );
            }
            Err(_) => {}
        }
    }

    fn open_forwarded_browser(&mut self, root: PathBuf, local: u16, ctx: &mut ViewContext<Self>) {
        match dragent_workspace_model::BrowserUrl::parse(&format!("http://localhost:{local}")) {
            Ok(url) => {
                self.open_dock_browser(Some(url), Some(root), true, ctx);
            }
            Err(_) => log::warn!("[remote] forwarded address did not parse"),
        }
    }

    /// Stop forwarding one remote port.
    fn stop_remote_server_forward(
        &mut self,
        machine_id: &str,
        remote: u16,
        ctx: &mut ViewContext<Self>,
    ) {
        let handle = forwards()
            .lock()
            .ok()
            .and_then(|mut book| book.take(machine_id, remote));
        drop_handles(handle.into_iter().collect());
        ctx.notify();
    }

    /// The Environment panel's remote-server actions.
    pub(crate) fn handle_remote_server_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::OpenRemoteServer { machine_id, port } => {
                self.open_remote_server(machine_id, *port, ctx)
            }
            WorkspaceAction::StopRemoteServerForward { machine_id, port } => {
                self.stop_remote_server_forward(machine_id, *port, ctx)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(port: u16, cwd: Option<&str>, command: &[&str]) -> ListeningPortInfo {
        ListeningPortInfo {
            port,
            pid: port.into(),
            address: format!("127.0.0.1:{port}"),
            program: "node".into(),
            cwd: cwd.map(str::to_string),
            exe: None,
            command: command.iter().map(|w| w.to_string()).collect(),
            parents: Vec::new(),
        }
    }

    #[test]
    fn an_older_runtime_is_scoped_to_the_workspace_folder() {
        let root = "/srv/app";
        let ports = vec![
            // Runs inside the workspace.
            info(3000, Some("/srv/app/web"), &["node", "server.js"]),
            // The workspace folder itself.
            info(3001, Some("/srv/app"), &["node", "server.js"]),
            // Elsewhere: not this workspace's.
            info(3002, Some("/elsewhere"), &["node", "server.js"]),
            // A longer folder sharing the prefix is not inside.
            info(3003, Some("/srv/application"), &["node", "server.js"]),
            // No folder, but the command line names the workspace.
            info(3004, None, &["node", "/srv/app/server.js"]),
            // A prefix folder in the command line is not the workspace.
            info(3005, None, &["node", "/srv/application/server.js"]),
            // Below the privileged range, never a server row.
            info(80, Some("/srv/app"), &["node", "server.js"]),
        ];
        let scoped: Vec<u16> = servers_on_machine(root, &ports)
            .iter()
            .map(|s| s.ports[0])
            .collect();
        assert_eq!(scoped, [3000, 3001, 3004]);
    }

    #[test]
    fn every_dev_server_on_the_machine_is_listed() {
        let next = ListeningPortInfo {
            parents: vec![vec!["node".into(), "/x/.bin/next".into(), "dev".into()]],
            ..info(3000, Some("/elsewhere/web"), &["next-server"])
        };
        // In the folder, but not a dev server and the runtime says so.
        let other = ListeningPortInfo {
            parents: vec![vec!["systemd".into()]],
            ..info(9100, Some("/srv/app"), &["metrics"])
        };
        let servers = servers_on_machine("/srv/app", &[next, other]);
        assert_eq!(servers.len(), 1);
        assert_eq!(
            (servers[0].kind.as_str(), servers[0].ports[0]),
            ("Next.js", 3000)
        );
    }

    #[test]
    fn a_broad_root_claims_nothing() {
        let ports = vec![info(3000, Some("/home/dev/app"), &["node", "s.js"])];
        assert!(servers_on_machine("/", &ports).is_empty());
        assert!(servers_on_machine("/home", &ports).is_empty());
    }

    #[test]
    fn agents_and_privileged_ports_are_not_remote_servers() {
        let agent = ListeningPortInfo {
            program: "node".into(),
            command: vec![
                "node".into(),
                "/home/dev/.opencode/bin/opencode".into(),
                "serve".into(),
            ],
            ..info(55080, Some("/srv/app"), &[])
        };
        assert!(servers_on_machine("/srv/app", &[agent]).is_empty());
    }

    #[test]
    fn a_failed_scan_shows_nothing_and_pauses_the_machine() {
        let now = Instant::now();
        let mut cache = Cache::default();
        let root = PathBuf::from("/srv/app");
        // A good scan caches and asks again at once.
        assert!(cache.apply(&root, "m1", Ok(vec![info(3000, None, &[])]), now));
        assert!(cache.due("m1", now));
        assert_eq!(cache.by_root[&root].len(), 1);
        // The next scan failing (an older runtime?) empties the row set
        // and pauses this machine instead of looping.
        assert!(cache.apply(&root, "m1", Err("read: closed".into()), now));
        assert!(cache.by_root.get(&root).is_none());
        assert!(!cache.due("m1", now));
        assert!(!cache.due("m1", now + UNSUPPORTED_PAUSE / 2));
        assert!(cache.due("m1", now + UNSUPPORTED_PAUSE));
        // Other machines are unaffected.
        assert!(cache.due("m2", now));
        // A later good scan clears the pause.
        assert!(cache.apply(&root, "m1", Ok(Vec::new()), now + UNSUPPORTED_PAUSE));
        assert!(cache.due("m1", now + UNSUPPORTED_PAUSE));
    }

    #[test]
    fn forgetting_a_machine_drops_only_its_entries() {
        let now = Instant::now();
        let mut cache = Cache::default();
        let mine = crate::remote_fs::alias("m1", "/srv/app");
        let other = crate::remote_fs::alias("m2", "/srv/app");
        cache.apply(&mine, "m1", Ok(vec![info(3000, None, &[])]), now);
        cache.apply(&other, "m2", Err("read: closed".into()), now);
        cache.forget_machine("m1");
        assert!(cache.by_root.get(&mine).is_none());
        assert!(cache.due("m1", now));
        assert!(!cache.due("m2", now));
    }

    #[test]
    fn one_forward_per_machine_and_port() {
        let mut book: ForwardBook<u32> = ForwardBook::default();
        let root = PathBuf::from("/srv/app");
        // First ask starts the forward; a second click while it is
        // being created only waits on it.
        assert!(matches!(
            book.begin("m1", 3000, root.clone()),
            Begin::Started
        ));
        assert!(matches!(
            book.begin("m1", 3000, root.clone()),
            Begin::Pending
        ));
        assert_eq!(book.local("m1", 3000), None);
        // Another port, and another machine's same port, are separate.
        assert!(matches!(
            book.begin("m1", 3001, root.clone()),
            Begin::Started
        ));
        assert!(matches!(
            book.begin("m2", 3000, root.clone()),
            Begin::Started
        ));
        // Finishing records the local port; asking again reuses it.
        assert!(book.finish("m1", 3000, 41001, 7).is_ok());
        assert_eq!(book.local("m1", 3000), Some(41001));
        assert!(matches!(
            book.begin("m1", 3000, root.clone()),
            Begin::Ready(41001)
        ));
        // Take returns the handle once.
        assert_eq!(book.take("m1", 3000), Some(7));
        assert_eq!(book.take("m1", 3000), None);
        assert_eq!(book.local("m1", 3000), None);
    }

    #[test]
    fn a_forward_stopped_while_pending_is_not_revived() {
        let mut book: ForwardBook<u32> = ForwardBook::default();
        let root = PathBuf::from("/srv/app");
        assert!(matches!(book.begin("m1", 3000, root), Begin::Started));
        // Stopped (or the workspace closed) before SSH answered: the
        // late handle comes back to the caller to drop.
        assert_eq!(book.take("m1", 3000), None);
        assert_eq!(book.finish("m1", 3000, 41002, 9), Err(9));
        assert_eq!(book.local("m1", 3000), None);
        // And asking again starts a fresh forward.
        assert!(matches!(
            book.begin("m1", 3000, PathBuf::from("/srv/app")),
            Begin::Started
        ));
    }

    #[test]
    fn stale_forwards_are_taken_by_workspace_and_machine() {
        let mut book: ForwardBook<u32> = ForwardBook::default();
        let app = PathBuf::from("/srv/app");
        let web = PathBuf::from("/srv/web");
        book.begin("m1", 3000, app.clone());
        book.finish("m1", 3000, 41001, 1).unwrap();
        book.begin("m1", 3001, web.clone());
        book.finish("m1", 3001, 41002, 2).unwrap();
        book.begin("m2", 3000, app.clone());
        book.finish("m2", 3000, 41003, 3).unwrap();
        // /srv/web closed and m2 disconnected: both handles come back.
        let open: HashSet<PathBuf> = [app].into_iter().collect();
        let mut taken = book.take_where(|machine, root| machine == "m1" && open.contains(root));
        taken.sort_unstable();
        assert_eq!(taken, [2, 3]);
        assert_eq!(book.local("m1", 3000), Some(41001));
        assert_eq!(book.local("m1", 3001), None);
        assert_eq!(book.local("m2", 3000), None);
    }
}
