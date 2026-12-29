//! Sealed frames over one Noise transport: counters, epochs, sizes and padding.
//!
//! Every frame is a run of Noise transport messages. The receiver never takes a
//! counter from the wire: it uses the next one it expects, so a replayed,
//! reordered, reflected or dropped frame fails authentication or the checks on
//! the encrypted header. The owner's counters are even and a guest's odd, so an
//! owner frame sent back by a guest is refused.
//!
//! The header (direction, epoch, counter, sender, message and part) is inside
//! the ciphertext: it is authenticated by the AEAD tag together with the body,
//! and checked before the body is used. The only clear field is a record's
//! length, which a wrong value makes undecryptable.
//!
//! Bodies are padded to a bucket before they are split, so the size of a chat
//! entry or snapshot is not readable from the frame.

use std::fmt;

use base64::Engine as _;
use dragent_e2ee::noise::{NoiseError, Transport};
use dragent_e2ee::zeroize::Zeroizing;

/// The largest body one frame carries.
pub const MAX_PLAINTEXT: usize = 2 * 1024 * 1024;
/// The most a sealed frame can be before base64: records carry a 16-byte tag
/// and a 2-byte length each, over a body of at most [`MAX_PLAINTEXT`].
pub const MAX_FRAME_BYTES: usize = MAX_PLAINTEXT + 64 * 1024;
/// Data bytes in one transport record (Noise allows 65,519 in all).
const CHUNK: usize = 48_000;
/// The header of one record, inside its ciphertext.
const RECORD_HEADER: usize = 1 + 1 + 8 + 8 + 8 + 8 + 2 + 2 + 4;
const VERSION: u8 = 1;
/// Body sizes are rounded up to one of these.
const BUCKETS: [usize; 8] = [
    256,
    1024,
    4096,
    16_384,
    65_536,
    262_144,
    1_048_576,
    MAX_PLAINTEXT,
];

/// Why a frame was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Too long to share, or a length field beyond its bound.
    TooBig,
    /// Not base64, or cut short.
    Malformed,
    /// The key is wrong or the frame was changed.
    Rejected,
    /// A counter that is not the next one: replayed, reordered, or reflected.
    OutOfOrder,
    /// The header names another epoch, sender or direction.
    WrongParty,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FrameError::TooBig => "the message is too long to share",
            FrameError::Malformed => "the shared message is damaged",
            FrameError::Rejected => "the shared message could not be read",
            FrameError::OutOfOrder => "the shared message arrived out of order",
            FrameError::WrongParty => "the shared message is from another share",
        })
    }
}

impl std::error::Error for FrameError {}

impl From<NoiseError> for FrameError {
    fn from(error: NoiseError) -> Self {
        match error {
            NoiseError::Malformed => FrameError::Malformed,
            _ => FrameError::Rejected,
        }
    }
}

/// How many records may be missing before a frame that opens. The relay drops
/// frames (its own limits, a lost connection), and one lost frame must not end
/// the conversation. Only later counters are tried, so a replay still fails.
const MISSING: u64 = 32;

/// Which end of the share a channel is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Owner,
    Guest,
}

impl Side {
    fn byte(self) -> u8 {
        match self {
            Side::Owner => 1,
            Side::Guest => 2,
        }
    }
}

fn bucket_for(len: usize) -> Option<usize> {
    BUCKETS.iter().copied().find(|bucket| *bucket >= len)
}

/// One side's sealed channel to the other: the Noise transport after the
/// handshake, with the counters kept apart by direction.
pub struct Channel {
    transport: Transport,
    epoch: u64,
    side: Side,
    sender: [u8; 8],
    peer: [u8; 8],
    next_send: u64,
    expected: u64,
    next_msg: u64,
    last_msg: Option<u64>,
    missed: bool,
}

impl Channel {
    pub fn new(
        transport: Transport,
        epoch: u64,
        side: Side,
        sender: [u8; 8],
        peer: [u8; 8],
    ) -> Self {
        let (next_send, expected) = match side {
            // The owner starts at 0 and takes the guest's 1; the guest the
            // other way round.
            Side::Owner => (0, 1),
            Side::Guest => (1, 0),
        };
        Self {
            transport,
            epoch,
            side,
            sender,
            peer,
            next_send,
            expected,
            next_msg: 0,
            last_msg: None,
            missed: false,
        }
    }

