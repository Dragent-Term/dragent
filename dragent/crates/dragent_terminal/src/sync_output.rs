//! Synchronized output (DEC private mode 2026) byte buffering.
//!
//! While an application holds mode 2026 set, it is drawing a frame it does
//! not want painted piecemeal. [`SyncOutputBuffer`] sits in front of the
//! parser in the feed path: bytes after a `CSI ? 2026 h` are held back
//! instead of reaching the grid, and released — in one parser feed, so the
//! whole frame lands atomically — when the matching `CSI ? 2026 l` arrives.
//! Two safety valves keep a misbehaving or crashed writer from wedging the
//! display: held bytes flush anyway after [`SYNC_OUTPUT_TIMEOUT`] (reset by
//! re-activation) or once [`SYNC_OUTPUT_MAX_BYTES`] accumulate.
//!
//! Activation/deactivation is located with a small lexical scanner that
//! mirrors the parser's state rules (sequences inside OSC/APC/DCS strings
//! do not count; a sequence split across feeds is still recognised). The
//! scanner consumes every byte exactly once, in stream order, whether the
//! bytes end up emitted to the parser immediately or held, so its state
//! stays in lockstep with the parser's.

use std::time::{Duration, Instant};

/// How long synchronized output may hold bytes before they flush anyway.
pub(crate) const SYNC_OUTPUT_TIMEOUT: Duration = Duration::from_millis(150);
/// Held-byte ceiling; beyond it the buffered frame flushes anyway.
pub(crate) const SYNC_OUTPUT_MAX_BYTES: usize = 2 * 1024 * 1024;

/// The synchronized-output mode number (`CSI ? 2026 h/l`).
const SYNC_MODE: u32 = 2026;
/// Parser parameter cap, mirrored so an over-long CSI is ignored the same way.
const MAX_PARAMS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyncKind {
    Activate,
    Deactivate,
}

/// A located `CSI ? 2026 h/l` sequence: byte span `[start, end)` within the
/// chunk passed to [`SyncScanner::scan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SyncSpan {
    pub start: usize,
    pub end: usize,
    pub kind: SyncKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    EscapeIntermediate,
    Csi,
    CsiIgnore,
    /// Inside an OSC/APC/DCS/ignored string. `string_osc` marks OSC (BEL
    /// terminates only OSC strings).
    Str,
    StringEsc,
}

/// Lexical scanner reporting `CSI ? 2026 h/l` sequences in a byte stream.
#[derive(Debug, Clone, Default)]
pub(crate) struct SyncScanner {
    state: ScanState,
    string_osc: bool,
    // CSI accumulation.
    csi_private: Option<u8>,
    csi_has_sync_mode: bool,
    csi_param: u32,
    csi_param_started: bool,
    csi_param_count: usize,
    /// Offset of the current sequence's ESC within the scan() call that saw
    /// it (indices are per-call); `None` when the ESC was in an earlier call.
    seq_start: Option<usize>,
}

impl SyncScanner {
    /// Consume `bytes`, returning every synchronized-output toggle found.
    pub(crate) fn scan(&mut self, bytes: &[u8]) -> Vec<SyncSpan> {
        let mut spans = Vec::new();
        self.seq_start = None;
        for (i, &byte) in bytes.iter().enumerate() {
            match self.state {
                ScanState::Ground => {
                    if byte == 0x1b {
                        self.seq_start = Some(i);
                        self.state = ScanState::Escape;
                    }
                }
                ScanState::Escape => self.escape_byte(byte),
                ScanState::EscapeIntermediate => match byte {
                    0x20..=0x2f => {}
                    0x1b => {
                        self.seq_start = Some(i);
                        self.state = ScanState::Escape;
                    }
                    _ => self.state = ScanState::Ground,
                },
                ScanState::Csi => {
                    if let Some(kind) = self.csi_byte(byte) {
                        spans.push(SyncSpan {
                            start: self.seq_start.unwrap_or(0),
                            end: i + 1,
                            kind,
                        });
                    }
                }
                ScanState::CsiIgnore => match byte {
                    0x40..=0x7e => self.state = ScanState::Ground,
                    0x1b => {
                        self.seq_start = Some(i);
                        self.state = ScanState::Escape;
                    }
                    _ => {}
                },
                ScanState::Str => match byte {
                    0x07 if self.string_osc => self.state = ScanState::Ground,
                    0x1b => {
                        self.seq_start = Some(i);
                        self.state = ScanState::StringEsc;
                    }
                    0x18 | 0x1a => self.state = ScanState::Ground,
                    _ => {}
                },
                ScanState::StringEsc => {
                    if byte == b'\\' {
                        self.state = ScanState::Ground;
                    } else {
                        // Not ST: the string aborts and this byte is
                        // reprocessed as the start of an escape sequence.
                        self.state = ScanState::Escape;
                        self.escape_byte(byte);
                    }
                }
            }
        }
        spans
    }

