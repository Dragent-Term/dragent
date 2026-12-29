//! The share key, the owner's identity key and the link that carries them.
//!
//! Only the URL fragment holds the share key. A server, a proxy or a browser
//! history entry that keeps the whole URL still never receives the fragment
//! in an HTTP request, and nothing here ever logs it.

use std::fmt;

use base64::Engine as _;
use dragent_e2ee::noise::keys::PublicKey;
use dragent_e2ee::zeroize::Zeroizing;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// A shared chat's id: names the share in every key derivation and frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ShareId(pub Uuid);

impl ShareId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for ShareId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for ShareId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The random 32-byte key from the link. Only the owner and guests hold it.
pub struct ShareKey(Zeroizing<[u8; 32]>);

impl ShareKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// 32 random bytes from the operating system generator.
    pub fn generate() -> Result<Self, dragent_e2ee::RandomError> {
        let mut bytes = [0u8; 32];
        dragent_e2ee::fill_random(&mut bytes)?;
        Ok(Self::new(bytes))
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// A zeroising copy for the Noise pre-shared secret.
    pub fn zeroizing(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(*self.0)
    }
}

impl Clone for ShareKey {
    fn clone(&self) -> Self {
        Self::new(*self.0)
    }
}

impl PartialEq for ShareKey {
    fn eq(&self, other: &Self) -> bool {
        dragent_e2ee::noise::ct_eq(&self.0[..], &other.0[..])
    }
}

impl Eq for ShareKey {}

impl fmt::Debug for ShareKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ShareKey(..)")
    }
}

/// What a guest may do in the shared chat. Read is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestAccess {
    #[default]
    Read,
    Write,
}

impl GuestAccess {
    pub fn can_write(self) -> bool {
        self == GuestAccess::Write
    }
}

/// A 16-byte identifier for a role in a handshake prologue.
pub(crate) fn id16(parts: &[&[u8]]) -> dragent_e2ee::Id {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u32).to_be_bytes());
        hash.update(part);
    }
    let digest = hash.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[..16]);
    dragent_e2ee::Id(out)
}

/// The 8-byte id a party's key is attributed by.
pub fn party_id_of(key: &PublicKey) -> [u8; 8] {
    short_id(&[b"party", key.as_bytes()])
}

/// An 8-byte short id for a party, shown nowhere and used to attribute frames.
pub(crate) fn short_id(parts: &[&[u8]]) -> [u8; 8] {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u32).to_be_bytes());
        hash.update(part);
    }
    let digest = hash.finalize();
    let mut out = [0u8; 8];
    out.copy_from_slice(&digest[..8]);
    out
}

/// The version of the link payload this build writes and reads.
pub const LINK_VERSION: u8 = 1;
/// The fragment prefix that marks a chat share link.
const FRAGMENT: &str = "chat-share=";

#[derive(Serialize, Deserialize)]
struct LinkData {
    v: u8,
    share: Uuid,
    owner: String,
    epoch: u64,
    key: String,
}

/// A link to a shared chat: the server's join URL plus, in its fragment, the
/// end-to-end key material.
#[derive(Clone)]
pub struct ChatShareLink {
    pub session: String,
    pub secret: String,
    pub share: ShareId,
    pub owner: PublicKey,
    pub epoch: u64,
    pub(crate) key: ShareKey,
}

/// Why a link could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// Not a share link at all.
    NotShare,
    /// A newer or older format than this build reads.
    Version,
    /// The payload is not whole or not readable.
    Malformed,
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LinkError::NotShare => "not a share link",
            LinkError::Version => "a different version of the link",
            LinkError::Malformed => "a damaged share link",
        })
    }
}

impl std::error::Error for LinkError {}

impl ChatShareLink {
    /// The same join URL with the key material in its fragment.
    pub fn to_url(&self, join_url: &str) -> String {
        let data = LinkData {
            v: LINK_VERSION,
            share: self.share.0,
            owner: hex(&self.owner.as_bytes()[..]),
            epoch: self.epoch,
            key: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(self.key.bytes()),
        };
        let json = serde_json::to_vec(&data).unwrap_or_default();
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        let mut url = join_url.to_string();
        // Drop any fragment the server link already has.
        if let Some((before, _)) = url.split_once('#') {
            url = before.to_string();
        }
        format!("{url}#{FRAGMENT}{payload}")
    }