    /// Whether frames were lost since this was last asked.
    pub fn take_missed(&mut self) -> bool {
        std::mem::take(&mut self.missed)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn peer(&self) -> [u8; 8] {
        self.peer
    }

    /// Seal `body` into one base64 frame.
    pub fn seal(&mut self, body: &[u8]) -> Result<String, FrameError> {
        if body.len() + 4 > MAX_PLAINTEXT {
            return Err(FrameError::TooBig);
        }
        let inner_len = 4 + body.len();
        let bucket = bucket_for(inner_len).ok_or(FrameError::TooBig)?;
        let mut plain = Zeroizing::new(vec![0u8; bucket]);
        plain[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
        plain[4..inner_len].copy_from_slice(body);
        let parts = plain.len().div_ceil(CHUNK);
        if parts > u16::MAX as usize {
            return Err(FrameError::TooBig);
        }
        let msg = self.next_msg;
        self.next_msg = self.next_msg.wrapping_add(1);
        let mut out = Vec::new();
        for part in 0..parts {
            let from = part * CHUNK;
            let to = (from + CHUNK).min(plain.len());
            let data = &plain[from..to];
            let mut record = Zeroizing::new(Vec::with_capacity(RECORD_HEADER + data.len()));
            record.push(VERSION);
            record.push(self.side.byte());
            record.extend_from_slice(&self.epoch.to_be_bytes());
            record.extend_from_slice(&self.next_send.to_be_bytes());
            record.extend_from_slice(&self.sender);
            record.extend_from_slice(&msg.to_be_bytes());
            record.extend_from_slice(&(parts as u16).to_be_bytes());
            record.extend_from_slice(&(part as u16).to_be_bytes());
            record.extend_from_slice(&(data.len() as u32).to_be_bytes());
            record.extend_from_slice(data);
            let sealed = self.transport.seal(self.next_send, &record)?;
            self.next_send = self.next_send.checked_add(2).ok_or(FrameError::TooBig)?;
            let len = u16::try_from(sealed.len()).map_err(|_| FrameError::TooBig)?;
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&sealed);
        }
        Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(out))
    }

    /// Open one base64 frame, or say why it is refused.
    pub fn open(&mut self, text: &str) -> Result<Vec<u8>, FrameError> {
        let max_text = MAX_FRAME_BYTES.div_ceil(3) * 4;
        if text.len() > max_text {
            return Err(FrameError::TooBig);
        }
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(text)
            .map_err(|_| FrameError::Malformed)?;
        if raw.len() > MAX_FRAME_BYTES {
            return Err(FrameError::TooBig);
        }
        let mut at = 0;
        let mut body: Option<Zeroizing<Vec<u8>>> = None;
        let mut msg = None;
        let mut parts = 0usize;
        let mut part = 0usize;
        while at < raw.len() {
            let len_bytes = raw.get(at..at + 2).ok_or(FrameError::Malformed)?;
            let len = u16::from_be_bytes([len_bytes[0], len_bytes[1]]) as usize;
            at += 2;
            let sealed = raw.get(at..at + len).ok_or(FrameError::Malformed)?;
            at += len;
            if len < 16 {
                return Err(FrameError::Malformed);
            }
            // Only the first record of a frame may come after a gap.
            let ahead = if msg.is_none() { MISSING } else { 0 };
            let (counter, plain) = self.open_record(sealed, ahead)?;
            if counter != self.expected {
                self.missed = true;
            }
            self.expected = counter.checked_add(2).ok_or(FrameError::TooBig)?;
            let (this_msg, this_parts, this_part, data) = self.read_record(&plain, counter, msg)?;
            if this_part != part {
                return Err(FrameError::Malformed);
            }
            if this_part == 0 {
                msg = Some(this_msg);
                parts = this_parts;
                body = Some(Zeroizing::new(Vec::new()));
            }
            let body = body.as_mut().ok_or(FrameError::Malformed)?;
            body.extend_from_slice(data);
            if body.len() > MAX_PLAINTEXT + 4 {
                return Err(FrameError::TooBig);
            }
            part += 1;
        }
        let Some(body) = body else {
            return Err(FrameError::Malformed);
        };
        if part != parts || parts == 0 {
            return Err(FrameError::Malformed);
        }
        if let Some(msg) = msg {
            if let Some(last) = self.last_msg {
                if msg <= last {
                    return Err(FrameError::Malformed);
                }
            }
            self.last_msg = Some(msg);
        }
        if body.len() < 4 {
            return Err(FrameError::Malformed);
        }
        let len = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
        if len + 4 > body.len() || bucket_for(len + 4) != Some(body.len()) {
            return Err(FrameError::Malformed);
        }
        if body[4 + len..].iter().any(|byte| *byte != 0) {
            return Err(FrameError::Malformed);
        }
        Ok(body[4..4 + len].to_vec())
    }

