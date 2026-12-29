//! Agent chats on [`HostClient`]: one call for every request, and one to
//! follow a chat. Both wait for the host, so never on the interface thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::HostClient;
use crate::chat::{ChatAnswer, ChatNews, ChatRequest};
use crate::protocol::{
    read_message, write_message, Request, RequestEnvelope, Response, ResponseEnvelope,
    PROTOCOL_VERSION,
};
use crate::transport::Stream;

/// What every request and [`HostClient::follow_chat`] answer for a chat that
/// isn't there (any more).
pub const CHAT_GONE: &str = "This chat no longer exists.";
/// Longer than anything the host waits for itself.
const ANSWER_WAIT: Duration = Duration::from_secs(75);
/// The service speaks every 15 s; three misses mean the connection is dead.
const SILENT_FOR: Duration = Duration::from_secs(45);

/// Ends a [`HostClient::follow_chat`] from another thread. Clones end the
/// same one.
#[derive(Clone, Debug, Default)]
pub struct ChatFollow {
    stopped: Arc<AtomicBool>,
    stream: Arc<Mutex<Option<Arc<Stream>>>>,
}

impl ChatFollow {
    pub fn new() -> Self {
        Self::default()
    }

    /// `follow_chat` returns soon after, and nothing more is heard.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(stream) = self.stream.lock().unwrap_or_else(|p| p.into_inner()).take() {
            stream.shutdown();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Remember the connection to cut. False when stopped meanwhile.
    fn hold(&self, stream: &Arc<Stream>) -> bool {
        *self.stream.lock().unwrap_or_else(|p| p.into_inner()) = Some(stream.clone());
        !self.is_stopped()
    }

