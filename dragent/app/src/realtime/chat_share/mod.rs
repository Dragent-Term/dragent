//! Sharing one agent chat with a guest, end to end encrypted.
//!
//! The transport is the existing shared-session relay ([`super`]): the owner
//! hosts a session whose title is a fixed neutral word, a guest joins with the
//! link's server secret, and every chat frame travels as
//! `TerminalDelta::Sealed { data }` (owner to guest, broadcast and replayed
//! by the relay's 2,048-frame history). Guest to owner goes as the relay's
//! `AgentQuery`, which `hub.go` only carries from a controller and only up to
//! 64 KiB, so the share's server link is requested with control access while
//! read/write is enforced end to end here. The relay only passes frames
//! through; it never holds a key.
//!
//! ## Keys and the link
//!
//! The owner makes a random 32-byte share key and an X25519 identity key. The
//! share link (the URL fragment only) carries the share id, the owner's public
//! key, a connection epoch and the share key. Nothing in that payload is ever
//! sent to a server, logged, or put in analytics.
//!
//! On every connection the guest and the owner run a Noise `IKpsk1` handshake:
//! the guest is the initiator with a fresh ephemeral static key, the owner is
//! the responder with the identity key from the link, and the pre-shared key
//! comes from the link's share key. The prologue binds the share id, the
//! epoch and both roles. The handshake derives fresh transport keys per
//! direction and per connection, so a reconnect is a new epoch with new keys.
//!
//! ## What a guest can do to another guest
//!
//! Every guest holds the link, so a guest can join again (under a new key and
//! any display name), and can read anything the link itself reveals. It
//! cannot, however, read or write another guest's connection: each guest has
//! its own Noise transport with the owner, keyed per guest. A guest can
//! therefore not forge a frame towards another guest at all (there is no
//! guest-to-guest path), and it cannot make another guest accept a frame as
//! the owner's: owner frames are sealed on that guest's transport, whose
//! remote static is the owner's link key, checked by the guest. Owner-side,
//! every frame is attributed to the static key learned in that guest's
//! handshake; the display name is only a label and writes are refused unless
//! the owner granted write access.
//!
//! A guest can replay frames it received back to the owner. Counters are
//! split by direction (owner even, guest odd) and strictly increasing, so a
//! reflected frame is refused, as are replays and reordered frames.
//!
//! ## What is left out
//!
//! Snapshots and live entries are bounded and newest-first kept, tool output
//! is cut, paths are shortened to the chat's folder (files outside it are
//! dropped), and home paths are masked. Question answers, tool-app pages, pages
//! and sign-in material are never shared.

pub mod frame;
pub mod guest;
pub mod handshake;
pub mod keys;
pub mod owner;
pub mod session;
pub mod snapshot;
pub mod wire;

#[cfg(test)]
mod hub;
#[cfg(test)]
mod tests;

pub use frame::{FrameError, MAX_PLAINTEXT};
pub use guest::{GuestEvent, GuestShare, GuestStatus};
pub use keys::{ChatShareLink, GuestAccess, ShareId, ShareKey};
pub use owner::{HandshakeReply, OwnerEvent, OwnerShare};
pub use wire::{SharedMeta, ToGuest, ToOwner};
