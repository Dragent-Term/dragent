//! Pre-opened forwarded connections for one remote machine.
//!
//! The host wire protocol serves one request per connection, and the SSH
//! tunnel forwards each local connection as a fresh SSH channel. Opening
//! that channel costs a full round trip (data waits for the channel
//! confirmation), so a keystroke sent over a brand-new connection reaches
//! the machine noticeably later than one sent over an established channel
//! — measured at roughly 800 ms against a 220 ms link, versus the ~240 ms
//! round trip of an already-open channel.
//!
//! This pool keeps a few connections open ahead of use (the tunnel opens
//! the SSH channel as soon as the local side connects) and recycles them
//! well inside the host's 5 s read timeout for a first frame. Input writes
//! are fire-and-forget on a pooled connection: the host still processes
//! the frame, the caller just doesn't wait for the acknowledgement, so
//! typing never serialises behind round trips. Ordinary RPCs can also run
//! over a pooled connection when the caller wants the saved round trip.
//!
//! Everything here is desktop-side: it speaks the existing protocol over
//! the existing tunnel, so it works unchanged against a published host.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::protocol::{
    Request, RequestEnvelope, Response, ResponseEnvelope, ServiceEndpoint, PROTOCOL_VERSION,
};
use crate::transport::{Address, Stream};

/// Connections kept open ahead of use.
const TARGET: usize = 4;
/// Pooled connections older than this are recycled. The host drops a
/// connection whose first frame hasn't arrived within 5 s of accept.
const MAX_AGE: Duration = Duration::from_secs(3);
const REFILL_TICK: Duration = Duration::from_millis(100);
const CONNECT_TIMEOUT: Duration = Duration::from_millis(350);
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

struct Inner {
    conns: Mutex<VecDeque<(Instant, Stream)>>,
    /// (address, token) the pool currently serves; replaced when the
    /// connection's endpoint changes (a tunnel restart under a new host).
    target: Mutex<Option<(Address, String)>>,
    started: std::sync::OnceLock<()>,
}

pub struct Pool {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Pool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pooled = self.inner.conns.lock().map_or(0, |c| c.len());
        f.debug_struct("Pool").field("pooled", &pooled).finish()
    }
}

impl Pool {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                conns: Mutex::new(VecDeque::new()),
                target: Mutex::new(None),
                started: std::sync::OnceLock::new(),
            }),
        }
    }

    /// Aim the pool at `endpoint`, dropping connections opened for any
    /// other endpoint, and start the refill thread once.
    fn aim(&self, endpoint: &ServiceEndpoint) {
        let target = (endpoint.address(), endpoint.token.clone());
        {
            let mut current = self.inner.target.lock().unwrap_or_else(|p| p.into_inner());
            if current.as_ref() != Some(&target) {
                *current = Some(target);
                self.inner
                    .conns
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clear();
            }
        }
        let inner = self.inner.clone();
        self.inner.started.get_or_init(|| {
            let weak = Arc::downgrade(&inner);
            std::thread::Builder::new()
                .name("dragent-input-pool".into())
                .spawn(move || refill(weak))
                .ok();
        });
    }

    /// The oldest still-fresh pooled connection, if any.
    fn take(&self) -> Option<Stream> {
        let mut conns = self.inner.conns.lock().unwrap_or_else(|p| p.into_inner());
        while let Some((opened, _)) = conns.front() {
            if opened.elapsed() <= MAX_AGE {
                break;
            }
            conns.pop_front();
        }
        conns.pop_front().map(|(_, stream)| stream)
    }

    fn fresh(endpoint: &ServiceEndpoint) -> Result<Stream, String> {
        Stream::connect(&endpoint.address(), CONNECT_TIMEOUT).map_err(|e| format!("connect: {e}"))
    }

    /// A pooled connection to hand to a long-lived stream (the subscribe
    /// handshake sends its first frame at once, well inside the host's
    /// 5 s first-frame window), saving the fresh-channel open. `None`
    /// when the pool holds nothing fresh for this endpoint yet.
    pub(crate) fn take_stream(&self, endpoint: &ServiceEndpoint) -> Option<Stream> {
        self.aim(endpoint);
        self.take()
    }

    /// Write one already-built envelope and close without reading the
    /// reply. The host processes the frame exactly as for a waited RPC;
    /// only the acknowledgement is skipped. A pooled connection is tried
    /// first, then one fresh connection.
    pub fn send(
        &self,
        endpoint: &ServiceEndpoint,
        envelope: &RequestEnvelope,
    ) -> Result<(), String> {
        self.aim(endpoint);
        let mut last_error = None;
        for stream in [self.take(), Self::fresh(endpoint).ok()]
            .into_iter()
            .flatten()
        {
            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
            let mut out = &stream;
            match crate::protocol::write_message(&mut out, envelope) {
                Ok(()) => return Ok(()),
                Err(error) => last_error = Some(error.to_string()),
            }
        }
        Err(last_error.unwrap_or_else(|| "no connection".into()))
    }

    /// One request/response RPC over a pooled connection when one is
    /// ready, else over a fresh connection (the usual one-request-per-
    /// connection protocol, unchanged on the wire).
    pub fn rpc(
        &self,
        endpoint: &ServiceEndpoint,
        client_id: &str,
        request: Request,
        timeout: Duration,
    ) -> Result<Response, String> {
        let _blocking = crate::ui_thread::blocking("pooled machine request");
        self.aim(endpoint);
        let stream = self
            .take()
            .map(Ok)
            .unwrap_or_else(|| Self::fresh(endpoint))?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(WRITE_TIMEOUT))
            .map_err(|e| e.to_string())?;
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            token: endpoint.token.clone(),
            client_id: client_id.to_string(),
            request,
        };
        let mut out = &stream;
        crate::protocol::write_message(&mut out, &envelope).map_err(|e| format!("write: {e}"))?;
        let env: ResponseEnvelope =
            crate::protocol::read_message(&mut &stream).map_err(|e| format!("read: {e}"))?;
        if env.version != PROTOCOL_VERSION {
            return Err(format!(
                "protocol mismatch (host {}, client {})",
                env.version, PROTOCOL_VERSION
            ));
        }
        env.result
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

