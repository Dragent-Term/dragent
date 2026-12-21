//! Authenticated, account-stamped access to existing host-owned terminals.
//! The UI only clones routes; socket and daemon work runs on bounded workers.
//! Detach drops a handle, never a desktop tab or its persistent PTY.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use dragent_host::{
    screen_protocol::{terminal_seed, TerminalScreen},
    HostClient, TerminalChunk,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::desktop_catalog::AccountKey;
use super::*;
use crate::theme::Theme;

/// E2EE marker for `relay-host-auth` (§10, H2): the desktop authenticates
/// in-band (token inside the first socket message) and adds `e2e:1`. The
/// relay refuses a host without it before admission (`4403`). Kept in-band
/// so no URL token is needed.
pub(crate) const HOST_AUTH_E2EE_MARKER: u8 = 1;

const MAX_HANDLES_PER_SESSION: usize = 4;
const MAX_HANDLES: usize = 128;
const MAX_PENDING: usize = 128;
const MAX_EVENTS: usize = 256;
const EVENT_STALL: Duration = Duration::from_secs(5);
const MAX_PARAMS: usize = 64 * 1024;
const MAX_RESPONSE: usize = 512 * 1024;
const MAX_FRAME: usize = MAX_PARAMS + 4096;
const MAX_READ: usize = 64 * 1024;
const MAX_INPUT: usize = 16 * 1024;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;
const MAX_LEASE_MS: u64 = 24 * 60 * 60 * 1000;
const DEADLINE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(40);
const HEARTBEAT: Duration = Duration::from_secs(25);
const STALE: Duration = Duration::from_secs(60);
const MAX_WORKSPACE_ID: usize = 64;

/// E2EE channel method serving bounds (§4.5, §12.4).
#[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
pub(crate) const E2EE_MAX_HANDLES_PER_PHONE: usize = 128;
/// Source-control methods a phone may call; each runs off the socket thread
/// (git can take a while) in a folder the phone may use.
/// Longest message `tabs.send` types into a terminal.
pub(crate) const SEND_TEXT_MAX: usize = 32 * 1024;
/// Pause between the pasted message and its Enter, so the program has taken
/// the paste before it is submitted.
pub(crate) const SEND_SUBMIT_GAP_MS: u64 = 120;
pub(crate) const GIT_METHODS: &[&str] = &[
    "git.status",
    "git.diff",
    "git.stage",
    "git.unstage",
    "git.discard",
    "git.commit",
    "git.push",
    "git.log",
    "git.branches",
    "git.switch",
    "git.pr_create",
    "git.pr_status",
];
#[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
pub(crate) const E2EE_MAX_PARTS_PER_CHANNEL: usize = 4;

/// Captured on the UI thread from HostOwnedTab. No discovery, disk or RPC here.
/// How long a phone's screen read waits for the terminal process.
const SCREEN_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(crate) struct HostRoute {
    pub wire_tab_id: u64,
    pub client: HostClient,
    pub workspace_id: String,
    pub session_id: String,
    pub theme: Theme,
}

