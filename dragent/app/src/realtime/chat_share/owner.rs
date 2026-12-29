//! The owner's side of a shared chat: handshakes, guests, entries and control.
//!
//! Every guest has its own sealed channel to the owner, so a frame is written
//! once per guest, never broadcast under one key. Removing a guest makes a new
//! key, owner identity and epoch and sends them to each remaining guest over
//! that guest's own channel: the removed one never sees them, and the old link
//! stops working.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use dragent_e2ee::noise::keys::{PublicKey, StaticKeypair};
use dragent_host::chat::{ChatEvent, Entry};
use uuid::Uuid;

use super::frame::{Channel, FrameError, Side};
use super::handshake::{self, HandshakeError};
use super::keys::{hex, party_id_of, GuestAccess, ShareId, ShareKey};
use super::snapshot;
use super::wire::{self, SharedMeta, ToGuest, ToOwner, WireError};

/// Guests in one share.
pub const MAX_GUESTS: usize = 32;
/// Entries kept for a late guest.
pub const KEEP_ENTRIES: usize = 400;

/// Frames for one guest, and who they are for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outbound {
    pub guest: [u8; 8],
    pub frame: String,
}

/// What the owner's app must do after taking in frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerEvent {
    /// A guest wrote, and may: send it to the agent as `name`'s message.
    Write {
        guest: [u8; 8],
        name: String,
        text: String,
    },
    /// A guest wrote without the right to.
    RefusedWrite { guest: [u8; 8], name: String },
    /// A guest asked for pictures.
    PicturesRequested { guest: [u8; 8], of: Vec<String> },
    /// A guest left.
    GuestLeft { guest: [u8; 8] },
    /// The key changed: make a new link, and the old one is dead.
    Rekeyed,
}

/// Why an owner-side step failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareError {
    Rejected,
    Malformed,
    TooBig,
    OutOfOrder,
    WrongParty,
    Full,
}

impl From<HandshakeError> for ShareError {
    fn from(error: HandshakeError) -> Self {
        match error {
            HandshakeError::Malformed => ShareError::Malformed,
            HandshakeError::Rejected => ShareError::Rejected,
        }
    }
}

impl From<FrameError> for ShareError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::TooBig => ShareError::TooBig,
            FrameError::Malformed => ShareError::Malformed,
            FrameError::Rejected => ShareError::Rejected,
            FrameError::OutOfOrder => ShareError::OutOfOrder,
            FrameError::WrongParty => ShareError::WrongParty,
        }
    }
}

impl From<WireError> for ShareError {
    fn from(error: WireError) -> Self {
        match error {
            WireError::TooBig => ShareError::TooBig,
            WireError::Malformed => ShareError::Malformed,
        }
    }
}

/// What the owner's answer to a guest's first handshake message is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandshakeReply {
    pub guest: [u8; 8],
    pub name: String,
    /// The owner's reply for the guest.
    pub hs2: Vec<u8>,
}

struct GuestSlot {
    guest: PublicKey,
    id: [u8; 8],
    name: String,
    access: GuestAccess,
    channel: Channel,
    /// Who it is to the relay, which says when it leaves.
    participant: Option<Uuid>,
    /// The owner's Hello went out.
    joined: bool,
}

/// What the panel shows of one guest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestView {
    pub id: [u8; 8],
    pub name: String,
    pub access: GuestAccess,
}

/// One share, as its owner holds it.
pub struct OwnerShare {
    share: ShareId,
    epoch: u64,
    key: ShareKey,
    identity: StaticKeypair,
    access: GuestAccess,
    meta: SharedMeta,
    folder: PathBuf,
    home: Option<PathBuf>,
    guests: Vec<GuestSlot>,
    entries: Vec<Entry>,
    stopped: bool,
}

impl OwnerShare {
    /// Start sharing, with read-only guests.
    pub fn start(
        meta: SharedMeta,
        folder: impl Into<PathBuf>,
        home: Option<PathBuf>,
    ) -> Result<Self, ShareError> {
        let identity = StaticKeypair::generate().map_err(|_| ShareError::Rejected)?;
        let key = ShareKey::generate().map_err(|_| ShareError::Rejected)?;
        Ok(Self {
            share: ShareId::new(),
            epoch: 1,
            key,
            identity,
            access: GuestAccess::Read,
            meta,
            folder: folder.into(),
            home,
            guests: Vec::new(),
            entries: Vec::new(),
            stopped: false,
        })
    }

