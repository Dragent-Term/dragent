//! The live phone path (docs/design/e2ee.md §4.2, §6.2–§6.4, §6.6, §8,
//! §9, §10).
//!
//! With the `e2ee` feature the desktop's host socket (`/v1/relay/host`)
//! is driven only by [`E2eeHost`]: binary frames go to the channel
//! endpoint, replies, TERM records and parts leave only through the
//! channel seal, and `host-notify` blobs leave as their own text frame.
//! The plaintext `host-request` handlers are not compiled with the
//! feature, so a plaintext request from the relay is ignored, never
//! served. The only other text frames the desktop writes are the
//! content-free `relay-host-auth` and `relay-ping` (§4.1).
//!
//! **Fail closed (§6.1, §9).** If the keychain or the pin store can't be
//! opened, the phone path never starts: no host socket is dialled, and
//! there is no plaintext fallback. [`status`] says why (E3a's
//! `OpenError` text, which Settings → Mobile shows).
//!
//! ## Host API
//!
//! Reachable from the app (call these off the UI thread: they wait for
//! the host's state lock, which a request being served may hold):
//!
//! - [`begin_pairing`]: registers a fresh pairing secret `P` with the
//!   live endpoint and returns what the v2 QR / link carries (`d`, `k`,
//!   `p`). `P` is wiped when the pairing commits, when it is cancelled or
//!   replaced, after three failures, or after 10 minutes.
//! - [`cancel_pairing`]: wipe `P` and any tentative record now.
//! - [`revoke_phone`]: §6.4 — the local pin is removed and tombstoned
//!   first, then every channel with the phone is closed and zeroised,
//!   unwritten input is discarded, handles and streams are released, and
//!   the catalog is re-sealed without it. Call the server's
//!   `DELETE /v1/companion/devices/{id}` only after this returns.
//! - [`reset_keys`]: §6.6 compromise recovery.
//! - [`super::send_host_notify`]`(phone_id, blob)`: queue one sealed
//!   push (§8) for the relay's push intake; the socket loop sends it as a
//!   `host-notify` text frame once the socket is admitted (E9a calls this
//!   from `realtime/e2e_notify.rs`).

use std::collections::VecDeque;
use std::fmt;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use dragent_e2ee::zeroize::Zeroizing;
use dragent_e2ee::{ChannelId, Id};
use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use super::super::desktop_catalog::AccountKey;
use super::super::e2e_store::{E2eDesktop, OpenError};
use super::e2ee_host::{AllowlistSource, CatalogSource, E2eeHost, TermEvent, TermSink};
use super::{Core, Owner, DEADLINE, HEARTBEAT, POLL, STALE};

/// Capabilities the desktop announces in HS2.
pub(crate) const HOST_CAPS: &[&str] = &["term"];
/// Reader → loop queue for terminal output.
const TERM_QUEUE: usize = 256;
/// TERM events sealed per loop pass (the rest wait for the next pass).
const TERM_EVENTS_PER_PASS: usize = 64;
/// Frames produced by Settings calls (CLOSE on revoke) waiting for the
/// socket. Anything beyond is for channels that are gone anyway.
const MAX_OUTBOX: usize = 1024;
/// Largest text frame the relay sends the desktop (control only).
const MAX_TEXT: usize = 16 * 1024;

/// Why a Settings call could not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PhoneAccessError {
    /// Phone access is off on this computer (§9: no secure key store,
    /// unreadable records). The text is what Settings shows.
    Off(String),
    /// Nobody is signed in on this desktop (or the account id is not a
    /// canonical id).
    SignedOut,
    /// Randomness or the channel setup failed.
    Unavailable,
    /// Not a canonical phone device id.
    InvalidPhone,
    /// The pin store couldn't be written. A revocation still holds in
    /// memory (fail closed).
    Store(String),
}