    /// Read a link, or say it is not one of ours.
    pub fn from_url(url: &str) -> Result<Self, LinkError> {
        let parsed = url::Url::parse(url).map_err(|_| LinkError::NotShare)?;
        let mut session = None;
        let mut secret = None;
        for (name, value) in parsed.query_pairs() {
            match name.as_ref() {
                "session" => session = Some(value.into_owned()),
                "secret" => secret = Some(value.into_owned()),
                _ => {}
            }
        }
        let (session, secret) = (
            session.ok_or(LinkError::NotShare)?,
            secret.ok_or(LinkError::NotShare)?,
        );
        if session.is_empty() || secret.is_empty() {
            return Err(LinkError::NotShare);
        }
        let fragment = parsed.fragment().ok_or(LinkError::NotShare)?;
        let payload = fragment.strip_prefix(FRAGMENT).ok_or(LinkError::NotShare)?;
        let json = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(payload)
            .map_err(|_| LinkError::Malformed)?;
        let data: LinkData = serde_json::from_slice(&json).map_err(|_| LinkError::Malformed)?;
        if data.v != LINK_VERSION {
            return Err(LinkError::Version);
        }
        let owner = unhex(&data.owner).ok_or(LinkError::Malformed)?;
        let owner = PublicKey::from_slice(&owner).ok_or(LinkError::Malformed)?;
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&data.key)
            .map_err(|_| LinkError::Malformed)?;
        let key: [u8; 32] = bytes.try_into().map_err(|_| LinkError::Malformed)?;
        Ok(Self {
            session,
            secret,
            share: ShareId(data.share),
            owner,
            epoch: data.epoch,
            key: ShareKey::new(key),
        })
    }

    /// The key, for the handshake's pre-shared secret.
    pub fn key(&self) -> &ShareKey {
        &self.key
    }
}

impl fmt::Debug for ChatShareLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatShareLink")
            .field("share", &self.share)
            .field("epoch", &self.epoch)
            .field("key", &"..")
            .finish_non_exhaustive()
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_e2ee::noise::keys::StaticKeypair;

    fn link() -> ChatShareLink {
        ChatShareLink {
            session: "11111111-2222-4333-8444-555555555555".into(),
            secret: "s3cret".into(),
            share: ShareId::new(),
            owner: StaticKeypair::generate().unwrap().public(),
            epoch: 7,
            key: ShareKey::new([9u8; 32]),
        }
    }

    #[test]
    fn a_newer_link_version_is_named_as_such() {
        let newer = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"v":2,"share":"00000000-0000-4000-8000-000000000000","owner":"00","epoch":1,"key":"AA"}"#);
        let url = format!("https://example.test/join?session=1&secret=2#chat-share={newer}");
        assert_eq!(
            ChatShareLink::from_url(&url).unwrap_err(),
            LinkError::Version
        );
    }

    #[test]
    fn generated_keys_are_full_length_and_differ() {
        let a = ShareKey::generate().unwrap();
        let b = ShareKey::generate().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.bytes().len(), 32);
    }

    #[test]
    fn round_trip_and_the_key_stays_in_the_fragment() {
        let made = link();
        let url = made.to_url("https://example.test/join?session=1&secret=2");
        let before = url.split('#').next().unwrap();
        assert!(
            !before.contains(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([9u8; 32]))
        );
        assert!(!before.contains("chat-share"));
        let read = ChatShareLink::from_url(&url).unwrap();
        assert_eq!(read.session, "1");
        assert_eq!(read.secret, "2");
        assert_eq!(read.share, made.share);
        assert_eq!(read.owner, made.owner);
        assert_eq!(read.epoch, made.epoch);
        assert_eq!(read.key, made.key);
    }

    #[test]
    fn a_plain_join_link_or_a_broken_one_is_not_ours() {
        assert_eq!(
            ChatShareLink::from_url("https://example.test/join?session=1&secret=2").unwrap_err(),
            LinkError::NotShare
        );
        let url = link().to_url("https://example.test/join?session=1&secret=2");
        assert_eq!(
            ChatShareLink::from_url(&format!("{url}zz")).unwrap_err(),
            LinkError::Malformed
        );
        let newer = url.replace("#chat-share=", "#chat-share=eyJ2IjoyfQ");
        assert_eq!(
            ChatShareLink::from_url(&newer).unwrap_err(),
            LinkError::Malformed
        );
    }

    #[test]
    fn debug_and_the_url_before_the_fragment_never_show_the_key() {
        let made = link();
        let text = format!("{made:?}");
        assert!(!text.contains("09, 9, 9"));
        assert!(!text.contains(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([9u8; 32])));
        let url = made.to_url("https://example.test/join?session=1&secret=2");
        let (before, after) = url.split_once('#').unwrap();
        assert!(!before.contains(after));
    }
}