trait TerminalAuthority: Send + Sync {
    fn screen(&self) -> Result<TerminalScreen, String>;
    fn read(&self, offset: u64) -> Result<TerminalChunk, String>;
    fn input(&self, text: &str) -> Result<(), String>;
    fn resize(&self, rows: u16, cols: u16) -> Result<(), String>;
    fn stream(
        &self,
        offset: u64,
        on_chunk: Box<dyn FnMut(TerminalChunk) -> bool + Send + '_>,
    ) -> Result<(), String>;
}
struct DaemonTerminal {
    client: HostClient,
    workspace: String,
    session: String,
}
impl TerminalAuthority for DaemonTerminal {
    fn screen(&self) -> Result<TerminalScreen, String> {
        // Read on the thread that serves every phone request: a terminal
        // whose process is slow to answer must not hold the others up.
        self.client
            .read_terminal_screen_within(&self.workspace, &self.session, SCREEN_WAIT)
    }
    fn read(&self, offset: u64) -> Result<TerminalChunk, String> {
        self.client
            .read_terminal_chunk(&self.workspace, &self.session, offset, MAX_READ)
    }
    fn input(&self, text: &str) -> Result<(), String> {
        self.client
            .send_terminal_input(&self.workspace, &self.session, text.as_bytes())
    }
    fn resize(&self, rows: u16, cols: u16) -> Result<(), String> {
        self.client
            .resize_terminal(&self.workspace, &self.session, cols, rows)
            .map(|_| ())
    }
    fn stream(
        &self,
        offset: u64,
        on_chunk: Box<dyn FnMut(TerminalChunk) -> bool + Send + '_>,
    ) -> Result<(), String> {
        self.client
            .stream_terminal(&self.workspace, &self.session, offset, on_chunk)
    }
}