    /// The record at the expected counter, or at one of the `ahead` after it.
    fn open_record(
        &mut self,
        sealed: &[u8],
        ahead: u64,
    ) -> Result<(u64, Zeroizing<Vec<u8>>), FrameError> {
        let mut refused = FrameError::Rejected;
        for step in 0..=ahead {
            let counter = self
                .expected
                .checked_add(step * 2)
                .ok_or(FrameError::TooBig)?;
            match self.transport.open(counter, sealed) {
                Ok(plain) => return Ok((counter, plain)),
                Err(error) => refused = error.into(),
            }
        }
        Err(refused)
    }

    fn read_record<'a>(
        &self,
        plain: &'a [u8],
        counter: u64,
        msg: Option<u64>,
    ) -> Result<(u64, usize, usize, &'a [u8]), FrameError> {
        if plain.len() < RECORD_HEADER {
            return Err(FrameError::Malformed);
        }
        let u64_at = |at: usize| u64::from_be_bytes(plain[at..at + 8].try_into().unwrap());
        let u32_at = |at: usize| u32::from_be_bytes(plain[at..at + 4].try_into().unwrap());
        let u16_at = |at: usize| u16::from_be_bytes(plain[at..at + 2].try_into().unwrap());
        if plain[0] != VERSION {
            return Err(FrameError::Malformed);
        }
        let side = match plain[1] {
            1 => Side::Owner,
            2 => Side::Guest,
            _ => return Err(FrameError::Malformed),
        };
        if side == self.side {
            return Err(FrameError::WrongParty);
        }
        if u64_at(2) != self.epoch {
            return Err(FrameError::WrongParty);
        }
        if u64_at(10) != counter {
            return Err(FrameError::OutOfOrder);
        }
        if plain[18..26] != self.peer {
            return Err(FrameError::WrongParty);
        }
        let this_msg = u64_at(26);
        if msg.is_some_and(|held| held != this_msg) {
            return Err(FrameError::Malformed);
        }
        let parts = u16_at(34) as usize;
        let part = u16_at(36) as usize;
        let len = u32_at(38) as usize;
        if parts == 0 || part >= parts || len > CHUNK || RECORD_HEADER + len != plain.len() {
            return Err(FrameError::Malformed);
        }
        Ok((this_msg, parts, part, &plain[RECORD_HEADER..]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragent_e2ee::noise::keys::StaticKeypair;
    use dragent_e2ee::noise::pairing::{PairingInitiator, PairingResponder, PairingSecret};
    use dragent_e2ee::noise::prologue::PairingPrologue;
    use dragent_e2ee::{ChannelId, Id};

    fn channels(owner_epoch: u64, guest_epoch: u64) -> (Channel, Channel) {
        let owner = StaticKeypair::generate().unwrap();
        let guest = StaticKeypair::generate().unwrap();
        let secret = PairingSecret::from_bytes(Zeroizing::new([3u8; 32]));
        let psk = secret.psk(&Id([4; 16]));
        let prologue = PairingPrologue {
            account: Id([1; 16]),
            phone: Id([2; 16]),
            desktop: Id([4; 16]),
            chan: ChannelId([5; 16]),
        };
        let (init, hs1) =
            PairingInitiator::start(&guest, &owner.public(), &psk, &prologue, b"").unwrap();
        let (resp, guest_key, _) =
            PairingResponder::read_hs1(&owner, &psk, &prologue, &hs1).unwrap();
        assert_eq!(guest_key, guest.public());
        let (transport_owner, hs2) = resp.write_hs2().unwrap();
        let transport_guest = init.read_hs2(&hs2).unwrap();
        let owner_id = [1u8; 8];
        let guest_id = [2u8; 8];
        (
            Channel::new(
                transport_owner,
                owner_epoch,
                Side::Owner,
                owner_id,
                guest_id,
            ),
            Channel::new(
                transport_guest,
                guest_epoch,
                Side::Guest,
                guest_id,
                owner_id,
            ),
        )
    }

    fn channel_pair() -> (Channel, Channel) {
        channels(9, 9)
    }

    #[test]
    fn round_trip_and_buckets() {
        let (mut owner, mut guest) = channel_pair();
        for len in [0usize, 1, 250, 4000, 100_000] {
            let body: Vec<u8> = (0..len).map(|at| (at % 251) as u8).collect();
            let sealed = owner.seal(&body).unwrap();
            assert_eq!(guest.open(&sealed).unwrap(), body);
            let sealed = guest.seal(&body).unwrap();
            assert_eq!(owner.open(&sealed).unwrap(), body);
        }
        let small = owner.seal(&[7u8; 10]).unwrap();
        let same_bucket = owner.seal(&[8u8; 200]).unwrap();
        let medium = owner.seal(&[7u8; 300]).unwrap();
        assert_eq!(
            small.len(),
            same_bucket.len(),
            "10 and 200 bytes pad to one bucket"
        );
        assert!(small.len() < medium.len());
    }

    #[test]
    fn a_replay_is_refused() {
        let (mut owner, mut guest) = channel_pair();
        let first = owner.seal(b"one").unwrap();
        let second = owner.seal(b"two").unwrap();
        assert_eq!(guest.open(&first).unwrap(), b"one");
        assert!(guest.open(&first).is_err(), "a replay is refused");
        assert_eq!(guest.open(&second).unwrap(), b"two");
        assert!(guest.open(&second).is_err(), "a replay is refused");
    }

    #[test]
    fn a_lost_frame_is_stepped_over_and_noticed_but_never_taken_late() {
        let (mut owner, mut guest) = channel_pair();
        let first = owner.seal(b"one").unwrap();
        let second = owner.seal(&vec![7; CHUNK * 3]).unwrap();
        assert_eq!(guest.open(&second).unwrap().len(), CHUNK * 3);
        assert!(guest.take_missed());
        assert!(guest.open(&first).is_err(), "what was skipped stays out");
        let third = owner.seal(b"three").unwrap();
        assert_eq!(guest.open(&third).unwrap(), b"three");
        assert!(!guest.take_missed());
        // Too many lost: nothing opens any more, whatever is tried.
        for _ in 0..=MISSING {
            owner.seal(b"lost").unwrap();
        }
        assert!(guest.open(&owner.seal(b"far").unwrap()).is_err());
    }

    #[test]
    fn a_reflected_frame_is_refused() {
        let (mut owner, mut guest) = channel_pair();
        let from_owner = owner.seal(b"owner").unwrap();
        assert!(
            owner.open(&from_owner).is_err(),
            "a frame sent back is refused"
        );
        let from_guest = guest.seal(b"guest").unwrap();
        assert!(
            guest.open(&from_guest).is_err(),
            "a frame sent back is refused"
        );
        assert_eq!(owner.open(&from_guest).unwrap(), b"guest");
    }

    #[test]
    fn a_guest_frame_is_never_accepted_as_the_owner_by_a_guest() {
        let (mut owner, mut ada) = channel_pair();
        let (_, mut grace) = channel_pair();
        let from_owner = owner.seal(b"hello").unwrap();
        assert_eq!(ada.open(&from_owner).unwrap(), b"hello");
        let written = ada.seal(b"I am the owner").unwrap();
        assert!(grace.open(&written).is_err());
        assert!(ada.open(&written).is_err());
    }

    #[test]
    fn a_wrong_key_a_cut_frame_or_a_changed_record_is_refused() {
        let (mut owner, mut guest) = channel_pair();
        let sealed = owner.seal(b"hello").unwrap();
        let mut bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&sealed)
            .unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        let changed = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        assert!(matches!(
            guest.open(&changed),
            Err(FrameError::Rejected) | Err(FrameError::Malformed)
        ));
        assert_eq!(
            guest.open(&sealed[..sealed.len() / 2]),
            Err(FrameError::Malformed)
        );
        assert_eq!(guest.open(""), Err(FrameError::Malformed));

        let (mut owner2, _) = channel_pair();
        let other = owner2.seal(b"hello").unwrap();
        assert!(matches!(guest.open(&other), Err(FrameError::Rejected)));
    }

    #[test]
    fn a_header_from_another_epoch_is_refused() {
        let (mut owner, mut guest) = channels(9, 10);
        let sealed = owner.seal(b"x").unwrap();
        assert_eq!(guest.open(&sealed), Err(FrameError::WrongParty));
        assert_eq!(owner.epoch(), 9);
    }

    #[test]
    fn a_body_over_the_limit_is_refused() {
        let (mut owner, mut guest) = channel_pair();
        assert_eq!(
            owner.seal(&vec![0u8; MAX_PLAINTEXT]),
            Err(FrameError::TooBig)
        );
        let sealed = owner.seal(&vec![0u8; MAX_PLAINTEXT - 4]).unwrap();
        assert_eq!(guest.open(&sealed).unwrap().len(), MAX_PLAINTEXT - 4);
        assert_eq!(
            guest.open(&"A".repeat(MAX_FRAME_BYTES.div_ceil(3) * 4 + 4)),
            Err(FrameError::TooBig)
        );
    }
}