impl fmt::Display for PhoneAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PhoneAccessError::Off(m) => f.write_str(m),
            PhoneAccessError::SignedOut => f.write_str(&crate::i18n::translate_static(
                "realtime.phone-access.sign-in",
                "Sign in to pair a phone.",
            )),
            PhoneAccessError::Unavailable => {
                f.write_str(&crate::i18n::translate_static(
                    "realtime.phone-access.unavailable",
                    "Couldn't start a secure pairing. Try again.",
                ))
            }
            PhoneAccessError::InvalidPhone => f.write_str(&crate::i18n::translate_static(
                "realtime.phone-access.invalid-phone",
                "That phone's id isn't valid.",
            )),
            PhoneAccessError::Store(e) => {
                write!(
                    f,
                    "{}",
                    crate::i18n::translate_fmt(
                        "realtime.phone-access.store",
                        "Couldn't save this computer's phone security records: {error}",
                        &[("error", e)],
                    )
                )
            }
        }
    }
}

/// The §9 text when the E2EE state can't be opened.
pub(crate) fn off_message(error: &OpenError) -> String {
    crate::i18n::translate_fmt(
        "realtime.phone-access.off",
        "Phone access is off on this computer: {error}",
        &[("error", &error.to_string())],
    )
}

/// What the v2 pairing QR / link carries besides the code and gateway
/// (§6.2 step 3). The secret is wiped on drop and never printed.
pub(crate) struct PairingLink {
    /// `d`: this desktop's id.
    pub desktop_id: String,
    /// `k`: the identity public key, base64url.
    pub key_b64: String,
    secret_b64: Zeroizing<String>,
}

impl PairingLink {
    /// `p`: the pairing secret, base64url. Put it only in the QR / link.
    pub fn secret_b64(&self) -> &str {
        &self.secret_b64
    }
}

impl fmt::Debug for PairingLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingLink")
            .field("desktop_id", &self.desktop_id)
            .field("key_b64", &self.key_b64)
            .finish_non_exhaustive()
    }
}

/// Whether the phone path is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    /// Not opened yet.
    Starting,
    /// Fail closed: the phone path is off, and why.
    Off(String),
    /// The E2EE state is open; the host socket is (re)connecting or up.
    Ready,
}

/// Socket streams whose read timeout the loop can shorten while
/// terminal output is flowing.
pub(crate) trait ReadTimeout {
    fn set_poll_timeout(&mut self, timeout: Duration);
}

/// How long one send may block. Without it, a connection whose network
/// path died blocks a send until the system gives up on TCP (minutes):
/// the relay has long dropped this desktop, so a phone pairing or
/// reconnecting then is told it's unavailable, while this side still
/// thinks it's connected. A timed-out send ends the socket; it reconnects.
pub(crate) const SEND_LIMIT: Duration = Duration::from_secs(10);

impl ReadTimeout for TcpStream {
    fn set_poll_timeout(&mut self, timeout: Duration) {
        let _ = TcpStream::set_read_timeout(self, Some(timeout));
        let _ = TcpStream::set_write_timeout(self, Some(SEND_LIMIT));
    }
}

impl ReadTimeout for tungstenite::stream::MaybeTlsStream<TcpStream> {
    fn set_poll_timeout(&mut self, timeout: Duration) {
        match self {
            tungstenite::stream::MaybeTlsStream::Rustls(s) => {
                let _ = s.get_mut().set_read_timeout(Some(timeout));
                let _ = s.get_mut().set_write_timeout(Some(SEND_LIMIT));
            }
            tungstenite::stream::MaybeTlsStream::Plain(s) => {
                let _ = s.set_read_timeout(Some(timeout));
                let _ = s.set_write_timeout(Some(SEND_LIMIT));
            }
            _ => {}
        }
    }
}

type OpenDesktop = Arc<dyn Fn() -> Result<Arc<E2eDesktop>, OpenError> + Send + Sync>;

struct Slot {
    account: AccountKey,
    host: E2eeHost,
}

/// The live phone path: one [`E2eeHost`] per signed-in account, kept
/// across host-socket reconnects (a live pairing secret survives a
/// reconnect; channels don't).
pub(crate) struct Live {
    core: Arc<Core>,
    open_desktop: OpenDesktop,
    desktop_name: String,
    catalog_source: CatalogSource,
    allowlist_source: Option<AllowlistSource>,
    recipients_changed: Arc<dyn Fn() + Send + Sync>,
    /// The companion host's state lock (§6.4 runs under it).
    slot: Mutex<Option<Slot>>,
    outbox: Mutex<VecDeque<Vec<u8>>>,
    term_tx: TermSink,
    term_rx: async_channel::Receiver<TermEvent>,
    epoch: Instant,
    status: Mutex<Status>,
}