#[derive(Clone)]
pub(crate) struct Route {
    contributor: String,
    wire_tab_id: u64,
    workspace_id: String,
    terminal_session_id: String,
    theme: Theme,
    authority: Arc<dyn TerminalAuthority>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    account: AccountKey,
    generation: u64,
}
/// One window's published workspaces: its catalog index (the namespace of
/// its wire ids) and catalog wire workspace id -> durable workspace id.
#[derive(Clone, Default)]
struct WindowWorkspaces {
    index: u32,
    by_wire: HashMap<String, usize>,
}
/// A published workspace a phone named, resolved to the window that owns it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WorkspaceTarget {
    contributor: String,
    index: u32,
    workspace_id: usize,
}
#[derive(Default)]
struct Registry {
    owner: Option<AccountKey>,
    generation: u64,
    contributors: HashMap<String, HashMap<u64, Route>>,
    workspaces: HashMap<String, WindowWorkspaces>,
    /// Per window: its built-in agent tabs, catalog wire tab id -> pane.
    agents: HashMap<String, HashMap<u64, uuid::Uuid>>,
    /// Per window: its workspaces' checkout folders. A phone may read files
    /// and changes under these, as under the sidebar's projects.
    roots: HashMap<String, Vec<String>>,
    /// Per window: its tabs whose agent is asleep (catalog wire tab ids).
    /// They have no route until woken.
    sleeping: HashMap<String, HashSet<u64>>,
}
impl Registry {
    fn note(&mut self, contributor: String, account: AccountKey, routes: Vec<Route>) {
        if self.owner.as_ref() != Some(&account) {
            self.owner = Some(account);
            self.generation = self.generation.wrapping_add(1);
            self.contributors.clear();
            self.workspaces.clear();
            self.agents.clear();
            self.roots.clear();
            self.sleeping.clear();
        }
        self.contributors.insert(
            contributor,
            routes.into_iter().map(|r| (r.wire_tab_id, r)).collect(),
        );
    }
    /// Only for the current owner and a window already noted under it: a
    /// stale view can never publish workspaces into another account.
    fn note_workspaces(
        &mut self,
        contributor: &str,
        account: &AccountKey,
        index: u32,
        workspaces: Vec<(String, usize)>,
    ) {
        if self.owner.as_ref() != Some(account) || !self.contributors.contains_key(contributor) {
            return;
        }
        self.workspaces.insert(
            contributor.to_string(),
            WindowWorkspaces {
                index,
                by_wire: workspaces.into_iter().collect(),
            },
        );
    }
    fn retire(&mut self, contributor: &str) {
        self.contributors.remove(contributor);
        self.workspaces.remove(contributor);
        self.agents.remove(contributor);
        self.roots.remove(contributor);
        self.sleeping.remove(contributor);
        if self.contributors.is_empty() {
            self.owner = None;
            self.generation = self.generation.wrapping_add(1);
            self.workspaces.clear();
            self.agents.clear();
            self.roots.clear();
            self.sleeping.clear();
        }
    }
    fn note_sleeping(&mut self, contributor: &str, account: &AccountKey, tabs: HashSet<u64>) {
        if self.owner.as_ref() != Some(account) || !self.contributors.contains_key(contributor) {
            return;
        }
        self.sleeping.insert(contributor.to_string(), tabs);
    }
    /// The window holding sleeping tab `tab`, and the tab's own id there.
    fn sleeper(&self, owner: &Owner, tab: u64) -> Option<(String, u64)> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        self.sleeping
            .iter()
            .find(|(_, tabs)| tabs.contains(&tab))
            .map(|(contributor, _)| (contributor.clone(), tab & 0xFFFF_FFFF))
    }
    fn note_roots(&mut self, contributor: &str, account: &AccountKey, roots: Vec<String>) {
        if self.owner.as_ref() != Some(account) || !self.contributors.contains_key(contributor) {
            return;
        }
        self.roots.insert(contributor.to_string(), roots);
    }
    /// Whether `path` is inside a workspace checkout this owner published.
    fn under_root(&self, owner: &Owner, path: &str) -> bool {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return false;
        }
        self.roots.values().flatten().any(|root| {
            !root.is_empty()
                && (path == root
                    || (path.starts_with(root.as_str()) && path[root.len()..].starts_with('/')))
        })
    }
    /// Same rule as workspaces: only the current owner's noted windows.
    fn note_agents(
        &mut self,
        contributor: &str,
        account: &AccountKey,
        agents: Vec<(u64, uuid::Uuid)>,
    ) {
        if self.owner.as_ref() != Some(account) || !self.contributors.contains_key(contributor) {
            return;
        }
        self.agents
            .insert(contributor.to_string(), agents.into_iter().collect());
    }
    /// The window that published catalog wire tab `tab`, and the tab's own
    /// id in that window (the wire id is the window's index and that id).
    fn window_tab(&self, owner: &Owner, tab: u64) -> Option<(String, u64)> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        let index = (tab >> 32) as u32;
        let local = tab & 0xFFFF_FFFF;
        self.workspaces
            .iter()
            .find(|(_, window)| window.index == index)
            .map(|(contributor, _)| (contributor.clone(), local))
    }
    /// The pane of a built-in agent tab this owner published.
    fn agent(&self, owner: &Owner, tab: u64) -> Option<uuid::Uuid> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        self.agents
            .values()
            .find_map(|tabs| tabs.get(&tab).copied())
    }
    fn workspace(&self, owner: &Owner, wire: &str) -> Option<WorkspaceTarget> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        self.workspaces.iter().find_map(|(contributor, window)| {
            window
                .by_wire
                .get(wire)
                .map(|workspace_id| WorkspaceTarget {
                    contributor: contributor.clone(),
                    index: window.index,
                    workspace_id: *workspace_id,
                })
        })
    }
    fn current(&self) -> Option<Owner> {
        self.owner.as_ref().map(|account| Owner {
            account: account.clone(),
            generation: self.generation,
        })
    }
    /// The route to the terminal with host session `terminal`, for this owner.
    fn route_for_terminal(&self, owner: &Owner, terminal: &str) -> Option<Route> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        self.contributors.values().find_map(|routes| {
            routes
                .values()
                .find(|route| route.terminal_session_id == terminal)
                .cloned()
        })
    }
    fn route(&self, owner: &Owner, tab: u64) -> Option<Route> {
        if self.owner.as_ref() != Some(&owner.account) || self.generation != owner.generation {
            return None;
        }
        self.contributors
            .values()
            .find_map(|routes| routes.get(&tab).cloned())
    }
    fn contains(&self, owner: &Owner, route: &Route) -> bool {
        self.owner.as_ref() == Some(&owner.account)
            && self.generation == owner.generation
            && self
                .contributors
                .get(&route.contributor)
                .and_then(|routes| routes.get(&route.wire_tab_id))
                .is_some_and(|current| {
                    current.workspace_id == route.workspace_id
                        && current.terminal_session_id == route.terminal_session_id
                })
    }
}
pub(crate) struct Core {
    registry: Mutex<Registry>,
    wake: Condvar,
    /// Per window: where its "open a tab" requests go (its UI thread).
    /// Kept across sign-outs; the registry above is what authorizes.
    openers: Mutex<HashMap<String, Arc<dyn TabOpener>>>,
    /// Per window: where a phone's browser actions go (its UI thread).
    browsers: Mutex<HashMap<String, async_channel::Sender<BrowserRequest>>>,
    /// Per window: tabs whose sleeping agent a phone opened (the window's
    /// own tab ids), to wake on its UI thread.
    wakers: Mutex<HashMap<String, async_channel::Sender<u64>>>,
    /// Each window's ear for "a phone looked at this agent's pane".
    seers: Mutex<HashMap<String, async_channel::Sender<PhoneSaw>>>,
    /// Per window: workspaces a phone asked to delete, done on its UI thread.
    deleters: Mutex<HashMap<String, async_channel::Sender<DeleteWorkspaceRequest>>>,
}
impl Core {
    fn new() -> Self {
        Self {
            registry: Mutex::new(Registry::default()),
            wake: Condvar::new(),
            openers: Mutex::new(HashMap::new()),
            browsers: Mutex::new(HashMap::new()),
            wakers: Mutex::new(HashMap::new()),
            seers: Mutex::new(HashMap::new()),
            deleters: Mutex::new(HashMap::new()),
        }
    }
    /// No route for `tab`: when it is a sleeping agent, ask its window to
    /// wake it and answer `Waking` (the phone retries); otherwise `fallback`.
    /// A phone looked at an agent's pane: every window hears it, and the
    /// one holding the pane clears its Review or Failed at once, as
    /// selecting it on the desktop does, so the catalog says so too.
    fn tell_seen(&self, saw: PhoneSaw) {
        let seers = self.seers.lock().unwrap_or_else(|e| e.into_inner());
        log::info!("[phone-seen] {saw:?} → {} window(s)", seers.len());
        for seer in seers.values() {
            let _ = seer.try_send(saw.clone());
        }
    }
    fn wake_or(&self, owner: &Owner, tab: u64, fallback: Failure) -> Failure {
        let sleeper = self
            .registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sleeper(owner, tab);
        let Some((contributor, local)) = sleeper else {
            return fallback;
        };
        let waker = self
            .wakers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&contributor)
            .cloned();
        match waker {
            // Full: a wake is already on its way.
            Some(waker) => {
                let _ = waker.try_send(local);
                Failure::Waking
            }
            None => fallback,
        }
    }
    fn browser(&self, contributor: &str) -> Option<async_channel::Sender<BrowserRequest>> {
        self.browsers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(contributor)
            .cloned()
    }
    fn opener(&self, contributor: &str) -> Option<Arc<dyn TabOpener>> {
        self.openers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(contributor)
            .cloned()
    }
    fn current(&self) -> Option<Owner> {
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .current()
    }
    fn is_current(&self, owner: &Owner) -> bool {
        self.current().as_ref() == Some(owner)
    }
    /// Wait `duration`, or less only when the signed-in account's windows
    /// change (someone signed in or out, a first window appeared): that is
    /// the one thing worth acting on early.
    ///
    /// Every window render notifies `wake` (it re-notes its tabs), many
    /// times a second. Treating each of those as the end of the wait turned
    /// a "retry in 30 s" into a retry on every frame: with the relay
    /// unreachable, this thread dialled it about 22 times a second.
    fn pause(&self, duration: Duration) {
        let deadline = Instant::now() + duration;
        let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        let before = registry.current();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            registry = self
                .wake
                .wait_timeout(registry, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if registry.current() != before {
                return;
            }
        }
    }
}
static CORE: OnceLock<Arc<Core>> = OnceLock::new();
fn core() -> Arc<Core> {
    CORE.get_or_init(|| {
        let core = Arc::new(Core::new());
        let worker = core.clone();
        // With `e2ee` the host socket is driven only by the encrypted
        // channel (`e2ee_live`); the plaintext loop isn't compiled.
        #[cfg(not(feature = "e2ee"))]
        let start = run;
        #[cfg(feature = "e2ee")]
        let start = e2ee_live::run;
        let _ = std::thread::Builder::new()
            .name("companion-host".into())
            .spawn(move || start(worker));
        core
    })
    .clone()
}
pub(crate) fn note_snapshot(contributor: String, account: AccountKey, routes: Vec<HostRoute>) {
    let routes = routes
        .into_iter()
        .take(super::desktop_catalog::MAX_TABS)
        .map(|route| Route {
            contributor: contributor.clone(),
            wire_tab_id: route.wire_tab_id,
            workspace_id: route.workspace_id.clone(),
            terminal_session_id: route.session_id.clone(),
            theme: route.theme,
            authority: Arc::new(DaemonTerminal {
                client: route.client,
                workspace: route.workspace_id,
                session: route.session_id,
            }),
        })
        .collect();
    let core = core();
    core.registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note(contributor, account, routes);
    core.wake.notify_all();
}
/// The window's published workspaces, by catalog wire id, noted right after
/// its terminal routes (same account, same render).
pub(crate) fn note_workspaces(
    contributor: &str,
    account: &AccountKey,
    index: u32,
    workspaces: Vec<(String, usize)>,
) {
    core()
        .registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note_workspaces(contributor, account, index, workspaces);
}

