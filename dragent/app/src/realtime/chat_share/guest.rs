//! The guest's side: open the link, join, and follow the conversation.
//!
//! A guest reads with its own sealed channel to the owner. It has no controls
//! of the chat itself: no approvals, no answers, no undo, no files, no going
//! back, no hand-over. It may write only when the owner allowed it, and every
//! write still goes to the owner, which decides.
//!
//! Everything received here is treated as untrusted: sizes are bounded,
//! tool-app pages and form answers are dropped, file paths must stay relative,
//! and approval controls are stripped.

use std::path::{Component, Path};

use dragent_host::chat::{ChatEvent, Entry};

use super::frame::{Channel, FrameError, Side, MAX_PLAINTEXT};
use super::handshake::{self, GuestHandshake, HandshakeError};
use super::keys::{hex, unhex, ChatShareLink, GuestAccess, ShareId, ShareKey};
use super::wire::{self, SharedMeta, ToGuest, ToOwner};

/// Entries a guest keeps.
pub const KEEP_ENTRIES: usize = 400;
/// The most one entry may be, as it arrives.
pub const MAX_ENTRY: usize = 512 * 1024;
/// The most a picture sent to a guest may be, decoded.
pub const MAX_PICTURE: usize = 256 * 1024;
/// The most a shared title or agent name may say.
const MAX_META: usize = 200;

/// Where a guest's connection is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GuestStatus {
    /// Nothing sent yet.
    Idle,
    /// The hello went out; waiting for the owner's reply.
    Waiting,
    /// The handshake is done; waiting for the first message.
    Joining,
    /// Following the chat.
    Here,
    /// The owner removed this guest.
    Removed(String),
    /// Sharing ended.
    Ended(String),
    /// The link or the owner was not what it claimed.
    Refused(String),
}

/// What a guest's app must do after taking in a frame.
#[derive(Clone, Debug, PartialEq)]
pub enum GuestEvent {
    /// The conversation was replaced by a snapshot.
    Snapshot { entries: Vec<Entry>, more: bool },
    /// One more entry.
    Entry(Entry),
    /// The owner changed what guests may do.
    Access(GuestAccess),
    /// How many watch now.
    Watching(u32),
    /// A picture, by the id it was asked for.
    Picture {
        of: String,
        mime: String,
        data: String,
    },
    /// The owner's first message: the chat's name and agent.
    Meta(SharedMeta),
    /// This guest was removed.
    Removed(String),
    /// Everyone was ended.
    Ended(String),
    /// A newer connection's key and epoch; use it when reconnecting.
    Rekey { epoch: u64, key: ShareKey },
    /// Something was wrong and was refused.
    Trouble(String),
    /// Frames were lost: join again for the whole conversation.
    Missed,
}

/// One shared chat, as a guest holds it.
pub struct GuestShare {
    owner: dragent_e2ee::noise::PublicKey,
    share: ShareId,
    session: String,
    secret: String,
    epoch: u64,
    key: ShareKey,
    handshake: Option<GuestHandshake>,
    channel: Option<Channel>,
    me: [u8; 8],
    status: GuestStatus,
    access: GuestAccess,
    watching: u32,
    meta: Option<SharedMeta>,
    entries: Vec<Entry>,
    more: bool,
    last_seq: u64,
}

impl GuestShare {
    pub fn new(link: &ChatShareLink) -> Self {
        Self {
            owner: link.owner,
            share: link.share,
            session: link.session.clone(),
            secret: link.secret.clone(),
            epoch: link.epoch,
            key: link.key().clone(),
            handshake: None,
            channel: None,
            me: [0; 8],
            status: GuestStatus::Idle,
            access: GuestAccess::Read,
            watching: 0,
            meta: None,
            entries: Vec::new(),
            more: false,
            last_seq: 0,
        }
    }

    /// The link as it stands now, after any rekey.
    pub fn link(&self) -> ChatShareLink {
        ChatShareLink {
            session: self.session.clone(),
            secret: self.secret.clone(),
            share: self.share,
            owner: self.owner,
            epoch: self.epoch,
            key: self.key.clone(),
        }
    }

    pub fn status(&self) -> &GuestStatus {
        &self.status
    }

    pub fn access(&self) -> GuestAccess {
        self.access
    }

    pub fn watching(&self) -> u32 {
        self.watching
    }