/// Keep `TARGET` fresh connections open for the current target. Exits
/// when the pool (and with it the machine connection) is dropped.
fn refill(inner: Weak<Inner>) {
    loop {
        let Some(inner) = inner.upgrade() else { return };
        let target = inner
            .target
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some((address, _token)) = target {
            let mut conns = inner.conns.lock().unwrap_or_else(|p| p.into_inner());
            while conns
                .front()
                .is_some_and(|(opened, _)| opened.elapsed() > MAX_AGE)
            {
                conns.pop_front();
            }
            while conns.len() < TARGET {
                match Stream::connect(&address, CONNECT_TIMEOUT) {
                    Ok(stream) => conns.push_back((Instant::now(), stream)),
                    Err(_) => break,
                }
            }
        }
        std::thread::sleep(REFILL_TICK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Listener;

    fn endpoint_for(listener: &Listener) -> ServiceEndpoint {
        ServiceEndpoint {
            version: PROTOCOL_VERSION,
            build_id: String::new(),
            port: listener.port(),
            socket: None,
            token: "test-token".into(),
            pid: 0,
            host_id: "test-host".into(),
            started_at_unix_ms: 0,
        }
    }

    /// A stand-in host: one request per connection, replies, closes.
    fn fake_host(listener: Listener, seen: Arc<Mutex<Vec<String>>>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || loop {
            let Ok(stream) = listener.accept() else {
                return;
            };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Ok(env) = crate::protocol::read_message::<RequestEnvelope>(&mut &stream) else {
                    return;
                };
                let (label, reply) = match &env.request {
                    Request::Ping => ("ping", Response::Pong),
                    Request::SendTerminalInput { .. } => ("input", Response::Ack),
                    other => ("other", Response::Ack),
                    #[allow(unreachable_patterns)]
                    _ => ("other", Response::Ack),
                };
                seen.lock().unwrap().push(label.into());
                let env = ResponseEnvelope {
                    version: PROTOCOL_VERSION,
                    result: Ok(reply),
                };
                let mut out = &stream;
                let _ = crate::protocol::write_message(&mut out, &env);
            });
        })
    }

    #[test]
    fn pooled_rpc_and_fire_and_forget_input_reach_the_host() {
        let listener = Listener::bind_local(None, &[]).expect("bind");
        let endpoint = endpoint_for(&listener);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let host = fake_host(listener, seen.clone());
        let pool = Pool::new();

        // A waited RPC over the pool still gets its reply.
        let reply = pool
            .rpc(&endpoint, "test", Request::Ping, Duration::from_secs(5))
            .expect("ping");
        assert!(matches!(reply, Response::Pong));

        // Fire-and-forget input: written, never read back, still delivered.
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            token: endpoint.token.clone(),
            client_id: "test".into(),
            request: Request::SendTerminalInput {
                workspace_id: "ws".into(),
                session_id: "term-1".into(),
                data: b"x".to_vec(),
            },
        };
        pool.send(&endpoint, &envelope).expect("input write");

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            *seen.lock().unwrap(),
            vec!["ping".to_string(), "input".to_string()]
        );
        drop(pool);
        std::thread::sleep(Duration::from_millis(100));
        // The fake host keeps accepting; closing the listener isn't
        // supported, so just leave the detached threads to the process.
        let _ = host;
    }

    #[test]
    fn the_refiller_preopens_connections() {
        let listener = Listener::bind_local(None, &[]).expect("bind");
        let endpoint = endpoint_for(&listener);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let _host = fake_host(listener, seen);
        let pool = Pool::new();
        // Aim the pool with one waited RPC, then watch spare connections
        // arrive at the host without any further requests.
        pool.rpc(&endpoint, "test", Request::Ping, Duration::from_secs(5))
            .expect("ping");
        let deadline = Instant::now() + Duration::from_secs(5);
        let opened = loop {
            let count = pool.inner.conns.lock().unwrap().len();
            if count >= 2 || Instant::now() >= deadline {
                break count;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        assert!(opened >= 2, "refiller pre-opened {opened} connections");
    }
}