/// The window's workspace checkout folders, noted with its workspaces.
pub(crate) fn note_roots(contributor: &str, account: &AccountKey, roots: Vec<String>) {
    core()
        .registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note_roots(contributor, account, roots);
}

/// The window's built-in agent tabs (catalog wire tab id, pane), noted
/// right after its terminal routes. A phone talks to these tabs' agent
/// conversation instead of a terminal.
pub(crate) fn note_agents(contributor: &str, account: &AccountKey, agents: Vec<(u64, uuid::Uuid)>) {
    core()
        .registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note_agents(contributor, account, agents);
}

/// The phone's tab ids (catalog wire ids) of the agents running in
/// `panes` (agent session panes): a built-in agent's tab, or the terminal
/// a CLI agent runs in. Only the current owner's tabs; panes with no open
/// tab are left out.
pub(crate) fn tabs_for_panes(
    account: &AccountKey,
    panes: &HashSet<String>,
) -> HashMap<String, u64> {
    let mut found = HashMap::new();
    if panes.is_empty() {
        return found;
    }
    let (terminals, agents) = {
        let core = core();
        let registry = core.registry.lock().unwrap_or_else(|e| e.into_inner());
        if registry.owner.as_ref() != Some(account) {
            return found;
        }
        let terminals: Vec<(u64, String)> = registry
            .contributors
            .values()
            .flat_map(|routes| {
                routes
                    .iter()
                    .map(|(tab, route)| (*tab, route.terminal_session_id.clone()))
            })
            .collect();
        let agents: Vec<(u64, uuid::Uuid)> = registry
            .agents
            .values()
            .flat_map(|tabs| tabs.iter().map(|(tab, pane)| (*tab, *pane)))
            .collect();
        (terminals, agents)
    };
    for (tab, pane) in agents {
        let pane = pane.to_string();
        if panes.contains(&pane) {
            found.entry(pane).or_insert(tab);
        }
    }
    // Reading the terminal -> pane index touches disk: outside the lock.
    for (tab, terminal) in terminals {
        if found.len() == panes.len() {
            break;
        }
        if let Some(pane) = dragent_host::agent_sessions::pane_for_terminal(&terminal) {
            let pane = pane.to_string();
            if panes.contains(&pane) {
                found.entry(pane).or_insert(tab);
            }
        }
    }
    found
}

