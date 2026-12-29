//! The Noise handshake that opens each guest connection.
//!
//! The guest is the initiator with a fresh ephemeral static key; the owner is
//! the responder with the identity key whose public half is in the link. The
//! pre-shared secret comes from the link's share key, and the prologue binds
//! the share id, the epoch and both roles. The owner learns the guest's static
//! key from the handshake, which is what every later guest frame is
//! attributed to.

use dragent_e2ee::noise::keys::{PublicKey, StaticKeypair};
use dragent_e2ee::noise::pairing::{PairingInitiator, PairingResponder, PairingSecret};
use dragent_e2ee::noise::prologue::PairingPrologue;
use dragent_e2ee::noise::{NoiseError, Transport};
use dragent_e2ee::{ChannelId, Id};

use super::keys::{id16, ShareId, ShareKey};

/// The most a guest's hello may be.
pub const MAX_HELLO: usize = 512;

/// The guest's display name, as it offers it (never trusted).
#[derive(serde::Serialize, serde::Deserialize)]
struct GuestHello {
    #[serde(default)]
    name: String,
}

/// Why a handshake failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeError {
    /// The keys, the prologue or the link do not match.
    Rejected,
    /// A message was cut short or too long.
    Malformed,
}

impl From<NoiseError> for HandshakeError {
    fn from(error: NoiseError) -> Self {
        match error {
            NoiseError::Malformed => HandshakeError::Malformed,
            _ => HandshakeError::Rejected,
        }
    }
}

/// The prologue both sides compute: the share, the epoch and the roles.
pub fn prologue(share: ShareId, epoch: u64) -> PairingPrologue {
    PairingPrologue {
        account: id16(&[b"share", share.0.as_bytes()]),
        phone: id16(&[b"guest"]),
        desktop: id16(&[b"owner"]),
        chan: ChannelId(id16(&[b"epoch", &epoch.to_be_bytes()]).0),
    }
}

fn psk(key: &ShareKey, prologue: &PairingPrologue) -> dragent_e2ee::noise::pairing::PairingPsk {
    PairingSecret::from_bytes(key.zeroizing()).psk(&prologue.desktop)
}

/// The guest's half-open handshake, kept until the owner answers.
pub struct GuestHandshake {
    local: StaticKeypair,
    init: PairingInitiator,
    owner: PublicKey,
}

impl GuestHandshake {
    /// The guest's own short id for this connection.
    pub fn party(&self) -> [u8; 8] {
        party_id(&self.local.public())
    }

    /// Check the owner's reply against the pinned key.
    pub fn finish(self, hs2: &[u8]) -> Result<Transport, HandshakeError> {
        let transport = self.init.read_hs2(hs2)?;
        if !transport.remote_static().ct_eq(&self.owner) {
            return Err(HandshakeError::Rejected);
        }
        Ok(transport)
    }
}

/// The guest's first message, with its name inside.
pub fn guest_start(
    owner: &PublicKey,
    key: &ShareKey,
    share: ShareId,
    epoch: u64,
    name: &str,
) -> Result<(GuestHandshake, Vec<u8>), HandshakeError> {
    let local = StaticKeypair::generate().map_err(|_| HandshakeError::Rejected)?;
    let prologue = prologue(share, epoch);
    let hello = GuestHello {
        name: name.chars().take(80).collect(),
    };
    let payload = serde_json::to_vec(&hello).map_err(|_| HandshakeError::Malformed)?;
    let (init, hs1) =
        PairingInitiator::start(&local, owner, &psk(key, &prologue), &prologue, &payload)?;
    Ok((
        GuestHandshake {
            local,
            init,
            owner: *owner,
        },
        hs1,
    ))
}

/// What the owner gets from one guest's first message.
pub struct AcceptedGuest {
    pub transport: Transport,
    pub guest: PublicKey,
    pub name: String,
    /// The owner's reply.
    pub hs2: Vec<u8>,
}

/// The owner reads a guest's first message and answers it.
pub fn owner_accept(
    identity: &StaticKeypair,
    key: &ShareKey,
    share: ShareId,
    epoch: u64,
    hs1: &[u8],
) -> Result<AcceptedGuest, HandshakeError> {
    if hs1.len() < 48 || hs1.len() > MAX_HELLO + 4096 {
        return Err(HandshakeError::Malformed);
    }
    let prologue = prologue(share, epoch);
    let (responder, guest, payload) =
        PairingResponder::read_hs1(identity, &psk(key, &prologue), &prologue, hs1)?;
    let name = if payload.len() > MAX_HELLO {
        return Err(HandshakeError::Malformed);
    } else {
        serde_json::from_slice::<GuestHello>(&payload)
            .map(|hello| hello.name)
            .unwrap_or_default()
    };
    let (transport, hs2) = responder.write_hs2()?;
    Ok(AcceptedGuest {
        transport,
        guest,
        name,
        hs2,
    })
}

/// The 8-byte short id a party is attributed by.
pub fn party_id(key: &PublicKey) -> [u8; 8] {
    super::keys::short_id(&[b"party", key.as_bytes()])
}

/// An id from text, for prologues and tests.
pub fn id_of(text: &str) -> Id {
    id16(&[text.as_bytes()])
}

/// The prefix of a guest's first handshake message on the wire.
pub const HELLO_PREFIX: &str = "cs1.";
/// The prefix of the owner's reply.
pub const REPLY_PREFIX: &str = "cs2.";
/// The owner's connection came back: guests join again, for what they missed.
/// It carries nothing, so a relay that sends it only makes them ask again.
pub const REJOIN: &str = "cs3.";

fn b64(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn from_b64(text: &str, prefix: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.strip_prefix(prefix)?)
        .ok()
}

/// A guest's hello as text, for the relay's query field.
pub fn hello_text(hs1: &[u8]) -> String {
    format!("{HELLO_PREFIX}{}", b64(hs1))
}

/// The owner's reply as text, for a sealed delta. The guest's short id lets
/// a guest skip replies meant for other guests replayed from the relay's
/// history.
pub fn reply_text(guest: [u8; 8], hs2: &[u8]) -> String {
    format!("{REPLY_PREFIX}{}.{}", super::keys::hex(&guest), b64(hs2))
}

pub fn read_hello(text: &str) -> Option<Vec<u8>> {
    from_b64(text, HELLO_PREFIX)
}

pub fn read_reply(text: &str) -> Option<([u8; 8], Vec<u8>)> {
    let rest = text.strip_prefix(REPLY_PREFIX)?;
    let (guest, payload) = rest.split_once('.')?;
    let guest = super::keys::unhex(guest)?;
    let guest: [u8; 8] = guest.try_into().ok()?;
    use base64::Engine as _;
    let hs2 = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    Some((guest, hs2))
}
