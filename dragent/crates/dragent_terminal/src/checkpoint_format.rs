//! Framing for display checkpoints (see `Emulator::display_checkpoint`).
//!
//! A checkpoint is the emulator's interpreter state encoded with bincode,
//! which has no field names or defaults: any change to the interpreter's
//! serialized shape (a new cell attribute, a new cursor field) makes older
//! bytes unreadable, and occasionally readable as garbage. The terminal
//! service, the app and remote runtimes can be different builds, so every
//! checkpoint carries this header and a build only reads its own format.
//! Readers treat [`FOREIGN_CHECKPOINT`] as "start blank and keep going",
//! never as a dead terminal.
//!
//! Bump [`FORMAT`] whenever the interpreter's serialized layout changes.
//! The `layout_fingerprint_is_pinned` test fails when it does, as a reminder.

/// Magic bytes that open every display checkpoint.
const MAGIC: &[u8; 4] = b"DCK\0";
/// Current interpreter layout. 2: underline colour/style, per-screen cursor.
/// 3: OSC 8 hyperlink registry (`Interpreter::hyperlinks`).
pub const FORMAT: u16 = 3;
/// Error prefix for a checkpoint written by a build with another layout.
pub const FOREIGN_CHECKPOINT: &str = "terminal checkpoint from another build";

pub(crate) fn header() -> Vec<u8> {
    let mut out = Vec::with_capacity(4096);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out
}

/// The interpreter bytes after a header of this build's format.
pub(crate) fn strip_header(bytes: &[u8]) -> Result<&[u8], String> {
    let Some(rest) = bytes.strip_prefix(MAGIC.as_slice()) else {
        return Err(format!("{FOREIGN_CHECKPOINT} (no format header)"));
    };
    let (version, body) = rest
        .split_first_chunk::<2>()
        .ok_or_else(|| format!("{FOREIGN_CHECKPOINT} (truncated header)"))?;
    let version = u16::from_le_bytes(*version);
    if version != FORMAT {
        return Err(format!(
            "{FOREIGN_CHECKPOINT} (format {version}, expected {FORMAT})"
        ));
    }
    Ok(body)
}

/// Whether `error` (from restoring a checkpoint) means only that the bytes
/// came from a build with another layout, so a blank screen is the right
/// recovery.
pub fn is_foreign(error: &str) -> bool {
    error.contains(FOREIGN_CHECKPOINT)
}

/// Whether a checkpoint's header alone proves it came from another build
/// (missing, truncated, or a different format version). Lets a caller fetch a
/// version-independent screen snapshot before deciding to go blank, without
/// spending a decode attempt. A mangled body under this build's header reads
/// as foreign only once decoding is tried.
pub fn header_is_foreign(bytes: &[u8]) -> bool {
    strip_header(bytes)
        .err()
        .is_some_and(|error| is_foreign(&error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Emulator;

    #[test]
    fn round_trip_and_foreign_rejection() {
        let mut emulator = Emulator::new(4, 10);
        emulator.feed(b"hello \x1b[4:3mcurly\x1b[0m");
        let bytes = emulator.display_checkpoint().unwrap();
        let mut restored = Emulator::new(1, 1);
        restored.restore_display_checkpoint(&bytes).unwrap();
        assert_eq!(restored.dimensions(), (4, 10));

        // Pre-header checkpoint (older builds): rejected as foreign.
        let legacy = &bytes[6..];
        let error = restored.restore_display_checkpoint(legacy).unwrap_err();
        assert!(is_foreign(&error), "{error}");

        // Same magic, other format.
        let mut other = bytes.clone();
        other[4] = FORMAT as u8 + 1;
        let error = restored.restore_display_checkpoint(&other).unwrap_err();
        assert!(is_foreign(&error), "{error}");

        // Right header, mangled body.
        let mut mangled = bytes[..6].to_vec();
        mangled.extend_from_slice(&[0xff; 7]);
        let error = restored.restore_display_checkpoint(&mangled).unwrap_err();
        assert!(is_foreign(&error), "{error}");
    }

    #[test]
    fn header_detection_matches_restore_rejection() {
        let mut emulator = Emulator::new(2, 3);
        emulator.feed(b"hi");
        let bytes = emulator.display_checkpoint().unwrap();
        assert!(!header_is_foreign(&bytes));
        // Older builds wrote the same body with no header at all.
        assert!(header_is_foreign(&bytes[6..]));
        assert!(header_is_foreign(b"DCK"));
        let mut other = bytes.clone();
        other[4] = FORMAT as u8 + 1;
        assert!(header_is_foreign(&other));
    }

    /// Fails when the interpreter's serialized layout changes. When it does:
    /// bump [`FORMAT`], then update the pinned value below.
    #[test]
    fn layout_fingerprint_is_pinned() {
        let mut emulator = Emulator::new(2, 3);
        emulator.feed(b"\x1b[4:3;58:2::1:2:3mx\x1b[0m");
        let bytes = emulator.display_checkpoint().unwrap();
        let body = strip_header(&bytes).unwrap();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in body {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        assert_eq!(
            (FORMAT, body.len(), hash),
            (3, 159, 6200337898880957964),
            "interpreter layout changed: bump checkpoint_format::FORMAT and re-pin"
        );
    }
}