    fn escape_byte(&mut self, byte: u8) {
        match byte {
            b'[' => {
                self.state = ScanState::Csi;
                self.csi_private = None;
                self.csi_has_sync_mode = false;
                self.csi_param = 0;
                self.csi_param_started = false;
                self.csi_param_count = 0;
            }
            b']' => {
                self.state = ScanState::Str;
                self.string_osc = true;
            }
            b'_' | b'P' => {
                self.state = ScanState::Str;
                self.string_osc = false;
            }
            b'X' | b'^' => {
                self.state = ScanState::Str;
                self.string_osc = false;
            }
            0x20..=0x2f => self.state = ScanState::EscapeIntermediate,
            0x1b => {}
            0x00..=0x1a | 0x1c..=0x1f => {}
            _ => self.state = ScanState::Ground,
        }
    }

    /// Feed one byte inside a CSI sequence. Returns the toggle kind when the
    /// byte completes a `CSI ? 2026 h/l`.
    fn csi_byte(&mut self, byte: u8) -> Option<SyncKind> {
        match byte {
            b'0'..=b'9' => {
                if !self.csi_param_started {
                    if self.csi_param_count >= MAX_PARAMS {
                        self.state = ScanState::CsiIgnore;
                        return None;
                    }
                    self.csi_param_count += 1;
                    self.csi_param_started = true;
                    self.csi_param = 0;
                }
                self.csi_param = self
                    .csi_param
                    .saturating_mul(10)
                    .saturating_add(u32::from(byte - b'0'))
                    .min(99_999);
                None
            }
            b';' | b':' => {
                if self.csi_param_started && self.csi_param == SYNC_MODE {
                    self.csi_has_sync_mode = true;
                }
                if !self.csi_param_started {
                    self.csi_param_count += 1;
                }
                self.csi_param_started = false;
                self.csi_param = 0;
                if self.csi_param_count >= MAX_PARAMS {
                    self.state = ScanState::CsiIgnore;
                }
                None
            }
            b'?' | b'>' | b'<' | b'=' => {
                if self.csi_param_count == 0 && self.csi_private.is_none() {
                    self.csi_private = Some(byte);
                } else {
                    self.state = ScanState::CsiIgnore;
                }
                None
            }
            0x20..=0x2f => None,
            0x40..=0x7e => {
                self.state = ScanState::Ground;
                if self.csi_private == Some(b'?')
                    && (self.csi_has_sync_mode
                        || (self.csi_param_started && self.csi_param == SYNC_MODE))
                {
                    match byte {
                        b'h' => return Some(SyncKind::Activate),
                        b'l' => return Some(SyncKind::Deactivate),
                        _ => {}
                    }
                }
                None
            }
            0x1b => {
                self.state = ScanState::Escape;
                None
            }
            0x00..=0x1a | 0x1c..=0x1f => None,
            _ => {
                self.state = ScanState::CsiIgnore;
                None
            }
        }
    }
}

/// Whether `bytes` contain anything besides synchronized-output toggle
/// sequences. Used to decide if a feed warrants a render-revision bump:
/// toggling mode 2026 alone changes no cells.
pub(crate) fn contains_non_sync_bytes(bytes: &[u8]) -> bool {
    let mut scanner = SyncScanner::default();
    let spans = scanner.scan(bytes);
    let covered: usize = spans.iter().map(|s| s.end - s.start).sum();
    covered < bytes.len()
}

/// Byte buffer gating parser feeds while synchronized output is active.
#[derive(Debug, Default)]
pub(crate) struct SyncOutputBuffer {
    scanner: SyncScanner,
    active: bool,
    held: Vec<u8>,
    held_since: Option<Instant>,
}