    /// Wait before trying again, unless stopped.
    fn pause(&self, wait: Duration) {
        let until = Instant::now() + wait;
        while !self.is_stopped() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl HostClient {
    /// Ask for something about a chat and wait for the answer. Errors are
    /// plain sentences to show. A host that was just replaced is found again;
    /// a message is safe to send again with the same id. To hear a chat live,
    /// use [`Self::follow_chat`] instead of `Subscribe`.
    pub fn chat(&self, request: ChatRequest) -> Result<ChatAnswer, String> {
        // Asked twice, these change nothing the second time.
        let repeatable = matches!(
            request,
            ChatRequest::Send { .. } | ChatRequest::Read { .. }
                | ChatRequest::Page { .. }
                | ChatRequest::List
        );
        // What hosts from before these requests do with them is hang up.
        let recent = matches!(request, ChatRequest::MarkSeen { .. } | ChatRequest::SetDone { .. });
        let ask =
            |client: &Self| client.rpc_with_timeout(Request::Chat(request.clone()), ANSWER_WAIT);
        let answer = match ask(self) {
            // The endpoint file is gone while no host runs.
            Err(error)
                if error.starts_with("connect:")
                    || error.starts_with("host endpoint unavailable") =>
            {
                ask(&self.found_again()?)
            }
            Err(error) if repeatable && lost(&error) => ask(&self.found_again()?),
            Err(error) if recent && error.starts_with("read:") => {
                log::info!("[chat] no answer to a recent request: {error}");
                Err(crate::protocol::TOO_OLD.into())
            }
            answer => answer,
        };
        match answer? {
            Response::Chat(answer) => Ok(answer),
            other => Err(format!("unexpected chat response: {other:?}")),
        }
    }

    /// Hear chat `chat`: its record, every entry after `after`, then
    /// everything as it happens. Blocks its thread until `follow` is stopped
    /// (`Ok`) or the chat no longer exists (`Err`).
    ///
    /// A lost or slow connection is made again from the last entry heard, so
    /// each entry comes once and in order. News is never `Lagged` here.
    pub fn follow_chat(
        &self,
        chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        mut on_news: impl FnMut(ChatNews),
    ) -> Result<(), String> {
        const FIRST_WAIT: Duration = Duration::from_millis(100);
        let mut client = self.clone();
        let mut last = after;
        let mut wait = FIRST_WAIT;
        while !follow.is_stopped() {
            let mut heard = false;
            let ended = client.hear_chat(chat, last, follow, |news| {
                heard = true;
                match news {
                    ChatNews::Entries { chat, mut entries } => {
                        entries.retain(|entry| entry.seq > last);
                        if let Some(newest) = entries.last() {
                            last = newest.seq;
                            on_news(ChatNews::Entries { chat, entries });
                        }
                    }
                    news => on_news(news),
                }
            });
            if follow.is_stopped() {
                break;
            }
            if let Err(error) = ended {
                if error == CHAT_GONE {
                    return Err(error);
                }
                // A machine that reconnects is reached through another client.
                #[cfg(not(target_family = "wasm"))]
                if self.remote.is_some() {
                    return Err(error);
                }
                log::debug!("[chat] following {chat} again: {error}");
                if heard {
                    wait = FIRST_WAIT;
                }
                follow.pause(wait);
                wait = (wait * 2).min(Duration::from_secs(5));
                if follow.is_stopped() {
                    break;
                }
                if let Ok(found) = client.found_again() {
                    client = found;
                }
            }
        }
        Ok(())
    }

    /// This client's host as it is now, started if it went away.
    fn found_again(&self) -> Result<Self, String> {
        // Tests run hosts of their own, which nothing here may start.
        #[cfg(test)]
        if self.local_endpoint.as_ref() != Some(&crate::discovery::endpoint_path()) {
            return Ok(self.clone());
        }
        self.reconnected()
    }

    /// One connection's worth of news. `Ok` when it fell behind and has to
    /// start again from its last entry.
    fn hear_chat(
        &self,
        chat: Uuid,
        after: u64,
        follow: &ChatFollow,
        mut on_news: impl FnMut(ChatNews),
    ) -> Result<(), String> {
        let endpoint = self.current_endpoint()?;
        let stream = Stream::connect(&endpoint.address(), Duration::from_millis(350))
            .map_err(|e| format!("connect: {e}"))?;
        let stream = Arc::new(stream);
        if !follow.hold(&stream) {
            return Ok(());
        }
        stream
            .set_read_timeout(Some(SILENT_FOR))
            .map_err(|e| e.to_string())?;
        let envelope = RequestEnvelope {
            version: PROTOCOL_VERSION,
            token: endpoint.token,
            client_id: self.client_id.clone(),
            request: Request::Chat(ChatRequest::Subscribe { chat, after }),
        };
        write_message(&mut &*stream, &envelope).map_err(|e| format!("write: {e}"))?;
        loop {
            let envelope: ResponseEnvelope =
                read_message(&mut &*stream).map_err(|e| format!("read: {e}"))?;
            if follow.is_stopped() {
                return Ok(());
            }
            match envelope.result? {
                Response::ChatNews(ChatNews::Lagged { .. }) => return Ok(()),
                Response::ChatNews(news) => on_news(news),
                other => return Err(format!("unexpected chat response: {other:?}")),
            }
        }
    }

    /// A client of the host whose endpoint file is `endpoint`, never starting
    /// one itself.
    #[cfg(test)]
    pub(crate) fn at(endpoint: &std::path::Path) -> Result<Self, String> {
        let raw = std::fs::read(endpoint).map_err(|e| e.to_string())?;
        Ok(Self {
            endpoint: serde_json::from_slice(&raw).map_err(|e| e.to_string())?,
            client_id: super::client_id(),
            local_endpoint: Some(endpoint.to_path_buf()),
            remote: None,
        })
    }
}

/// The connection broke, so the host may or may not have heard.
fn lost(error: &str) -> bool {
    [
        "write:",
        "read:",
        "chat service write:",
        "chat service read:",
    ]
    .iter()
    .any(|start| error.starts_with(start))
}
