use super::*;

/// The kinds of tab a phone can open, as in the desktop's new-tab menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewTabKind {
    Terminal,
    Browser,
    DragentCli,
}
impl NewTabKind {
    pub(super) fn parse(value: &str) -> Option<Self> {
        match value {
            "terminal" => Some(Self::Terminal),
            "browser" => Some(Self::Browser),
            "dragent_cli" => Some(Self::DragentCli),
            _ => None,
        }
    }
}

/// A phone asked a window to open a tab in one of its workspaces. Done on
/// the UI thread, which answers once on `reply` with the new pane-tab's
/// local id (the window's own tab id, before the wire mapping).
pub(crate) struct NewTabRequest {
    pub account: AccountKey,
    pub workspace_id: usize,
    pub kind: NewTabKind,
    reply: std::sync::mpsc::SyncSender<Result<u64, Failure>>,
}
impl NewTabRequest {
    pub(crate) fn answer(self, result: Result<u64, Failure>) {
        let _ = self.reply.try_send(result);
    }
}

pub(super) trait TabOpener: Send + Sync {
    fn open(
        &self,
        account: &AccountKey,
        workspace_id: usize,
        kind: NewTabKind,
    ) -> Result<u64, Failure>;
    /// False once the window's stream is gone (window closed).
    fn live(&self) -> bool {
        true
    }
}
/// How long a phone's request may wait for the window's UI thread. Under the
/// job deadline, so the reply still goes out.
pub(super) const OPEN_WAIT: Duration = Duration::from_secs(8);
pub(super) struct WindowOpener {
    pub(super) requests: async_channel::Sender<NewTabRequest>,
}
impl TabOpener for WindowOpener {
    fn live(&self) -> bool {
        !self.requests.is_closed()
    }
    fn open(
        &self,
        account: &AccountKey,
        workspace_id: usize,
        kind: NewTabKind,
    ) -> Result<u64, Failure> {
        let (reply, answer) = std::sync::mpsc::sync_channel(1);
        self.requests
            .try_send(NewTabRequest {
                account: account.clone(),
                workspace_id,
                kind,
                reply,
            })
            .map_err(|_| Failure::Unavailable)?;
        answer
            .recv_timeout(OPEN_WAIT)
            .map_err(|_| Failure::Unavailable)?
    }
}

/// A window starts taking phones' "open a tab" requests (one stream per
/// window, so a request reaches the window that owns the workspace).
pub(crate) fn new_tab_requests(contributor: String) -> async_channel::Receiver<NewTabRequest> {
    let (requests, receiver) = async_channel::bounded(8);
    let core = core();
    let mut openers = core.openers.lock().unwrap_or_else(|e| e.into_inner());
    // Closed windows' streams are gone; drop their entries as new ones come.
    openers.retain(|_, opener| opener.live());
    openers.insert(contributor, Arc::new(WindowOpener { requests }));
    receiver
}

/// A phone's action on one of a window's browser tabs: a browser tool and
/// its arguments, run on the window's UI thread, which answers on `reply`.
pub(crate) struct BrowserRequest {
    pub account: AccountKey,
    /// The window's own id of the browser's pane-tab.
    pub tab_id: u64,
    pub tool: String,
    pub arguments: Value,
    /// Who is using the tab, for the desktop's cover.
    pub phone_name: String,
    /// The phone just opened the tab: lifts an earlier take-back.
    pub claim: bool,
    /// Puts the page back as it was after a capture. Runs even when the
    /// desktop has taken the tab back, and doesn't count as the phone using it.
    pub cleanup: bool,
    /// The phone's mobile view: lay the page out at this size, in points.
    pub viewport: Option<(f32, f32)>,
    pub(super) reply: std::sync::mpsc::SyncSender<Result<String, String>>,
}
impl BrowserRequest {
    /// The one-shot answer, safe to call from any thread.
    pub(crate) fn replier(&self) -> Box<dyn FnOnce(Result<String, String>) + Send> {
        let reply = self.reply.clone();
        Box::new(move |result| {
            let _ = reply.try_send(result);
        })
    }
}