impl SyncOutputBuffer {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Forget all state (scanner back to ground, nothing held). Used when
    /// operations are applied directly instead of raw bytes, which leaves
    /// the scanner with nothing meaningful to stay in lockstep with.
    pub(crate) fn clear(&mut self) {
        self.scanner = SyncScanner::default();
        self.active = false;
        self.held.clear();
        self.held_since = None;
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    /// `Some(held_len)` while synchronized output is active, else `None`.
    /// The `Some(0)` case (toggle seen, nothing held yet) still counts as
    /// active so callers can suppress wakeups for the whole frame.
    pub(crate) fn buffered_len(&self) -> Option<usize> {
        self.active.then_some(self.held.len())
    }

    /// Where in `chunk` the bytes start that are still held once all of it
    /// was pushed: at the toggle that opens the unfinished frame. `None`
    /// when nothing stays held.
    pub(crate) fn held_from(&self, chunk: &[u8]) -> Option<usize> {
        let mut from = self.active.then_some(0);
        for span in self.scanner.clone().scan(chunk) {
            from = match span.kind {
                SyncKind::Activate => from.or(Some(span.start)),
                SyncKind::Deactivate => None,
            };
        }
        from
    }

    fn flush_held(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.held);
        self.active = false;
        self.held_since = None;
    }

    fn flush_if_capped(&mut self, out: &mut Vec<u8>) {
        if self.active && self.held.len() >= SYNC_OUTPUT_MAX_BYTES {
            self.flush_held(out);
        }
    }

    /// Push one chunk of the byte stream; returns the bytes to feed the
    /// parser now (possibly empty when everything is being held).
    pub(crate) fn push(&mut self, chunk: &[u8], now: Instant) -> Vec<u8> {
        let mut out = Vec::new();
        // Deadline first: an expired hold flushes before this chunk is
        // considered, so a late `…l` simply passes through inactive.
        if self.active
            && self
                .held_since
                .is_some_and(|since| now.duration_since(since) >= SYNC_OUTPUT_TIMEOUT)
        {
            self.flush_held(&mut out);
        }

        let events = self.scanner.scan(chunk);
        let mut pos = 0;
        for span in events {
            match (self.active, span.kind) {
                (false, SyncKind::Activate) => {
                    out.extend_from_slice(&chunk[pos..span.end]);
                    self.active = true;
                    self.held_since = Some(now);
                    self.held.clear();
                    pos = span.end;
                }
                (true, SyncKind::Activate) => {
                    // Re-activation resets the deadline; the toggle itself
                    // is held with the frame it belongs to.
                    self.held.extend_from_slice(&chunk[pos..span.end]);
                    self.held_since = Some(now);
                    pos = span.end;
                    self.flush_if_capped(&mut out);
                }
                (true, SyncKind::Deactivate) => {
                    self.flush_held(&mut out);
                    out.extend_from_slice(&chunk[pos..span.end]);
                    pos = span.end;
                }
                (false, SyncKind::Deactivate) => {}
            }
        }

        if self.active {
            self.held.extend_from_slice(&chunk[pos..]);
            self.flush_if_capped(&mut out);
        } else {
            out.extend_from_slice(&chunk[pos..]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> Instant {
        Instant::now()
    }

    #[test]
    fn scanner_finds_toggles_and_combined_params() {
        let mut s = SyncScanner::default();
        let spans = s.scan(b"pre\x1b[?2026h mid \x1b[?25;2026;1004lpost");
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].kind, SyncKind::Activate);
        assert_eq!(
            &b"pre\x1b[?2026h mid \x1b[?25;2026;1004lpost"[spans[0].start..spans[0].end],
            b"\x1b[?2026h"
        );
        assert_eq!(spans[1].kind, SyncKind::Deactivate);
        assert_eq!(spans[1].end, 32);
        // No private marker, wrong mode, or a query are not toggles.
        let spans = SyncScanner::default().scan(b"\x1b[2026h\x1b[?2027h\x1b[?2026$p\x1b[?2026l");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, SyncKind::Deactivate);
    }

    #[test]
    fn scanner_ignores_toggles_inside_strings() {
        let mut s = SyncScanner::default();
        // Toggle-looking payload inside OSC/APC strings (no interior ESC,
        // which would abort the string just as it aborts the real parser's).
        let spans = s.scan(b"\x1b]0;title ?2026h\x07\x1b_Gdata ?2026l\x1b\\real");
        assert!(
            spans.is_empty(),
            "string payloads must not toggle: {spans:?}"
        );
        let spans = s.scan(b"\x1b[?2026h");
        assert_eq!(spans.len(), 1);
    }