impl Live {
    pub(crate) fn new(
        core: Arc<Core>,
        open_desktop: OpenDesktop,
        desktop_name: String,
        catalog_source: CatalogSource,
        recipients_changed: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (term_tx, term_rx) = async_channel::bounded(TERM_QUEUE);
        Self {
            core,
            open_desktop,
            desktop_name,
            catalog_source,
            allowlist_source: None,
            recipients_changed,
            slot: Mutex::new(None),
            outbox: Mutex::new(VecDeque::new()),
            term_tx,
            term_rx,
            epoch: Instant::now(),
            status: Mutex::new(Status::Starting),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_allowlist_source(mut self, source: AllowlistSource) -> Self {
        self.allowlist_source = Some(source);
        self
    }

    /// Monotonic milliseconds for the endpoint's timers (never 0).
    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64 + 1
    }

    fn lock_slot(&self) -> MutexGuard<'_, Option<Slot>> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn status(&self) -> Status {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_status(&self, status: Status) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }

    /// The opened E2EE state, or the §9 reason phone access is off.
    fn desktop(&self) -> Result<Arc<E2eDesktop>, PhoneAccessError> {
        match (self.open_desktop)() {
            Ok(d) => {
                self.set_status(Status::Ready);
                Ok(d)
            }
            Err(e) => {
                let message = off_message(&e);
                self.set_status(Status::Off(message.clone()));
                Err(PhoneAccessError::Off(message))
            }
        }
    }

    /// This account's host, created on first use and replaced when the
    /// signed-in account changes (the old one's channels and streams
    /// end; nothing is rebound to another account).
    fn host_for<'a>(
        &self,
        slot: &'a mut Option<Slot>,
        owner: &Owner,
    ) -> Result<&'a mut E2eeHost, PhoneAccessError> {
        let desktop = self.desktop()?;
        let account = Id::parse(&owner.account.user_id).map_err(|_| PhoneAccessError::SignedOut)?;
        if slot.as_ref().is_some_and(|s| s.account != owner.account) {
            if let Some(mut old) = slot.take() {
                old.host.stop_all_streams();
                let _ = old.host.cancel_pairing();
                let _ = old.host.on_socket_lost();
            }
        }
        if slot.is_none() {
            let mut host = E2eeHost::new(
                self.core.clone(),
                desktop,
                account,
                self.desktop_name.clone(),
                HOST_CAPS.iter().map(|c| c.to_string()).collect(),
            )
            .map_err(|_| PhoneAccessError::Unavailable)?
            .with_term_sink(self.term_tx.clone())
            .with_catalog_source(self.catalog_source.clone())
            .with_recipients_changed(self.recipients_changed.clone());
            if let Some(source) = &self.allowlist_source {
                host = host.with_allowlist_source(source.clone());
            }
            *slot = Some(Slot {
                account: owner.account.clone(),
                host,
            });
        }
        Ok(&mut slot.as_mut().expect("slot filled above").host)
    }

    /// Frames from Settings calls go out on the next loop pass.
    fn queue(&self, frames: Vec<Vec<u8>>) {
        if frames.is_empty() {
            return;
        }
        let mut outbox = self.outbox.lock().unwrap_or_else(|e| e.into_inner());
        for f in frames {
            if outbox.len() >= MAX_OUTBOX {
                outbox.pop_front();
            }
            outbox.push_back(f);
        }
    }

    // -- Settings → Mobile ---------------------------------------------

    /// See the module docs.
    pub(crate) fn begin_pairing(&self) -> Result<PairingLink, PhoneAccessError> {
        let owner = self.core.current().ok_or(PhoneAccessError::SignedOut)?;
        let now = self.now_ms();
        let mut slot = self.lock_slot();
        let host = self.host_for(&mut slot, &owner)?;
        let (qr, sends) = host
            .begin_pairing(now)
            .map_err(|_| PhoneAccessError::Unavailable)?;
        drop(slot);
        self.queue(sends);
        Ok(PairingLink {
            desktop_id: qr.desktop.to_string(),
            key_b64: qr.key_b64(),
            secret_b64: qr.secret_b64(),
        })
    }

    /// See the module docs.
    pub(crate) fn cancel_pairing(&self) {
        let sends = match self.lock_slot().as_mut() {
            Some(s) => s.host.cancel_pairing(),
            None => Vec::new(),
        };
        self.queue(sends);
    }

    /// See the module docs. `phone_id` is the server's device id.
    pub(crate) fn revoke_phone(&self, phone_id: &str) -> Result<(), PhoneAccessError> {
        let phone = Id::parse(&phone_id.trim().to_ascii_lowercase())
            .map_err(|_| PhoneAccessError::InvalidPhone)?;
        let desktop = self.desktop()?;
        let result = {
            let mut slot = self.lock_slot();
            match slot.as_mut() {
                Some(s) => {
                    let (result, sends) = s.host.revoke_phone_checked(&phone);
                    self.queue(sends);
                    result.map(|_| ())
                }
                // No live host (signed out or never connected): the pin
                // store is still the authority.
                None => desktop
                    .store()
                    .revoke(&phone, super::super::e2e_store::wall_ms())
                    .map(|_| ()),
            }
        };
        // §6.4 step 3: re-seal the catalog without the phone.
        (self.recipients_changed)();
        result.map_err(|e| PhoneAccessError::Store(e.to_string()))
    }

    /// See the module docs. Returns how many phones were removed.
    pub(crate) fn reset_keys(&self) -> Result<usize, PhoneAccessError> {
        let desktop = self.desktop()?;
        let result = {
            let mut slot = self.lock_slot();
            match slot.as_mut() {
                Some(s) => {
                    let (result, sends) = s.host.reset_keys();
                    self.queue(sends);
                    result
                }
                None => desktop.reset_keys(super::super::e2e_store::wall_ms()),
            }
        };
        (self.recipients_changed)();
        result
            .map(|removed| removed.len())
            .map_err(|e| PhoneAccessError::Store(e.to_string()))
    }

    // -- the host socket -----------------------------------------------

    /// The reconnecting host-socket loop. `dial` opens a socket for the
    /// owner and returns it with the `relay-host-auth` frame to send
    /// first; `signed_in` says whether credentials are still held.
    /// Returns only when `stop` is set.
    pub(crate) fn run_loop<S, D>(
        &self,
        stop: &AtomicBool,
        mut dial: D,
        signed_in: &dyn Fn() -> bool,
    ) where
        S: Read + Write + ReadTimeout,
        D: FnMut(&Owner) -> Option<(WebSocket<S>, String)>,
    {
        // Fail closed: without the E2EE state the phone path never
        // starts. No socket is dialled, so the plaintext host can't be
        // reached either.
        loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            match self.desktop() {
                Ok(_) => break,
                Err(_) => self.core.pause(Duration::from_millis(500)),
            }
        }
        let mut backoff = Duration::from_millis(500);
        loop {
            if stop.load(Ordering::Acquire) {
                return;
            }
            let Some(owner) = self.core.current() else {
                self.core.pause(Duration::from_millis(500));
                continue;
            };
            if !signed_in() {
                self.core.pause(Duration::from_millis(500));
                continue;
            }
            let Some((mut socket, auth)) = dial(&owner) else {
                log::warn!(
                    "[e2ee-host] could not reach the relay; retrying in {:?}",
                    backoff
                );
                self.core.pause(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
                continue;
            };
            if !self.core.is_current(&owner) {
                continue;
            }
            let core = self.core.clone();
            let still = || !stop.load(Ordering::Acquire) && core.is_current(&owner) && signed_in();
            // A napping desktop answers a returning phone late or not
            // at all: stay responsive while a paired phone may call.
            let phones = self
                .desktop()
                .map(|d| !d.store().paired_phones().is_empty())
                .unwrap_or(false);
            let _responsive = phones
                .then(|| crate::realtime::keep_responsive::hold("Dragent is serving your phone"));
            if self.serve(&mut socket, &owner, &auth, &still) {
                backoff = Duration::from_millis(500);
            }
            if self.core.is_current(&owner) {
                self.core.pause(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            } else {
                backoff = Duration::from_millis(500);
            }
        }
    }

    /// Serve one host socket until it ends. Returns whether it was
    /// admitted and lived long enough to reset the reconnect backoff.
    pub(crate) fn serve<S: Read + Write + ReadTimeout>(
        &self,
        socket: &mut WebSocket<S>,
        owner: &Owner,
        auth: &str,
        still: &dyn Fn() -> bool,
    ) -> bool {
        socket.get_mut().set_poll_timeout(POLL);
        // Frames queued for channels of an earlier socket are moot.
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if socket.send(Message::Text(auth.to_string())).is_err() {
            return false;
        }
        let opened = Instant::now();
        let mut admitted = false;
        let mut last_message = Instant::now();
        let mut last_ping = Instant::now();
        let mut fast = false;
        'serve: while still() {
            let mut out: Vec<Vec<u8>> = Vec::new();
            if admitted {
                out.extend(
                    self.outbox
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .drain(..),
                );
                let mut slot = self.lock_slot();
                let Ok(host) = self.host_for(&mut slot, owner) else {
                    // Phone access went off: stop serving at once.
                    break 'serve;
                };
                for _ in 0..TERM_EVENTS_PER_PASS {
                    match self.term_rx.try_recv() {
                        Ok(ev) => out.extend(host.on_term_event(ev)),
                        Err(_) => break,
                    }
                }
                out.extend(host.poll(self.now_ms()));
                fast = host.has_streams();
            }
            for frame in out {
                if socket.send(Message::Binary(frame)).is_err() {
                    break 'serve;
                }
            }
            if admitted {
                for notify in super::take_queued_notifies() {
                    let frame = json!({"type":"host-notify","v":1,"phone_id":notify.phone_id,"blob":notify.blob});
                    if socket.send(Message::Text(frame.to_string())).is_err() {
                        break 'serve;
                    }
                }
            }
            if (!admitted && opened.elapsed() > DEADLINE) || last_message.elapsed() > STALE {
                break;
            }
            if admitted && last_ping.elapsed() >= HEARTBEAT {
                let ping = json!({"type":"relay-ping","v":1}).to_string();
                if socket.send(Message::Text(ping)).is_err() {
                    break;
                }
                last_ping = Instant::now();
            }
            socket
                .get_mut()
                .set_poll_timeout(if fast { Duration::from_millis(2) } else { POLL });
            match socket.read() {
                Ok(Message::Text(text)) => {
                    last_message = Instant::now();
                    if text.len() > MAX_TEXT {
                        break;
                    }
                    let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                        break;
                    };
                    if frame["v"] != 1 {
                        continue;
                    }
                    match frame["type"].as_str().unwrap_or("") {
                        "relay-host-ready" => {
                            admitted = true;
                            log::info!("[e2ee-host] connected: the relay admitted this desktop");
                        }
                        "relay-pong" => {}
                        "relay-error" => {
                            log::warn!(
                                "[e2ee-host] the relay refused this desktop: {}",
                                frame["message"].as_str().unwrap_or("(no message)")
                            );
                            break;
                        }
                        "relay-chan-closed" if admitted => {
                            let Some(chan) = parse_chan(&frame["chan"]) else {
                                continue;
                            };
                            let mut slot = self.lock_slot();
                            let sends = match self.host_for(&mut slot, owner) {
                                Ok(host) => host.on_relay_chan_closed(chan),
                                Err(_) => break 'serve,
                            };
                            drop(slot);
                            for frame in sends {
                                if socket.send(Message::Binary(frame)).is_err() {
                                    break 'serve;
                                }
                            }
                        }
                        // Before admission nothing else is expected.
                        _ if !admitted => break,
                        // Anything else (including a plaintext
                        // `host-request`) is never served: no plaintext
                        // handler exists with the feature on.
                        _ => {}
                    }
                }
                Ok(Message::Binary(bytes)) => {
                    last_message = Instant::now();
                    log::debug!("[e2ee-host] frame from the relay ({} bytes)", bytes.len());
                    if !admitted {
                        break;
                    }
                    let now = self.now_ms();
                    let mut slot = self.lock_slot();
                    let sends = match self.host_for(&mut slot, owner) {
                        Ok(host) => host.on_frame(&bytes, now),
                        Err(_) => break 'serve,
                    };
                    drop(slot);
                    for frame in sends {
                        if socket.send(Message::Binary(frame)).is_err() {
                            break 'serve;
                        }
                    }
                }
                Ok(Message::Close(close)) => {
                    log::warn!(
                        "[e2ee-host] the relay closed the connection: {}",
                        close
                            .map(|c| format!("{} {}", u16::from(c.code), c.reason))
                            .unwrap_or_default()
                    );
                    break;
                }
                Ok(_) => {}
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        log::info!(
            "[e2ee-host] connection ended (admitted: {admitted}, after {:?})",
            opened.elapsed()
        );
        // Every channel on this socket is gone (handles stay for a
        // resume on the next one); live tails stop.
        if let Some(s) = self.lock_slot().as_mut() {
            s.host.stop_all_streams();
            let _ = s.host.on_socket_lost();
        }
        self.outbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        while self.term_rx.try_recv().is_ok() {}
        let _ = socket.close(None);
        let _ = socket.flush();
        admitted && opened.elapsed() >= STALE
    }
}