/// A window starts taking phones' browser actions (one stream per window).
pub(crate) fn browser_requests(contributor: String) -> async_channel::Receiver<BrowserRequest> {
    let (requests, receiver) = async_channel::bounded(16);
    let core = core();
    let mut browsers = core.browsers.lock().unwrap_or_else(|e| e.into_inner());
    browsers.retain(|_, sender| !sender.is_closed());
    browsers.insert(contributor, requests);
    receiver
}

/// A phone asked a window to delete one of its workspaces, after the
/// checks (agents at work, uncommitted changes) passed or the person chose
/// to delete anyway. Done on the UI thread, as confirming the desktop's own
/// close dialog does; answers once on `reply`.
pub(crate) struct DeleteWorkspaceRequest {
    pub account: AccountKey,
    /// The window's own id of the workspace.
    pub workspace_id: usize,
    /// Its folder, as the checks saw it: the window refuses if it changed.
    pub root: std::path::PathBuf,
    pub(super) reply: std::sync::mpsc::SyncSender<Result<(), Failure>>,
}
impl DeleteWorkspaceRequest {
    pub(crate) fn answer(self, result: Result<(), Failure>) {
        let _ = self.reply.try_send(result);
    }
}

/// A window starts taking phones' requests to delete its workspaces.
pub(crate) fn delete_workspace_requests(
    contributor: String,
) -> async_channel::Receiver<DeleteWorkspaceRequest> {
    delete_workspace_requests_for(&core(), &contributor)
}

pub(super) fn delete_workspace_requests_for(
    core: &Core,
    contributor: &str,
) -> async_channel::Receiver<DeleteWorkspaceRequest> {
    let (requests, receiver) = async_channel::bounded(4);
    let mut deleters = core.deleters.lock().unwrap_or_else(|e| e.into_inner());
    deleters.retain(|_, sender| !sender.is_closed());
    deleters.insert(contributor.to_string(), requests);
    receiver
}

/// A window starts taking phones' requests to wake its sleeping agents.
pub(crate) fn wake_requests(contributor: String) -> async_channel::Receiver<u64> {
    let (requests, receiver) = async_channel::bounded(4);
    let core = core();
    let mut wakers = core.wakers.lock().unwrap_or_else(|e| e.into_inner());
    wakers.retain(|_, sender| !sender.is_closed());
    wakers.insert(contributor, requests);
    receiver
}

/// What a phone looked at: an agent's pane (its conversation), or a tab's
/// terminal by its host session id (attaching to it).
#[derive(Clone, Debug)]
pub(crate) enum PhoneSaw {
    Pane(uuid::Uuid),
    Terminal(String),
}

/// A window starts hearing which of its tabs a phone looked at.
pub(crate) fn seen_requests(contributor: String) -> async_channel::Receiver<PhoneSaw> {
    let (requests, receiver) = async_channel::bounded(16);
    let core = core();
    let mut seers = core.seers.lock().unwrap_or_else(|e| e.into_inner());
    seers.retain(|_, sender| !sender.is_closed());
    seers.insert(contributor, requests);
    receiver
}

/// The window's tabs whose agent is asleep (catalog wire tab ids), noted
/// right after its terminal routes.
pub(crate) fn note_sleeping(contributor: &str, account: &AccountKey, tabs: HashSet<u64>) {
    core()
        .registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .note_sleeping(contributor, account, tabs);
}

/// How long one step of a browser action may take on the desktop. Steps
/// answer at once (they never wait for a page to load); this only bounds a
/// page that went away mid-step.
pub(super) const BROWSER_WAIT: Duration = Duration::from_secs(4);

