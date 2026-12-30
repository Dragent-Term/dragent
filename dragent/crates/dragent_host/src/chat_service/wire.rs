//! What the host and the chat service say to each other, over the service's
//! own socket: one connection per request, or one kept open per subscriber.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::chat::{ChatAnswer, ChatNews, ChatRequest};
use crate::protocol::{read_message, write_message, ServiceEndpoint};
use crate::transport::Stream;

/// Bump when this service and a host of another build can't understand each
/// other. Not for new requests or entries: those are refused one by one.
pub const CHAT_SERVICE_VERSION: u32 = 1;
/// CLI flag that turns the current binary into the chat service.
pub const CHAT_SERVICE_ARG: &str = "--dragent-chat-service";
/// Where the running service is found, in the organisation's data folder.
pub const RECORD_FILE: &str = "chat-service.json";
pub const SOCKET_FILE: &str = "chats.sock";
/// The service is closing and didn't look at the request: ask again.
pub const ASK_AGAIN: &str = "The chat service is restarting; ask again.";
/// Quiet subscriptions still say something this often (no entries), so both
/// ends notice when the other is gone.
pub const KEEPALIVE: Duration = Duration::from_secs(15);
/// How often a subscription looks whether its reader hung up, so a closed
/// app doesn't keep the service up until the next keepalive fails.
pub const HANG_UP_LOOK: Duration = Duration::from_millis(200);

#[derive(Debug, Serialize, Deserialize)]
pub struct Envelope {
    pub version: u32,
    pub token: String,
    pub ask: Ask,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    Hello,
    /// A `ChatRequest`, left unread until its version is known to fit.
    Chat(serde_json::Value),
    /// A newer build is here: close as soon as nothing is working.
    MakeWay,
    Shutdown,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Hello {
        id: String,
    },
    Chat(ChatAnswer),
    News(ChatNews),
    /// To `MakeWay`: whether it is closing now.
    Leaving(bool),
    Done,
}

pub fn record_path(org_dir: &Path) -> PathBuf {
    org_dir.join(RECORD_FILE)
}

pub fn read_record(org_dir: &Path) -> Option<ServiceEndpoint> {
    serde_json::from_slice(&std::fs::read(record_path(org_dir)).ok()?).ok()
}

/// Connect to the service at `record` and ask; replies are read from the
/// returned stream.
pub fn open(record: &ServiceEndpoint, ask: Ask, timeout: Duration) -> Result<Stream, String> {
    let stream = Stream::connect(&record.address(), Duration::from_secs(2))
        .map_err(|e| format!("chat service connect: {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let envelope = Envelope {
        version: CHAT_SERVICE_VERSION,
        token: record.token.clone(),
        ask,
    };
    write_message(&mut &stream, &envelope).map_err(|e| format!("chat service write: {e}"))?;
    Ok(stream)
}

pub fn ask(record: &ServiceEndpoint, ask: Ask, timeout: Duration) -> Result<Reply, String> {
    let stream = open(record, ask, timeout)?;
    read_message::<Result<Reply, String>>(&mut &stream)
        .map_err(|e| format!("chat service read: {e}"))?
}

/// Whether the service `record` names is the one answering there.
pub fn hello(record: &ServiceEndpoint) -> bool {
    matches!(ask(record, Ask::Hello, Duration::from_secs(3)), Ok(Reply::Hello { id }) if id == record.host_id)
}

pub fn chat(request: &ChatRequest) -> Result<Ask, String> {
    serde_json::to_value(request)
        .map(Ask::Chat)
        .map_err(|e| e.to_string())
}