    #[test]
    fn scanner_recognises_toggles_split_across_chunks() {
        let mut s = SyncScanner::default();
        assert!(s.scan(b"text\x1b[?20").is_empty());
        let spans = s.scan(b"26h");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, SyncKind::Activate);
        assert!(s.scan(b"frame\x1b").is_empty());
        assert!(s.scan(b"[?202").is_empty());
        let spans = s.scan(b"6l");
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].kind, SyncKind::Deactivate);
    }

    #[test]
    fn the_unfinished_frame_in_a_chunk_is_found() {
        let mut buf = SyncOutputBuffer::new();
        assert_eq!(buf.held_from(b"plain"), None);
        assert_eq!(buf.held_from(b"ab\x1b[?2026hcd"), Some(2));
        assert_eq!(buf.held_from(b"\x1b[?2026ha\x1b[?2026lb"), None);
        buf.push(b"\x1b[?2026ha", t0());
        assert_eq!(buf.held_from(b"more"), Some(0));
        // One frame ends and the next begins, opened twice.
        let chunk = b"b\x1b[?2026l-\x1b[?2026h\x1b[?2026hc";
        assert_eq!(buf.held_from(chunk), Some(10));
    }

    #[test]
    fn buffer_holds_frame_until_deactivate() {
        let t = t0();
        let mut buf = SyncOutputBuffer::new();
        assert_eq!(buf.push(b"before", t), b"before");
        // Activation passes through; the rest of the frame is held.
        assert_eq!(buf.push(b"\x1b[?2026hpartial", t), b"\x1b[?2026h");
        assert_eq!(buf.buffered_len(), Some(7));
        assert!(buf.push(b" more", t).is_empty());
        assert_eq!(buf.buffered_len(), Some(12));
        // Deactivation flushes held bytes + this chunk in order.
        let out = buf.push(b" frame\x1b[?2026l after", t);
        assert_eq!(out, b"partial more frame\x1b[?2026l after");
        assert_eq!(buf.buffered_len(), None);
    }

    #[test]
    fn buffer_timeout_flushes_and_reactivation_resets_deadline() {
        let t = t0();
        let mut buf = SyncOutputBuffer::new();
        buf.push(b"\x1b[?2026h", t);
        buf.push(b"held", t + Duration::from_millis(100));
        // Re-activation at +100ms resets the 150ms deadline.
        assert!(buf
            .push(b"\x1b[?2026h", t + Duration::from_millis(100))
            .is_empty());
        assert!(buf.push(b"", t + Duration::from_millis(200)).is_empty());
        let out = buf.push(b"", t + Duration::from_millis(260));
        assert_eq!(out, b"held\x1b[?2026h");
        assert_eq!(buf.buffered_len(), None);
    }

    #[test]
    fn buffer_size_cap_flushes_anyway() {
        let t = t0();
        let mut buf = SyncOutputBuffer::new();
        buf.push(b"\x1b[?2026h", t);
        let chunk = vec![b'x'; 64 * 1024];
        let mut flushed = Vec::new();
        for _ in 0..(SYNC_OUTPUT_MAX_BYTES / chunk.len() + 2) {
            flushed.extend(buf.push(&chunk, t));
            if buf.buffered_len().is_none() {
                break;
            }
        }
        assert_eq!(buf.buffered_len(), None, "cap must flush");
        assert!(flushed.len() >= SYNC_OUTPUT_MAX_BYTES);
    }

    #[test]
    fn whole_frame_in_one_chunk_passes_through_atomically() {
        let t = t0();
        let mut buf = SyncOutputBuffer::new();
        let frame = b"a\x1b[?2026hmiddle\x1b[?2026lb";
        assert_eq!(buf.push(frame, t), frame);
        assert_eq!(buf.buffered_len(), None);
    }

    #[test]
    fn stray_deactivate_passes_through_inactive() {
        let t = t0();
        let mut buf = SyncOutputBuffer::new();
        assert_eq!(buf.push(b"\x1b[?2026ltext", t), b"\x1b[?2026ltext");
    }

    #[test]
    fn non_sync_content_detection() {
        assert!(!contains_non_sync_bytes(b"\x1b[?2026h"));
        assert!(!contains_non_sync_bytes(b"\x1b[?2026h\x1b[?2026l"));
        assert!(!contains_non_sync_bytes(b""));
        assert!(contains_non_sync_bytes(b"\x1b[?25l"));
        assert!(contains_non_sync_bytes(b"text"));
        assert!(contains_non_sync_bytes(b"\x1b[?2026hmiddle\x1b[?2026l"));
    }
}