    pub fn share(&self) -> ShareId {
        self.share
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn access(&self) -> GuestAccess {
        self.access
    }

    pub fn owner_id(&self) -> [u8; 8] {
        party_id_of(&self.identity.public())
    }

    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// How many guests have finished joining.
    pub fn watching(&self) -> u32 {
        self.guests.iter().filter(|slot| slot.joined).count() as u32
    }

    pub fn guests(&self) -> Vec<GuestView> {
        self.guests
            .iter()
            .filter(|slot| slot.joined)
            .map(|slot| GuestView {
                id: slot.id,
                name: slot.name.clone(),
                access: slot.access,
            })
            .collect()
    }

    /// The link data for this share, to be put on a join URL.
    pub fn link(&self, session: &str, secret: &str) -> super::keys::ChatShareLink {
        super::keys::ChatShareLink {
            session: session.to_string(),
            secret: secret.to_string(),
            share: self.share,
            owner: self.identity.public(),
            epoch: self.epoch,
            key: self.key.clone(),
        }
    }

    /// Take a guest's first handshake message, and answer it.
    pub fn accept(&mut self, hs1: &[u8]) -> Result<HandshakeReply, ShareError> {
        if self.stopped {
            return Err(ShareError::Rejected);
        }
        if self.guests.len() >= MAX_GUESTS {
            return Err(ShareError::Full);
        }
        let accepted =
            handshake::owner_accept(&self.identity, &self.key, self.share, self.epoch, hs1)?;
        let id = party_id_of(&accepted.guest);
        let channel = Channel::new(
            accepted.transport,
            self.epoch,
            Side::Owner,
            self.owner_id(),
            id,
        );
        // A reconnect from the same guest key replaces the old connection.
        self.guests.retain(|slot| slot.guest != accepted.guest);
        let name = clean_name(&accepted.name);
        self.guests.push(GuestSlot {
            guest: accepted.guest,
            id,
            name: name.clone(),
            access: self.access,
            channel,
            participant: None,
            joined: false,
        });
        Ok(HandshakeReply {
            guest: id,
            name,
            hs2: accepted.hs2,
        })
    }

    /// Note who the relay says `guest` is.
    pub fn came_as(&mut self, guest: [u8; 8], participant: Uuid) {
        // One relay connection is one guest: joining again replaces it.
        self.guests
            .retain(|slot| slot.id == guest || slot.participant != Some(participant));
        if let Some(slot) = self.guests.iter_mut().find(|slot| slot.id == guest) {
            slot.participant = Some(participant);
        }
    }

    pub fn participant(&self, guest: [u8; 8]) -> Option<Uuid> {
        self.guests
            .iter()
            .find(|slot| slot.id == guest)
            .and_then(|slot| slot.participant)
    }

    /// Forget the guests who are no longer connected.
    pub fn only_these(&mut self, here: &HashSet<Uuid>) -> Vec<Outbound> {
        let before = self.guests.len();
        self.guests
            .retain(|slot| slot.participant.is_none_or(|who| here.contains(&who)));
        if self.guests.len() == before {
            return Vec::new();
        }
        self.announce_watching()
    }

    /// Say hello and send the conversation to a guest that just joined.
    pub fn greet(&mut self, guest: [u8; 8]) -> Vec<Outbound> {
        if let Some(slot) = self.guests.iter_mut().find(|slot| slot.id == guest) {
            slot.joined = true;
        } else {
            return Vec::new();
        }
        let watching = self.watching();
        let hello = ToGuest::Hello {
            share: self.share,
            epoch: self.epoch,
            access: self.access,
            watching,
            meta: self.meta.clone(),
        };
        let mut out = self.send_one(guest, &hello);
        let (entries, more) = snapshot::snapshot(
            &self.still_said(),
            &self.folder,
            self.home.as_deref(),
            KEEP_ENTRIES,
        );
        out.extend(self.send_one(guest, &ToGuest::Snapshot { entries, more }));
        out.extend(self.announce_watching());
        out
    }

    /// Keep entries that were said before sharing started, for a late guest.
    pub fn seed(&mut self, entries: &[Entry]) {
        for entry in entries {
            self.remember(entry);
        }
    }

    /// Keep one entry and send it to every joined guest.
    pub fn record(&mut self, entry: &Entry) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        let Some(shared) = snapshot::shareable(entry, &self.folder, self.home.as_deref()) else {
            return Vec::new();
        };
        let news = self.entries.last().is_none_or(|last| last.seq < entry.seq);
        self.keep_entry(entry.clone());
        // An older page the owner scrolled back to is not news.
        if !news {
            return Vec::new();
        }
        self.broadcast(&ToGuest::Entry { entry: shared })
    }