/// `relay-chan-closed {chan}`: 32 lowercase hex digits.
fn parse_chan(value: &Value) -> Option<ChannelId> {
    let s = value.as_str()?;
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, pair) in s.as_bytes().chunks(2).enumerate() {
        let hi = (pair[0] as char).to_digit(16)?;
        let lo = (pair[1] as char).to_digit(16)?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Some(ChannelId(out))
}

static LIVE: OnceLock<Arc<Live>> = OnceLock::new();

/// The process's phone path (created with the companion host).
pub(crate) fn global() -> Arc<Live> {
    LIVE.get_or_init(|| {
        Arc::new(Live::new(
            super::core(),
            Arc::new(super::super::e2e_store::desktop),
            super::super::desktop_publisher::MachineMeta::current().name,
            Arc::new(super::super::desktop_publisher::live_snapshot),
            Arc::new(super::super::desktop_publisher::note_recipients_changed),
        ))
    })
    .clone()
}

/// The companion host thread with the feature on.
pub(super) fn run(_core: Arc<Core>) {
    let live = global();
    let device_id = crate::settings::AppSettings::device_id();
    let stop = AtomicBool::new(false);
    let signed_in = || crate::api::API_CLIENT.current_refresh_token().is_some();
    live.run_loop(
        &stop,
        |owner: &Owner| {
            let url = super::host_url()?;
            if owner.account.user_id.is_empty() {
                return None;
            }
            let token = crate::api::API_CLIENT.get_access_token().ok()?;
            let socket = super::super::dial(&url, &token).ok()?;
            let auth = super::host_auth_json(&token, &device_id, &owner.account.user_id);
            Some((socket, auth.to_string()))
        },
        &signed_in,
    );
}

/// Settings → Mobile: see the module docs.
pub(crate) fn begin_pairing() -> Result<PairingLink, PhoneAccessError> {
    global().begin_pairing()
}

/// Settings → Mobile: see the module docs.
pub(crate) fn cancel_pairing() {
    global().cancel_pairing()
}

/// Settings → Mobile: see the module docs.
pub(crate) fn revoke_phone(phone_id: &str) -> Result<(), PhoneAccessError> {
    global().revoke_phone(phone_id)
}

/// Settings → Mobile: see the module docs.
pub(crate) fn reset_keys() -> Result<usize, PhoneAccessError> {
    global().reset_keys()
}

/// Whether the phone path is running, or why it is off.
pub(crate) fn status() -> Status {
    global().status()
}