pub(crate) fn note_removed(contributor: &str) {
    super::companion_coordination::note_removed(contributor);
    let core = core();
    core.registry
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retire(contributor);
    core.wake.notify_all();
}
/// One queued `host-notify` envelope for the relay's push intake (§8 step 2).
/// Validated at enqueue time; the relay drops invalid intake without failing
/// the socket, and blob failures surface as the placeholder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HostNotify {
    pub(super) phone_id: String,
    pub(super) blob: String,
}

static NOTIFY_QUEUE: OnceLock<Mutex<VecDeque<HostNotify>>> = OnceLock::new();

fn notify_queue() -> &'static Mutex<VecDeque<HostNotify>> {
    NOTIFY_QUEUE.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// Build `relay-host-auth` (§10, H2): the token stays in-band inside the
/// first socket message and `e2e:1` marks the cut-over build. No URL token.
pub(crate) fn host_auth_json(token: &str, device_id: &str, expected_user_id: &str) -> Value {
    json!({"type":"relay-host-auth","v":1,"e2e":HOST_AUTH_E2EE_MARKER,"access_token":token,"device_id":device_id,"expected_user_id":expected_user_id})
}

/// Longest `phone_id` accepted on `host-notify` (a device id string).
const MAX_NOTIFY_PHONE_ID: usize = 128;
/// Exact sealed push size as base64url (§8: 1,120 bytes seal → 1,494 chars).
const NOTIFY_BLOB_CHARS: usize = 1494;

fn valid_notify_phone_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_NOTIFY_PHONE_ID
        && id.bytes().all(|b| b >= 32 && b != 127)
        && !id.contains('\0')
}

fn valid_notify_blob(blob: &str) -> bool {
    if blob.len() != NOTIFY_BLOB_CHARS {
        return false;
    }
    blob.bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Sealed pushes waiting for the host socket. Beyond this the oldest is
/// dropped (a push that old is stale; the phone reconciles on open, §8).
const MAX_QUEUED_NOTIFIES: usize = 64;

/// Queue a `host-notify {phone, blob}` envelope for E9a's push sealing (§8).
/// The host socket sends it as a text frame; the relay validates the opaque
/// blob and hands it to the push dispatcher. Invalid intake never fails the
/// socket (the relay counts and drops it).
///
/// How to call it (E9a, from `realtime/e2e_notify.rs`):
/// `crate::realtime::companion_host::send_host_notify(&phone_id, &blob)`,
/// where `phone_id` is the paired phone's canonical device id and `blob` is
/// the 1,120-byte Noise `X` seal as base64url without padding (1,494
/// characters). It never blocks: the envelope is queued and the live host
/// loop (`e2ee_live`) sends it once its socket is admitted, in order, as its
/// own text frame — never through a channel and never with plaintext. While
/// the desktop is offline at most [`MAX_QUEUED_NOTIFIES`] wait (oldest
/// dropped).
///
/// Returns `Err` without queueing when the phone id or blob is malformed.
pub fn send_host_notify(phone_id: &str, blob: &str) -> Result<(), &'static str> {
    if !valid_notify_phone_id(phone_id) {
        return Err("invalid phone id");
    }
    if !valid_notify_blob(blob) {
        return Err("invalid blob");
    }
    let mut queue = notify_queue().lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() >= MAX_QUEUED_NOTIFIES {
        queue.pop_front();
    }
    queue.push_back(HostNotify {
        phone_id: phone_id.to_string(),
        blob: blob.to_string(),
    });
    Ok(())
}

pub(super) fn take_queued_notifies() -> Vec<HostNotify> {
    notify_queue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .collect()
}

#[cfg(all(test, not(feature = "e2ee")))]
pub(crate) fn queued_notifies_for_test() -> Vec<(String, String)> {
    take_queued_notifies()
        .into_iter()
        .map(|n| (n.phone_id, n.blob))
        .collect()
}

pub(crate) fn note_signed_out(contributor: &str) {
    note_removed(contributor);
}