    fn remember(&mut self, entry: &Entry) {
        if snapshot::shareable(entry, &self.folder, self.home.as_deref()).is_some() {
            self.keep_entry(entry.clone());
        }
    }

    /// Keep it in its place: older pages arrive when the owner scrolls up.
    fn keep_entry(&mut self, entry: Entry) {
        match self
            .entries
            .binary_search_by_key(&entry.seq, |held| held.seq)
        {
            Ok(at) => self.entries[at] = entry,
            Err(0) if self.entries.len() >= KEEP_ENTRIES => {}
            Err(at) => self.entries.insert(at, entry),
        }
        if self.entries.len() > KEEP_ENTRIES {
            self.entries.remove(0);
        }
    }

    /// The kept entries without what the owner went back on: a guest who
    /// joins later must not read it.
    fn still_said(&self) -> Vec<Entry> {
        let mut said = self.entries.clone();
        for entry in &self.entries {
            let ChatEvent::WentBack { to } = &entry.event else {
                continue;
            };
            // Not among the kept ones: it was said before all of them.
            let from = said
                .iter()
                .find(|held| matches!(&held.event, ChatEvent::You { id, .. } if id == to))
                .map_or(0, |held| held.seq);
            said.retain(|held| held.seq < from || held.seq >= entry.seq);
        }
        said
    }

    /// Read one sealed frame from a guest.
    pub fn receive(&mut self, guest: [u8; 8], frame: &str) -> Result<Vec<OwnerEvent>, ShareError> {
        if self.stopped {
            return Err(ShareError::Rejected);
        }
        let slot = self
            .guests
            .iter_mut()
            .find(|slot| slot.id == guest && slot.joined)
            .ok_or(ShareError::Rejected)?;
        let bytes = slot.channel.open(frame)?;
        let payload = wire::decode_owner(&bytes)?;
        let name = slot.name.clone();
        let allowed = slot.access.can_write();
        Ok(match payload {
            ToOwner::Write { text } => {
                if text.trim().is_empty() {
                    Vec::new()
                } else if allowed {
                    vec![OwnerEvent::Write { guest, name, text }]
                } else {
                    vec![OwnerEvent::RefusedWrite { guest, name }]
                }
            }
            ToOwner::Pictures { of } => vec![OwnerEvent::PicturesRequested { guest, of }],
            ToOwner::Bye => {
                self.guests.retain(|slot| slot.id != guest);
                vec![OwnerEvent::GuestLeft { guest }]
            }
        })
    }

    /// A frame whose guest is not named by the relay: it is tried against
    /// each guest's own channel, and only one of them can open it.
    pub fn receive_any(&mut self, frame: &str) -> Option<([u8; 8], Vec<OwnerEvent>)> {
        let ids: Vec<[u8; 8]> = self
            .guests
            .iter()
            .filter(|slot| slot.joined)
            .map(|slot| slot.id)
            .collect();
        for id in ids {
            if let Ok(events) = self.receive(id, frame) {
                return Some((id, events));
            }
        }
        None
    }

    /// A picture the owner chose to send, size-limited by the caller.
    pub fn send_picture(
        &mut self,
        guest: [u8; 8],
        of: &str,
        mime: &str,
        data: &str,
    ) -> Vec<Outbound> {
        self.send_one(
            guest,
            &ToGuest::Picture {
                of: of.to_string(),
                mime: mime.to_string(),
                data: data.to_string(),
            },
        )
    }

