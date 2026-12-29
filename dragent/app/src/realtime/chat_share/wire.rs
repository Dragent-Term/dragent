//! What travels inside sealed frames: chat entries one way, a guest's words
//! the other. Everything here is untrusted input on the guest side and
//! bounded on both.

use dragent_host::chat::Entry;
use serde::{Deserialize, Serialize};

use super::keys::{GuestAccess, ShareId};

/// The payload format version.
pub const PROTOCOL: u8 = 1;

/// What a guest is told about the chat, never more than this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedMeta {
    /// The chat's title.
    pub title: String,
    /// The agent's display name, not its account.
    pub agent: String,
}

/// Owner to every guest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToGuest {
    /// The first message: what this is, and what the guest may do.
    Hello {
        share: ShareId,
        epoch: u64,
        access: GuestAccess,
        watching: u32,
        meta: SharedMeta,
    },
    /// The owner changed the guest's access.
    Access { access: GuestAccess },
    /// How many guests are watching now.
    Watching { count: u32 },
    /// The conversation so far, newest kept.
    Snapshot { entries: Vec<Entry>, more: bool },
    /// One more entry.
    Entry { entry: Entry },
    /// A picture the guest asked for.
    Picture {
        of: String,
        mime: String,
        data: String,
    },
    /// The guest was removed: this connection is over.
    Removed { why: String },
    /// Sharing stopped for everyone.
    Ended { why: String },
    /// A new key, owner identity and epoch for the guests that stay. The
    /// removed guest does not get it. `secret` is the new server link secret
    /// once the old one was revoked.
    Rekey {
        epoch: u64,
        key: String,
        owner: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secret: Option<String>,
    },
}

/// Guest to the owner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToOwner {
    /// A message for the agent, only taken when the owner allowed writing.
    Write { text: String },
    /// Ask for pictures by the ids they were named with: several at once,
    /// because the relay lets a guest send only so many frames an hour.
    Pictures { of: Vec<String> },
    /// The guest is leaving.
    Bye,
}

/// Why a payload was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    TooBig,
    Malformed,
}

/// A guest's write may say this much at most.
pub const MAX_WRITE: usize = 16_000;
/// Pictures asked for in one frame.
pub const MAX_PICTURES: usize = 24;

pub fn encode_guest(payload: &ToGuest) -> Result<Vec<u8>, WireError> {
    serde_json::to_vec(payload).map_err(|_| WireError::Malformed)
}

pub fn decode_guest(bytes: &[u8]) -> Result<ToGuest, WireError> {
    if bytes.len() > super::frame::MAX_PLAINTEXT {
        return Err(WireError::TooBig);
    }
    serde_json::from_slice(bytes).map_err(|_| WireError::Malformed)
}

pub fn encode_owner(payload: &ToOwner) -> Result<Vec<u8>, WireError> {
    serde_json::to_vec(payload).map_err(|_| WireError::Malformed)
}

pub fn decode_owner(bytes: &[u8]) -> Result<ToOwner, WireError> {
    if bytes.len() > super::frame::MAX_PLAINTEXT {
        return Err(WireError::TooBig);
    }
    let payload: ToOwner = serde_json::from_slice(bytes).map_err(|_| WireError::Malformed)?;
    if let ToOwner::Write { text } = &payload {
        if text.len() > MAX_WRITE {
            return Err(WireError::TooBig);
        }
    }
    if let ToOwner::Pictures { of } = &payload {
        if of.len() > MAX_PICTURES || of.iter().any(|name| name.len() > 1024) {
            return Err(WireError::TooBig);
        }
    }
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_round_trip_and_a_huge_write_is_refused() {
        let hello = ToGuest::Hello {
            share: ShareId::new(),
            epoch: 1,
            access: GuestAccess::Read,
            watching: 2,
            meta: SharedMeta {
                title: "A chat".into(),
                agent: "Claude".into(),
            },
        };
        assert_eq!(decode_guest(&encode_guest(&hello).unwrap()).unwrap(), hello);
        let write = ToOwner::Write {
            text: "x".repeat(MAX_WRITE + 1),
        };
        assert_eq!(
            decode_owner(&encode_owner(&write).unwrap()),
            Err(WireError::TooBig)
        );
        assert_eq!(decode_owner(b"{\"t\":\"nope\"}"), Err(WireError::Malformed));
    }
}
