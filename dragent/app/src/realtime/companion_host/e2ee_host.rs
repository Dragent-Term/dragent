//! Desktop method serving inside the KK channel (docs/design/e2ee.md §2.1
//! F1, F2, F5, F6, §4.3, §4.5, §4.6, §6.4).
//!
//! * JSON `rpc-request` / `rpc-subscribe` / `rpc-unsubscribe` inside the
//!   channel (today's `rpc-*` envelope shapes, answered by the desktop).
//! * `TERM` for live terminal output (desktop-minted `u32` handles bound
//!   to phone key + lease).
//! * Bounded `part` protocol for seeds / screens / large replies.
//! * §4.6 resume: drain the old channel through `last_sent_ctr` before any
//!   new-channel DATA; `input_lost` + wait for `input_lost_ack`.
//! * Discard unwritten input on `protocol_error` and on revocation
//!   (including server-reported revocations).
//! * `relay-host-auth` keeps its in-band token and adds `e2e:1` (see
//!   [`super::HOST_AUTH_E2EE_MARKER`]); [`super::send_host_notify`] queues
//!   `host-notify` for E9a.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde_json::{json, Value};

use dragent_e2ee::channel::resume::{
    GateAction, HelloResume, OldChannel, RecordClass, ResumeGate, ResumeLedger,
};
use dragent_e2ee::codec::ctrl::Ctrl;
use dragent_e2ee::codec::part::{
    self, PartBegin, PartSession, Purpose as PartPurpose,
};
use dragent_e2ee::codec::record::MsgType;
use dragent_e2ee::codec::term::TermHead;
use dragent_e2ee::{ChannelId, Id};

use super::super::e2e_channel::{
    ChannelEnd, E2eEndpoint, E2eEvent, EndpointConfig, ProtocolFault,
};
use super::super::e2e_store::E2eDesktop;
use super::{Core, Failure, Owner, Route};
use super::super::desktop_catalog::AccountKey;
use super::*;

/// RPC list pagination (§4.5).
pub const LIST_DEFAULT: usize = 50;
pub const LIST_MAX: usize = 200;
/// Largest terminal input write (matches plaintext `MAX_INPUT`).
pub const MAX_INPUT_BYTES: usize = 16 * 1024;
/// Largest safe integer on the wire (`2^53 - 1`).
pub const MAX_SAFE: u64 = (1 << 53) - 1;
/// Handle lease (24 h, mirrors `MAX_LEASE_MS`).
pub const HANDLE_LEASE_MS: u64 = 24 * 60 * 60 * 1000;
/// Largest `tabs.create` / `workspace.newTab` workspace id (matches host).
pub const MAX_WS_ID: usize = 64;

fn limit(take: Option<u64>) -> Result<usize, Failure> {
    match take {
        None | Some(0) => Ok(LIST_DEFAULT),
        Some(n) if n <= LIST_MAX as u64 => Ok(n as usize),
        Some(_) => Err(Failure::Invalid),
    }
}

fn parse_limit(v: &Value) -> Result<usize, Failure> {
    match v {
        Value::Null => Ok(LIST_DEFAULT),
        Value::Number(n) => {
            let n = n.as_u64().ok_or(Failure::Invalid)?;
            limit(Some(n))
        }
        _ => Err(Failure::Invalid),
    }
}

mod host;
mod jobs;
mod provider;
mod tabs;
mod term;

#[cfg(test)]
mod tests_a;
#[cfg(test)]
mod tests_b;

pub(crate) use host::*;
pub(crate) use jobs::*;
pub(crate) use provider::*;
pub(crate) use tabs::*;
pub(crate) use term::*;
#[cfg(test)]
pub(crate) use tests_a::*;
#[cfg(test)]
pub(crate) use tests_b::*;

// -----------------------------------------------------------------------
// Handles, channels, resume
// -----------------------------------------------------------------------

#[derive(Clone)]
struct TermHandle {
    route: Route,
    phone: Id,
    expires_at: u64,
    seq: u64,
}

#[derive(Debug)]
struct HeldRec {
    ctr: u64,
    mtype: MsgType,
    content: Vec<u8>,
}

struct ChanCtx {
    phone: Id,
    owner: Owner,
    gate: Option<ResumeGate<HeldRec>>,
    parts: HashMap<String, PartSession>,
}

/// One live terminal tail feeding TERM records on one channel.
struct TermStream {
    gen: u64,
    stop: Arc<AtomicBool>,
    /// Re-seeds after a gap in the daemon's ring (bounded).
    restarts: u8,
}