    /// Change what all guests may do.
    pub fn set_access(&mut self, access: GuestAccess) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        self.access = access;
        for slot in &mut self.guests {
            slot.access = access;
        }
        self.broadcast(&ToGuest::Access { access })
    }

    /// Change what one guest may do.
    pub fn set_guest_access(&mut self, guest: [u8; 8], access: GuestAccess) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        if let Some(slot) = self.guests.iter_mut().find(|slot| slot.id == guest) {
            slot.access = access;
        }
        self.send_one(guest, &ToGuest::Access { access })
    }

    /// Remove one guest: it is told, and the rest get a new key, owner key and
    /// epoch. The removed guest never sees them. If the rest can't be moved,
    /// sharing ends for everyone.
    pub fn remove_guest(&mut self, guest: [u8; 8]) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        let mut out = self.send_one(
            guest,
            &ToGuest::Removed {
                why: "The owner removed you from this chat.".to_string(),
            },
        );
        self.guests.retain(|slot| slot.id != guest && slot.joined);
        if !self.rotate() {
            out.extend(self.stop());
            return out;
        }
        if self.guests.iter().any(|slot| slot.joined) {
            let rekey = ToGuest::Rekey {
                epoch: self.epoch,
                key: base64_of(&self.key),
                owner: hex(self.identity.public().as_bytes()),
                secret: None,
            };
            let ids: Vec<[u8; 8]> = self.guests.iter().map(|slot| slot.id).collect();
            let mut failed = false;
            for id in ids {
                let frames = self.send_one(id, &rekey);
                if frames.is_empty() {
                    failed = true;
                }
                out.extend(frames);
            }
            if failed {
                out.extend(self.stop());
            }
        }
        out
    }

    /// Tell the staying guests the new server link secret after the old link
    /// was revoked.
    pub fn rekey_secret(&mut self, secret: &str) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        let rekey = ToGuest::Rekey {
            epoch: self.epoch,
            key: base64_of(&self.key),
            owner: hex(self.identity.public().as_bytes()),
            secret: Some(secret.to_string()),
        };
        self.broadcast(&rekey)
    }

    /// Stop sharing: everyone is told, and the old link is dead.
    pub fn stop(&mut self) -> Vec<Outbound> {
        if self.stopped {
            return Vec::new();
        }
        let out = self.broadcast(&ToGuest::Ended {
            why: "Sharing ended.".to_string(),
        });
        self.stopped = true;
        self.guests.clear();
        out
    }

    /// A new key, owner identity and epoch, so the old link no longer opens
    /// a handshake.
    pub fn rotate(&mut self) -> bool {
        let Ok(key) = ShareKey::generate() else {
            return false;
        };
        let Ok(identity) = StaticKeypair::generate() else {
            return false;
        };
        self.epoch = self.epoch.wrapping_add(1);
        self.key = key;
        self.identity = identity;
        self.guests.retain(|slot| slot.joined);
        true
    }

    /// Frames telling every joined guest how many are watching.
    pub fn announce_watching(&mut self) -> Vec<Outbound> {
        let count = self.watching();
        self.broadcast(&ToGuest::Watching { count })
    }

    fn broadcast(&mut self, payload: &ToGuest) -> Vec<Outbound> {
        let ids: Vec<[u8; 8]> = self
            .guests
            .iter()
            .filter(|slot| slot.joined)
            .map(|slot| slot.id)
            .collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.send_one(id, payload));
        }
        out
    }

    fn send_one(&mut self, guest: [u8; 8], payload: &ToGuest) -> Vec<Outbound> {
        let Ok(bytes) = wire::encode_guest(payload) else {
            return Vec::new();
        };
        let Some(slot) = self.guests.iter_mut().find(|slot| slot.id == guest) else {
            return Vec::new();
        };
        match slot.channel.seal(&bytes) {
            Ok(frame) => vec![Outbound { guest, frame }],
            Err(_) => Vec::new(),
        }
    }
}

fn base64_of(key: &ShareKey) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.bytes())
}

/// A guest's name, as it is shown: short, plain and never with control
/// characters, line breaks or marks that hide or turn text around.
pub fn clean_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !unseen(*c))
        .take(40)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        "Guest".to_string()
    } else {
        name.to_string()
    }
}

/// Characters that draw nothing or change the direction of what follows.
pub fn unseen(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
    )
}

/// A folder for tests and callers that only have text.
pub fn folder_of(text: &str) -> PathBuf {
    Path::new(text).to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_bounded_and_plain() {
        assert_eq!(clean_name("  Ada\nLovelace  "), "AdaLovelace");
        assert_eq!(clean_name("\u{7}\u{7}"), "Guest");
        assert_eq!(clean_name("\u{202e}adA\u{200b}"), "adA");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 40);
    }
}