    pub fn meta(&self) -> Option<&SharedMeta> {
        self.meta.as_ref()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn more(&self) -> bool {
        self.more
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn owner(&self) -> dragent_e2ee::noise::PublicKey {
        self.owner
    }

    /// The short id this guest is known by on this connection.
    pub fn party(&self) -> [u8; 8] {
        self.me
    }

    /// A joined connection that can open sealed frames.
    pub fn joined(&self) -> bool {
        self.channel.is_some()
    }

    /// Make the first handshake message, as text for the relay.
    pub fn start(&mut self, name: &str) -> Result<String, HandshakeError> {
        let (hs, hs1) =
            handshake::guest_start(&self.owner, &self.key, self.share, self.epoch, name)?;
        self.me = hs.party();
        self.handshake = Some(hs);
        self.channel = None;
        self.status = GuestStatus::Waiting;
        Ok(handshake::hello_text(&hs1))
    }

    /// Take the owner's handshake reply.
    pub fn accept(&mut self, text: &str) -> Result<(), HandshakeError> {
        let (who, hs2) = handshake::read_reply(text).ok_or(HandshakeError::Malformed)?;
        if who != self.me {
            return Err(HandshakeError::Rejected);
        }
        let hs = self.handshake.take().ok_or(HandshakeError::Rejected)?;
        let transport = hs.finish(&hs2)?;
        let owner = super::keys::party_id_of(&self.owner);
        self.channel = Some(Channel::new(
            transport,
            self.epoch,
            Side::Guest,
            self.me,
            owner,
        ));
        self.status = GuestStatus::Joining;
        Ok(())
    }

    /// Take one frame from the owner. Frames for another guest, or replayed
    /// from an earlier connection, are ignored quietly.
    pub fn receive(&mut self, text: &str) -> Vec<GuestEvent> {
        let Some(channel) = self.channel.as_mut() else {
            return Vec::new();
        };
        let bytes = match channel.open(text) {
            Ok(bytes) => bytes,
            Err(_) => return Vec::new(),
        };
        let missed = channel.take_missed();
        let payload = match wire::decode_guest(&bytes) {
            Ok(payload) => payload,
            Err(_) => return vec![GuestEvent::Trouble("damaged message".to_string())],
        };
        let mut events = self.take_in(payload);
        // Its last words need no answer.
        if missed && self.channel.is_some() {
            events.push(GuestEvent::Missed);
        }
        events
    }

    fn take_in(&mut self, payload: ToGuest) -> Vec<GuestEvent> {
        match payload {
            ToGuest::Hello {
                share,
                epoch,
                access,
                watching,
                meta,
            } => {
                if share != self.share || epoch != self.epoch {
                    self.status = GuestStatus::Refused("another share".to_string());
                    return vec![GuestEvent::Trouble("another share".to_string())];
                }
                let meta = SharedMeta {
                    title: plain(&meta.title, MAX_META),
                    agent: plain(&meta.agent, MAX_META),
                };
                self.access = access;
                self.watching = watching;
                self.meta = Some(meta.clone());
                self.status = GuestStatus::Here;
                vec![
                    GuestEvent::Meta(meta),
                    GuestEvent::Access(access),
                    GuestEvent::Watching(watching),
                ]
            }
            ToGuest::Access { access } => {
                self.access = access;
                vec![GuestEvent::Access(access)]
            }
            ToGuest::Watching { count } => {
                self.watching = count;
                vec![GuestEvent::Watching(count)]
            }
            ToGuest::Snapshot { entries, more } => {
                let mut kept: Vec<Entry> = entries.into_iter().filter_map(guest_take).collect();
                let mut more = more;
                if kept.len() > KEEP_ENTRIES {
                    let drop = kept.len() - KEEP_ENTRIES;
                    kept.drain(..drop);
                    more = true;
                }
                self.last_seq = kept.last().map_or(0, |entry| entry.seq);
                self.entries = kept.clone();
                self.more = more;
                vec![GuestEvent::Snapshot {
                    entries: kept,
                    more,
                }]
            }
            ToGuest::Entry { entry } => {
                let Some(entry) = guest_take(entry) else {
                    return Vec::new();
                };
                if entry.seq <= self.last_seq {
                    return Vec::new();
                }
                self.last_seq = entry.seq;
                self.entries.push(entry.clone());
                if self.entries.len() > KEEP_ENTRIES {
                    self.entries.remove(0);
                    self.more = true;
                }
                vec![GuestEvent::Entry(entry)]
            }
            ToGuest::Picture { of, mime, data } => {
                if !safe_relative(&of) {
                    return Vec::new();
                }
                if !matches!(
                    mime.as_str(),
                    "image/png" | "image/jpeg" | "image/gif" | "image/webp"
                ) {
                    return Vec::new();
                }
                use base64::Engine as _;
                let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&data) else {
                    return Vec::new();
                };
                if bytes.is_empty() || bytes.len() > MAX_PICTURE || data.len() > MAX_PLAINTEXT / 2 {
                    return vec![GuestEvent::Trouble("the picture is too big".to_string())];
                }
                vec![GuestEvent::Picture { of, mime, data }]
            }
            ToGuest::Removed { why } => {
                self.status = GuestStatus::Removed(why.clone());
                self.channel = None;
                self.handshake = None;
                vec![GuestEvent::Removed(why)]
            }
            ToGuest::Ended { why } => {
                self.status = GuestStatus::Ended(why.clone());
                self.channel = None;
                self.handshake = None;
                vec![GuestEvent::Ended(why)]
            }
            ToGuest::Rekey {
                epoch,
                key,
                owner,
                secret,
            } => {
                use base64::Engine as _;
                let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(&key)
                else {
                    return vec![GuestEvent::Trouble("damaged key".to_string())];
                };
                let Ok(bytes) = <[u8; 32]>::try_from(bytes) else {
                    return vec![GuestEvent::Trouble("damaged key".to_string())];
                };
                let Some(owner) = unhex(&owner)
                    .and_then(|bytes| dragent_e2ee::noise::PublicKey::from_slice(&bytes))
                else {
                    return vec![GuestEvent::Trouble("damaged key".to_string())];
                };
                let key = ShareKey::new(bytes);
                self.owner = owner;
                self.epoch = epoch;
                self.key = key.clone();
                if let Some(secret) = secret.filter(|secret| !secret.is_empty()) {
                    self.secret = secret;
                }
                vec![GuestEvent::Rekey { epoch, key }]
            }
        }
    }

    /// Write to the agent, if the owner allowed it.
    pub fn write(&mut self, text: &str) -> Result<Option<String>, FrameError> {
        if self.status != GuestStatus::Here || !self.access.can_write() {
            return Ok(None);
        }
        let Some(channel) = self.channel.as_mut() else {
            return Ok(None);
        };
        let text = bound(text, wire::MAX_WRITE);
        if text.trim().is_empty() {
            return Ok(None);
        }
        let payload =
            wire::encode_owner(&ToOwner::Write { text }).map_err(|_| FrameError::TooBig)?;
        Ok(Some(channel.seal(&payload)?))
    }

    /// Ask for pictures.
    pub fn pictures(&mut self, of: &[String]) -> Option<String> {
        let of: Vec<String> = of
            .iter()
            .filter(|name| safe_relative(name))
            .take(wire::MAX_PICTURES)
            .cloned()
            .collect();
        if of.is_empty() {
            return None;
        }
        let channel = self.channel.as_mut()?;
        let payload = wire::encode_owner(&ToOwner::Pictures { of }).ok()?;
        channel.seal(&payload).ok()
    }

    /// Say goodbye, as a sealed frame for the owner.
    pub fn bye(&mut self) -> Option<String> {
        let channel = self.channel.as_mut()?;
        let payload = wire::encode_owner(&ToOwner::Bye).ok()?;
        channel.seal(&payload).ok()
    }

    /// The state a preview and tests draw: here, with `access`.
    pub fn preview_here(&mut self, access: GuestAccess) {
        self.status = GuestStatus::Here;
        self.access = access;
        self.watching = 1;
        self.meta = Some(SharedMeta {
            title: "Shorten the tour".to_string(),
            agent: "Claude Code".to_string(),
        });
    }
}

/// Text as it may be shown: no control characters, short.
fn plain(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() && !super::owner::unseen(*c))
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// At most `max` bytes, on a character boundary.
fn bound(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

/// A path that stays inside whatever folder it names: relative, no `..`.
pub fn safe_relative(path: &str) -> bool {
    if path.is_empty() || path.starts_with('~') {
        return false;
    }
    let path = Path::new(path);
    path.is_relative()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// One entry from the owner, still treated as untrusted: bounded, and never a
/// tool-app page, an approval to answer, or a path outside the chat.
fn guest_take(entry: Entry) -> Option<Entry> {
    let mut entry = entry;
    match &mut entry.event {
        ChatEvent::App { .. } | ChatEvent::Page { .. } | ChatEvent::Replied { .. } => return None,
        ChatEvent::Asked(question) => {
            question.form = None;
            question.choices.clear();
            if let Some(tool) = &mut question.tool {
                tool.input = None;
                tool.files.retain(|path| safe_relative(path));
                tool.changes.retain(|change| safe_relative(&change.path));
            }
        }
        ChatEvent::You { files, .. } => {
            files.retain(|path| safe_relative(&path.to_string_lossy()));
        }
        ChatEvent::Tool(tool) => {
            tool.input = None;
            tool.files.retain(|path| safe_relative(path));
            tool.changes.retain(|change| safe_relative(&change.path));
        }
        ChatEvent::ToolUpdate {
            images, changes, ..
        } => {
            images.retain(|path| safe_relative(&path.to_string_lossy()));
            changes.retain(|change| safe_relative(&change.path));
        }
        ChatEvent::Changed { what, .. } if what == "account" => return None,
        _ => {}
    }
    let size = serde_json::to_vec(&entry)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    (size <= MAX_ENTRY).then_some(entry)
}

/// The hex of a guest's short id, for tests and logs that name one.
pub fn guest_hex(id: [u8; 8]) -> String {
    hex(&id)
}