/// A phone's `catalog` stream on one channel (§2.1 F4, live part).
struct CatalogSub {
    seq: u64,
    hash: u64,
}

/// A request being answered on a worker thread.
struct Job {
    chan: ChannelId,
    id: Value,
    method: String,
    started_ms: u64,
    result: std::sync::mpsc::Receiver<Result<Value, Failure>>,
}

/// Slow requests running at once; more are refused, not queued.
const MAX_JOBS: usize = 6;
/// A job that hasn't answered by now is reported unavailable.
const JOB_DEADLINE_MS: u64 = 20_000;

/// One phone's live view of a built-in agent tab's conversation.
struct AgentSub {
    pane: uuid::Uuid,
    seq: u64,
    sent: super::super::phone_agent::Sent,
}

/// How often live agent conversations are checked for changes.
pub const AGENT_POLL_MS: u64 = 120;

/// What a terminal reader thread hands back to the socket loop. The loop
/// passes it to [`E2eeHost::on_term_event`], which seals it as TERM.
pub struct TermEvent {
    chan: ChannelId,
    phone: Id,
    handle: u32,
    gen: u64,
    kind: TermEventKind,
}

enum TermEventKind {
    Chunk(super::TerminalChunk),
    /// The reader stopped: `"exited"`, `"gap"` (re-seed) or `"failed"`.
    End(&'static str),
}

/// Sends the daemon's output to the socket loop. Bounded; a reader
/// waits for room and gives up as soon as its stream is stopped.
pub type TermSink = async_channel::Sender<TermEvent>;

/// The live catalog snapshot `{catalog, machine}` for an account, or
/// `None` when this desktop has published nothing for it.
pub type CatalogSource = Arc<dyn Fn(&AccountKey) -> Option<Value> + Send + Sync>;

/// The sidebar-project allowlist for an account (`None`: nothing shared).
pub type AllowlistSource = Arc<dyn Fn(&AccountKey) -> Option<HashSet<String>> + Send + Sync>;

/// How often a `catalog` stream re-reads the catalog (as the plaintext
/// relay did).
pub const CATALOG_POLL_MS: u64 = 2_000;
/// Re-seeds allowed per terminal stream after daemon-ring gaps.
const MAX_TERM_RESTARTS: u8 = 4;
/// Largest TERM data per record (under the 64 KiB record body).
const TERM_CHUNK: usize = 60_000;

/// Desktop method serving inside the channel. Owns the endpoint plus the
/// §4.6 gates/ledgers, the desktop-minted `u32` handles and the open
/// `part` sessions. The caller owns the socket: feed it binary frames via
/// [`Self::on_frame`] / [`Self::poll`] and write the returned frames.
pub struct E2eeHost {
    core: Arc<Core>,
    endpoint: E2eEndpoint,
    account: Id,
    ledgers: HashMap<Id, ResumeLedger>,
    chans: HashMap<ChannelId, ChanCtx>,
    /// (phone, handle) → terminal binding.
    handles: HashMap<(Id, u32), TermHandle>,
    next_handle: HashMap<Id, u32>,
    provider: Arc<dyn ProviderRunner>,
    now_wall: Arc<dyn Fn() -> u64 + Send + Sync>,
    /// Live terminal tails, by (channel, handle).
    term_streams: HashMap<(ChannelId, u32), TermStream>,
    /// Handles released because the desktop took their terminal back.
    taken: HashSet<(Id, u32)>,
    /// The phone-control generation last acted on.
    control_gen: u64,
    term_sink: Option<TermSink>,
    next_stream_gen: u64,
    catalog_source: CatalogSource,
    catalog_subs: HashMap<ChannelId, CatalogSub>,
    catalog_checked_ms: Option<u64>,
    /// Slow requests (git) running off this thread; answered in `poll`.
    jobs: Vec<Job>,
    /// Live agent conversations, by (channel, catalog wire tab id).
    agent_subs: HashMap<(ChannelId, u64), AgentSub>,
    agents_checked_ms: Option<u64>,
    allowlist_source: AllowlistSource,
    /// Called when the set of phones the catalog is sealed for changes
    /// (a pairing committed, a phone rotated its key).
    recipients_changed: Arc<dyn Fn() + Send + Sync>,
}

/// The `error` of an `rpc-reply` inside the channel. Decrypted payloads
/// keep today's shapes (§13): the plaintext relay answered
/// `{message, loginRequired}` and the phone's readers depend on both.
/// `code` (`invalid` / `unavailable` / `gone`) rides along as an extra
/// field. Terminal methods keep the plaintext relay's terminal wording.
pub(crate) fn error_payload(method: &str, failure: Failure) -> Value {
    let terminal = method.starts_with("terminal.")
        || matches!(
            method,
            "tabs.attach"
                | "tabs.read"
                | "tabs.screen"
                | "tabs.input"
                | "tabs.resize"
                | "tabs.detach"
                | "tabs.subscribe"
                | "tabs.unsubscribe"
        );
    let message = match (terminal, failure) {
        (true, Failure::Invalid) => "the terminal request is invalid",
        (true, Failure::Gone) => "this terminal attachment is no longer available",
        (true, Failure::Unavailable) => "connect the desktop to use this terminal",
        (false, Failure::Invalid) => "The request is invalid.",
        (false, Failure::Gone) => "That is no longer available on this desktop.",
        (false, Failure::Unavailable) => "The desktop couldn't do that right now.",
        (_, Failure::DesktopInControl) => "Your desktop is using this terminal.",
        (_, Failure::Waking) => "Waking the agent on your desktop…",
    };
    json!({"message": message, "loginRequired": false, "code": failure.code()})
}

/// CLOSE `unknown_peer` for a channel whose phone just lost access
/// (§6.4, §6.6). The endpoint already zeroised it; this unauthenticated
/// hint lets the relay drop the route and the phone reconnect at once,
/// where its handshake is refused ("isn't paired any more", §9).
fn close_unknown_peer(chan: ChannelId) -> Vec<u8> {
    use dragent_e2ee::codec::header::{CloseReason, Head, Kind};
    let reason = [CloseReason::UnknownPeer.byte()];
    let mut out = Vec::new();
    let _ = Head {
        kind: Kind::Close,
        step: 0,
        purpose: None,
        chan,
        peer: None,
        ctr: 0,
        body: &reason,
    }
    .encode(&mut out);
    out
}

/// Which tail a reader thread feeds.
#[derive(Clone, Copy)]
struct TermEventKey {
    chan: ChannelId,
    phone: Id,
    handle: u32,
    gen: u64,
}

/// Follow a terminal from `offset` on a reader thread. Output goes to
/// `sink` in order; a gap in the daemon's ring ends the reader with
/// `"gap"` (the host re-seeds). The reader stops promptly once `stop` is
/// set, even when the sink is full (it never blocks on a dead loop).
fn spawn_term_reader(
    sink: TermSink,
    key: TermEventKey,
    authority: Arc<dyn super::TerminalAuthority>,
    offset: u64,
    stop: Arc<AtomicBool>,
) {
    let send = move |kind: TermEventKind, sink: &TermSink, stop: &AtomicBool| -> bool {
        let mut ev = TermEvent {
            chan: key.chan,
            phone: key.phone,
            handle: key.handle,
            gen: key.gen,
            kind,
        };
        loop {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            match sink.try_send(ev) {
                Ok(()) => return true,
                Err(async_channel::TrySendError::Full(back)) => {
                    ev = back;
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(async_channel::TrySendError::Closed(_)) => return false,
            }
        }
    };
    let _ = std::thread::Builder::new()
        .name("companion-e2ee-term".into())
        .spawn(move || {
            let mut next = offset;
            let mut reason = "failed";
            let result = authority.stream(
                offset,
                Box::new(|chunk| {
                    if stop.load(Ordering::Acquire) {
                        return false;
                    }
                    if chunk.base != next || chunk.total < next {
                        reason = "gap";
                        return false;
                    }
                    next += chunk.data.len() as u64;
                    if chunk.data.is_empty() && chunk.exit_code.is_none() {
                        return true;
                    }
                    let alive = chunk.exit_code.is_none();
                    if !send(TermEventKind::Chunk(chunk), &sink, &stop) {
                        return false;
                    }
                    if !alive {
                        reason = "exited";
                    }
                    alive
                }),
            );
            if result.is_err() && reason != "gap" {
                reason = "failed";
            }
            let _ = send(TermEventKind::End(reason), &sink, &stop);
        });
}

/// Parse a server-reported revocation device id (canonical UUID string).
pub fn parse_reported_phone(id: &str) -> Result<Id, &'static str> {
    Id::parse(id).map_err(|_| "invalid phone")
}