mod requests;

#[cfg(not(feature = "e2ee"))]
mod plaintext;
#[cfg(not(feature = "e2ee"))]
mod plaintext_worker;

#[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
pub(crate) mod e2ee_host;
#[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
pub(crate) mod e2ee_live;

#[cfg(not(feature = "e2ee"))]
pub(crate) use plaintext::*;
#[cfg(not(feature = "e2ee"))]
use plaintext_worker::run;
#[cfg(not(feature = "e2ee"))]
pub(crate) use plaintext_worker::*;
pub(crate) use requests::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Invalid,
    Unavailable,
    Gone,
    /// The desktop took this terminal back: the phone's handle is released
    /// and the phone leaves the tab. Opening the tab again takes it over.
    DesktopInControl,
    /// The tab's agent was asleep and is being woken: try again shortly.
    Waking,
}
impl Failure {
    fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Unavailable => "unavailable",
            Self::Gone => "gone",
            Self::DesktopInControl => "desktop_in_control",
            Self::Waking => "waking",
        }
    }
}
fn valid_grid(rows: u16, cols: u16) -> bool {
    rows > 0
        && rows <= 240
        && cols > 0
        && cols <= 512
        && u32::from(rows) * u32::from(cols) <= 65_536
}
fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A display projection remains a display projection. This is never fed back
/// into a VT emulator, and incomplete snapshots explicitly carry no delta.
fn screen_result(screen: &TerminalScreen, theme: &Theme) -> Result<Value, Failure> {
    use dragent_host::screen_protocol::ScreenColor;
    use dragent_terminal::{Color, Flags, Style, StyledLine, StyledSpan};
    if !valid_grid(screen.rows, screen.cols) || screen.output_offset > MAX_SAFE_INTEGER {
        return Err(Failure::Unavailable);
    }
    if !screen.complete {
        // Modes still travel on resync: the phone needs them without a grid.
        return Ok(
            json!({"complete":false,"total":screen.output_offset,"delta":null,"alternate_screen":screen.alternate_screen,"mouse_reporting":screen.mouse_reporting,"sgr_mouse":screen.sgr_mouse,"bracketed_paste":screen.bracketed_paste}),
        );
    }
    if screen.lines.len() != usize::from(screen.rows) {
        return Err(Failure::Unavailable);
    }
    let color = |value: &ScreenColor| match *value {
        ScreenColor::Default => Color::Default,
        ScreenColor::Indexed(i) => Color::Indexed(i),
        ScreenColor::Rgb(r, g, b) => Color::Rgb(r, g, b),
    };
    let lines: Vec<_> = screen
        .lines
        .iter()
        .map(|line| {
            let styled = StyledLine {
                wrapped: line.wrapped,
                spans: line
                    .spans
                    .iter()
                    .map(|span| StyledSpan {
                        hyperlink_id: 0,
                        text: span.text.clone(),
                        style: Style {
                            fg: color(&span.foreground),
                            bg: color(&span.background),
                            flags: Flags::from_bits_truncate(span.flags),
                            underline_color: span.underline_color.as_ref().map(&color),
                        },
                    })
                    .collect(),
            };
            let mut converted = crate::console::escape_parse::styled_to_colored(&styled, theme);
            // Display snapshots carry exact SGR. Skip prose-based semantic fallback
            // for default foregrounds; those should inherit the phone's theme.
            for (span, original) in converted.spans.iter_mut().zip(&line.spans) {
                if let Some(uri) = &original.hyperlink_uri {
                    span.hyperlink = Some(crate::console::escape_parse::SemanticHyperlink {
                        id: original.hyperlink_id.clone().unwrap_or_default(),
                        uri: uri.clone(),
                    });
                }
                if matches!(original.foreground, ScreenColor::Default)
                    && !Flags::from_bits_truncate(original.flags).contains(Flags::INVERSE)
                {
                    span.color = None;
                }
            }
            converted
        })
        .collect();
    let delta = dragent_session_protocol::TerminalDelta::AltScreen {
        rows: usize::from(screen.rows),
        cols: usize::from(screen.cols),
        cursor_row: usize::from(screen.cursor_row.min(screen.rows - 1)),
        cursor_col: usize::from(screen.cursor_col.min(screen.cols - 1)),
        cursor_visible: screen.cursor_visible,
        lines: crate::terminal::model::block_share::wire_lines(&lines),
    };
    let result = json!({"complete":true,"total":screen.output_offset,"delta":delta,"alternate_screen":screen.alternate_screen,"mouse_reporting":screen.mouse_reporting,"sgr_mouse":screen.sgr_mouse,"bracketed_paste":screen.bracketed_paste});
    if serde_json::to_vec(&result)
        .map_err(|_| Failure::Unavailable)?
        .len()
        > MAX_RESPONSE - 1024
    {
        return Err(Failure::Unavailable);
    }
    Ok(result)
}

fn host_url() -> Option<String> {
    let mut url = url::Url::parse(&crate::api::backend_url()).ok()?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let scheme = match url.scheme() {
        "https" | "wss" => "wss",
        "http" | "ws" if matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) => {
            "ws"
        }
        _ => return None,
    };
    url.set_scheme(scheme).ok()?;
    url.set_path("/v1/relay/host");
    Some(url.to_string())
}
// The plaintext host's tests: with `e2ee` the code they cover isn't
// compiled (the encrypted path's tests live in `e2ee_host` / `e2ee_live`).
#[cfg(all(test, not(feature = "e2ee")))]
#[path = "companion_host_tests.rs"]
mod tests;

#[cfg(all(test, feature = "e2ee", not(target_family = "wasm")))]
mod send_limit_tests {
    use super::e2ee_live::{ReadTimeout, SEND_LIMIT};

    /// A send on a dead connection must give up instead of blocking until
    /// the system drops TCP, or the desktop goes on thinking it's connected
    /// long after the relay dropped it (a phone then can't pair).
    #[test]
    fn the_relay_socket_never_blocks_a_send_for_long() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        stream.set_poll_timeout(std::time::Duration::from_millis(40));
        assert_eq!(stream.write_timeout().unwrap(), Some(SEND_LIMIT));
        assert!(SEND_LIMIT <= std::time::Duration::from_secs(15));
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;

    /// Windows re-note their tabs on every render, waking the host thread
    /// many times a second. A wait must outlast those wake-ups, or a "retry
    /// in 30 s" becomes a retry on every frame.
    #[test]
    fn a_wait_outlasts_render_wake_ups_and_ends_early_only_when_the_account_changes() {
        let core = Arc::new(Core::new());
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (renders, stop) = (core.clone(), done.clone());
        let noise = std::thread::spawn(move || {
            while !stop.load(Ordering::Acquire) {
                renders.wake.notify_all();
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        let started = Instant::now();
        core.pause(Duration::from_millis(250));
        assert!(
            started.elapsed() >= Duration::from_millis(240),
            "the wait ended after {:?}",
            started.elapsed()
        );
        // A first window of a signed-in account is worth acting on at once.
        let appears = core.clone();
        let window = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            appears.registry.lock().unwrap().note(
                "window".into(),
                AccountKey::new("u", "o"),
                Vec::new(),
            );
            appears.wake.notify_all();
        });
        let started = Instant::now();
        core.pause(Duration::from_secs(20));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "an account change ends the wait"
        );
        done.store(true, Ordering::Release);
        noise.join().unwrap();
        window.join().unwrap();
    }
}
