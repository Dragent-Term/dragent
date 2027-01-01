//! Daemon-owned display state and query replies. Colour queries are answered
//! here too: apps send one followed by a device query as a marker, and treat an
//! answer that arrives after the marker's as no answer at all. The UI still
//! handles bells and images during migration.
use crate::screen_protocol::{
    ScreenColor, ScreenCursorShape, ScreenPen, ScreenRow, ScreenSpan, TerminalColors,
    TerminalScreen,
};
use dragent_terminal::{Color, CursorShape, Emulator, HookEvent, TermEvent, TermMode};

pub(crate) struct SessionScreen {
    emulator: Emulator,
    offset: u64,
    complete: bool,
    repaint_needed: bool,
    title: String,
    cwd: String,
    replay: std::collections::VecDeque<crate::screen_protocol::OperationFrame>,
    replay_bytes: usize,
    shell_ready: bool,
    starting: Option<String>,
    replies: Vec<Vec<u8>>,
    command: Option<String>,
    colors: TerminalColors,
    /// What the running program was last told, for a UI attaching later.
    answered_colors: Option<TerminalColors>,
    /// A synchronized-output frame being coalesced: raw bytes and decoded
    /// operations accumulate here until the emulator releases the frame,
    /// then publish as one operation frame instead of one per chunk.
    sync_pending: Option<PendingFrame>,
}

/// Largest operation-frame payload a checkpoint may carry. Ordinary feeds
/// arrive in 4 KiB chunks; a coalesced synchronized frame can hold up to
/// the emulator's 2 MiB buffer plus one chunk.
const MAX_FRAME_DATA: usize = 2 * 1024 * 1024 + 4096;
/// Total checkpoint memory bound: the replay budget plus one coalesced frame.
const MAX_CHECKPOINT_MEMORY: usize = 512 * 1024 + MAX_FRAME_DATA;

struct PendingFrame {
    base: u64,
    data: Vec<u8>,
    operations: Vec<dragent_terminal::operations::Operation>,
}

impl SessionScreen {
    pub(crate) fn mark_incomplete(&mut self) {
        self.complete = false;
    }
    /// True once after adopting a session whose screen couldn't be read:
    /// the program should be asked to repaint (a size change does that).
    pub(crate) fn take_repaint_needed(&mut self) -> bool {
        std::mem::take(&mut self.repaint_needed)
    }
    pub(crate) fn new(rows: u16, cols: u16, cwd: String, offset: u64) -> Self {
        // Zero means unlimited; retain a bounded history for normal-screen reflow.
        let mut emulator = Emulator::with_scrollback(rows as usize, cols as usize, 2_000);
        emulator.set_audible_bell(false);
        Self {
            emulator,
            offset,
            complete: offset == 0,
            repaint_needed: false,
            title: String::new(),
            cwd,
            replay: Default::default(),
            replay_bytes: 0,
            shell_ready: false,
            starting: None,
            replies: Vec::new(),
            command: None,
            colors: TerminalColors::default(),
            answered_colors: None,
            sync_pending: None,
        }
    }

    /// `shell` was spawned with integration and has not shown its first prompt.
    pub(crate) fn mark_starting(&mut self, shell: String) {
        if !self.shell_ready {
            self.starting = Some(shell);
        }
    }

    /// Feed output and return the frame to publish. While synchronized
    /// output (DEC 2026) is coalescing, this returns an empty frame at the
    /// current offset; callers that publish live frames should use
    /// [`Self::feed_maybe`] and skip publishing `None`.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> crate::screen_protocol::OperationFrame {
        self.feed_maybe(bytes)
            .unwrap_or(crate::screen_protocol::OperationFrame {
                base: self.offset,
                resume: None,
                data: Vec::new(),
                operations: Default::default(),
            })
    }

    /// Feed output, returning the publishable frame if one completed.
    /// Bytes arriving while synchronized output is active are coalesced
    /// with the frame that opened it (their operations are already held
    /// by the emulator and release atomically), so mirrors apply the
    /// whole frame at once instead of tearing mid-frame. An empty
    /// `bytes` is the PTY loop's deadline tick.
    pub(crate) fn feed_maybe(
        &mut self,
        bytes: &[u8],
    ) -> Option<crate::screen_protocol::OperationFrame> {
        self.feed_maybe_at(bytes, std::time::Instant::now())
    }

    pub(crate) fn feed_maybe_at(
        &mut self,
        bytes: &[u8],
        now: std::time::Instant,
    ) -> Option<crate::screen_protocol::OperationFrame> {
        // Every finished frame is published with the chunk that finishes it,
        // also when the next one begins in that chunk: a program that draws
        // without a pause is hardly ever between two frames at a chunk's end.
        // What stays held starts at its opening toggle, so the screen is
        // always exactly what was published.
        let mut done = None;
        if self.sync_pending.is_some() {
            self.feed_part(&[], now, &mut done);
        }
        let held = self.emulator.sync_held_from(bytes).unwrap_or(bytes.len());
        let (shown, held) = bytes.split_at(held);
        for part in [shown, held] {
            if !part.is_empty() {
                self.feed_part(part, now, &mut done);
            }
        }
        let done = done?;
        let frame = crate::screen_protocol::OperationFrame {
            base: done.base,
            resume: None,
            data: done.data,
            operations: std::sync::Arc::new(done.operations),
        };
        self.record_replay(frame.clone());
        Some(frame)
    }

    /// Feed `bytes`; what they finish joins `done`, what stays held waits in
    /// `sync_pending`.
    fn feed_part(&mut self, bytes: &[u8], now: std::time::Instant, done: &mut Option<PendingFrame>) {
        let base = self.offset;
        let operations = self.emulator.feed_recorded_at(bytes, now);
        self.offset += bytes.len() as u64;
        // Device/cursor queries are answered even with no renderer attached.
        for event in self.emulator.take_events() {
            match event {
                TermEvent::Reply(bytes) => self.replies.push(bytes),
                TermEvent::ColorQuery { index } => {
                    let rgb = if index == 10 {
                        self.colors.foreground
                    } else {
                        self.colors.background
                    };
                    self.replies
                        .push(dragent_terminal::color_query_report(index, rgb));
                    self.answered_colors = Some(self.colors);
                }
                TermEvent::ColorSchemeQuery => self
                    .replies
                    .push(dragent_terminal::color_scheme_report(self.colors.is_dark)),
                TermEvent::TitleChanged(title) => self.title = title,
                TermEvent::Hook(HookEvent::Precmd { cwd, .. }) => {
                    self.cwd = cwd;
                    self.shell_ready = true;
                    self.starting = None;
                    self.command = None;
                    self.answered_colors = None;
                }
                TermEvent::Hook(HookEvent::Preexec { command }) => {
                    self.command = Some(command);
                    self.answered_colors = None;
                }
                // Cursor shape is derived from the emulator at snapshot time
                // (per-screen DECSCUSR), so alt-screen enter/exit and
                // command-boundary resets land correctly without tracking
                // events here.
                TermEvent::CursorShape(_) => {}
                _ => {}
            }
        }

        let mut part = self.sync_pending.take().unwrap_or(PendingFrame {
            base,
            data: Vec::new(),
            operations: Vec::new(),
        });
        part.data.extend_from_slice(bytes);
        part.operations.extend(operations);
        if self.emulator.synchronized_output_active() {
            self.sync_pending = Some(part);
            return;
        }
        match done {
            Some(done) => {
                done.data.append(&mut part.data);
                done.operations.append(&mut part.operations);
            }
            None => *done = Some(part),
        }
    }

    /// Where published output ends: the frame still held starts here.
    fn published_end(&self) -> u64 {
        self.sync_pending.as_ref().map_or(self.offset, |pending| pending.base)
    }

    fn record_replay(&mut self, frame: crate::screen_protocol::OperationFrame) {
        self.replay_bytes += frame.memory_size();
        self.replay.push_back(frame);
        // Bound decoded memory too: a few raw bytes can finish a large OSC.
        // A single coalesced frame is kept whole even past the budget.
        while self.replay_bytes > 512 * 1024 && self.replay.len() > 1 {
            let old = self.replay.pop_front().unwrap();
            self.replay_bytes -= old.memory_size();
        }
    }

    /// Bytes held by the emulator's synchronized-output buffer, when active.
    pub(crate) fn sync_buffered_len(&self) -> Option<usize> {
        self.emulator.sync_buffered_len()
    }

    pub(crate) fn shell_ready(&self) -> bool {
        self.shell_ready
    }
    /// Adopt the terminal's colours. Returns the report to send the running app
    /// when the scheme flipped and it asked to hear about that.
    pub(crate) fn set_colors(&mut self, colors: TerminalColors) -> Option<Vec<u8>> {
        let flipped = self.colors.is_dark != colors.is_dark;
        self.colors = colors;
        let wanted = self
            .emulator
            .mode()
            .contains(TermMode::COLOR_SCHEME_UPDATES);
        (flipped && wanted).then(|| dragent_terminal::color_scheme_report(colors.is_dark))
    }

    pub(crate) fn take_replies(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.replies)
    }

    pub(crate) fn operation_checkpoint(&self) -> crate::screen_protocol::OperationCheckpoint {
        // A frame still being coalesced travels as the last checkpoint
        // frame, so a successor daemon replays it whole on release.
        let mut frames: Vec<_> = self.replay.iter().cloned().collect();
        if let Some(pending) = &self.sync_pending {
            frames.push(crate::screen_protocol::OperationFrame {
                base: pending.base,
                resume: None,
                data: pending.data.clone(),
                operations: std::sync::Arc::new(pending.operations.clone()),
            });
        }
        crate::screen_protocol::OperationCheckpoint {
            parser: self.emulator.parser_checkpoint(),
            frames,
            resume: self.resume().ok(),
        }
    }

    pub(crate) fn restore_operations(
        &mut self,
        checkpoint: crate::screen_protocol::OperationCheckpoint,
    ) -> Result<(), String> {
        let mut previous = None;
        let mut memory = 0usize;
        for frame in &checkpoint.frames {
            if frame.data.is_empty()
                || frame.data.len() > MAX_FRAME_DATA
                || previous.is_some_and(|end| end != frame.base)
            {
                return Err("invalid terminal operation replay checkpoint".into());
            }
            previous = Some(frame.end());
            memory = memory.saturating_add(frame.memory_size());
        }
        if previous.is_some_and(|end| end != self.offset) || memory > MAX_CHECKPOINT_MEMORY {
            return Err("terminal operation checkpoint exceeds replay bounds".into());
        }
        self.emulator.restore_parser_checkpoint(checkpoint.parser)?;
        if let Some(resume) = checkpoint.resume {
            if let Err(error) = self.emulator.restore_display_checkpoint(&resume.display) {
                if !dragent_terminal::checkpoint_format::is_foreign(&error) {
                    return Err(error);
                }
                // A predecessor from another build: its screen layout can't
                // be read here, but its process is fine. Keep the session on
                // a blank screen; the adopter asks the program to repaint.
                log::warn!("adopting a terminal with a blank screen: {error}");
                self.repaint_needed = true;
            }
            self.shell_ready = resume.shell_ready || resume.command.is_some();
            // An adopted shell is treated as started: no startup queue
            // survives a daemon handoff, so input must reach it directly.
            self.starting = None;
            self.cwd = resume.cwd;
            self.command = resume.command;
            self.complete = true;
        }
        self.replay = checkpoint.frames.into();
        self.replay_bytes = memory;
        Ok(())
    }

    pub(crate) fn replay_since(&self, offset: u64) -> Result<Vec<crate::fanout::Delivery>, String> {
        if offset > self.offset {
            return Err("terminal operation offset is ahead of output".into());
        }
        let inside = |f: &crate::screen_protocol::OperationFrame| f.base < offset && offset < f.end();
        if offset == 0
            || offset > self.published_end()
            || self.replay.front().is_some_and(|frame| offset < frame.base)
            || self.replay.iter().any(inside)
        {
            // Too far back, or inside a frame: frames are applied whole, so
            // the client starts again from the screen.
            // Capture and subscribe under the registry's output lock: no
            // output can slip between the checkpoint and live subscription.
            return Ok(vec![crate::fanout::Delivery::Operations(
                crate::screen_protocol::OperationFrame {
                    base: self.published_end(),
                    data: Vec::new(),
                    operations: Default::default(),
                    resume: Some(self.resume()?),
                },
            )]);
        }
        Ok(self
            .replay
            .iter()
            .filter(|f| f.end() > offset)
            .cloned()
            .map(crate::fanout::Delivery::Operations)
            .collect())
    }

    pub(crate) fn resize(&mut self, rows: u16, cols: u16) {
        if self.emulator.dimensions() != (rows as usize, cols as usize) {
            self.emulator.resize(rows as usize, cols as usize);
        }
    }

    fn resume(&self) -> Result<crate::screen_protocol::TerminalResume, String> {
        if !self.complete {
            return Err("terminal state unavailable after legacy daemon handoff; refusing incomplete reattachment".into());
        }
        Ok(crate::screen_protocol::TerminalResume {
            display: self
                .emulator
                .display_checkpoint()
                .map_err(|error| format!("terminal state unavailable: {error}"))?,
            cwd: self.cwd.clone(),
            command: self.command.clone(),
            shell_ready: self.shell_ready,
            starting: self.starting.clone().filter(|_| !self.shell_ready),
            answered_colors: self.answered_colors,
        })
    }

    pub(crate) fn snapshot(&self) -> Result<TerminalScreen, String> {
        let (rows, cols) = self.emulator.dimensions();
        // Bound lock hold time and JSON expansion for pathological dimensions.
        if rows.saturating_mul(cols) > 65_536 {
            return Err("terminal viewport exceeds snapshot cell limit".into());
        }
        let alternate_screen = self.emulator.alt_screen_active();
        let grid = if alternate_screen {
            self.emulator.alt_grid()
        } else {
            self.emulator.grid()
        };
        let lines = grid
            .screen_styled_lines()
            .into_iter()
            .map(|line| ScreenRow {
                wrapped: line.wrapped,
                spans: line
                    .spans
                    .into_iter()
                    .map(|span| {
                        let hyperlink = (span.hyperlink_id != 0)
                            .then(|| self.emulator.hyperlink(span.hyperlink_id))
                            .flatten();
                        ScreenSpan {
                            text: span.text,
                            foreground: color(span.style.fg),
                            background: color(span.style.bg),
                            flags: span.style.flags.bits(),
                            underline_color: span.style.underline_color.map(color),
                            hyperlink_id: hyperlink.map(|(id, _)| id.to_string()),
                            hyperlink_uri: hyperlink.map(|(_, uri)| uri.to_string()),
                        }
                    })
                    .collect(),
            })
            .collect();
        let (cursor_row, cursor_col) = self.emulator.cursor_position();
        let mode = self.emulator.mode();
        Ok(TerminalScreen {
            revision: self.emulator.render_revision(),
            output_offset: self.published_end(),
            complete: self.complete,
            rows: rows as u16,
            cols: cols as u16,
            cursor_row: cursor_row as u16,
            cursor_col: cursor_col as u16,
            cursor_visible: self.emulator.cursor_visible(),
            cursor_shape: screen_cursor_shape(self.emulator.cursor_shape()),
            alternate_screen,
            // Why separate booleans: the phone reads modes without decoding
            // the raw mode word, and old daemons omit them (serde default).
            mouse_reporting: mode.intersects(TermMode::MOUSE_MODE),
            sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            parser_ground: self.emulator.parser_is_ground(),
            parser_prefix: self.emulator.parser_pending_prefix(),
            scroll_region: Some((
                grid.scroll_region_top() as u16,
                grid.scroll_region_bottom() as u16,
            )),
            saved_cursor: grid.saved_cursor().map(|(r, c)| (r as u16, c as u16)),
            pen: {
                let style = self.emulator.current_pen();
                ScreenPen {
                    foreground: color(style.fg),
                    background: color(style.bg),
                    flags: style.flags.bits(),
                    underline_color: style.underline_color.map(color),
                }
            },
            pending_wrap: grid
                .pending_wrap()
                .then(|| {
                    let row = grid.screen_rows().get(cursor_row)?;
                    let mut col = cursor_col;
                    let spacer = |c: usize| {
                        row.cells.get(c).is_some_and(|cell| {
                            cell.flags
                                .contains(dragent_terminal::Flags::WIDE_CHAR_SPACER)
                        })
                    };
                    if col > 0 && spacer(col) {
                        col -= 1;
                    }
                    let cell = row.cells.get(col)?;
                    let hyperlink = if cell.hyperlink_id() == 0 {
                        None
                    } else {
                        self.emulator.hyperlink(cell.hyperlink_id())
                    };
                    Some((
                        col as u16,
                        ScreenSpan {
                            // Combining marks cannot be re-attached at the edge.
                            text: cell.ch.to_string(),
                            foreground: color(cell.fg),
                            background: color(cell.bg),
                            flags: (cell.flags & dragent_terminal::Flags::SGR_MASK).bits(),
                            underline_color: cell
                                .extra()
                                .and_then(|e| e.underline_color)
                                .map(color),
                            hyperlink_id: hyperlink.map(|(id, _)| id.to_string()),
                            hyperlink_uri: hyperlink.map(|(_, uri)| uri.to_string()),
                        },
                    ))
                })
                .flatten(),
            modes: mode.bits(),
            title: self.title.clone(),
            cwd: self.cwd.clone(),
            lines,
        })
    }
}

fn screen_cursor_shape(shape: CursorShape) -> ScreenCursorShape {
    match shape {
        CursorShape::Default => ScreenCursorShape::Default,
        CursorShape::BlinkingBlock => ScreenCursorShape::BlinkingBlock,
        CursorShape::SteadyBlock => ScreenCursorShape::SteadyBlock,
        CursorShape::BlinkingUnderline => ScreenCursorShape::BlinkingUnderline,
        CursorShape::SteadyUnderline => ScreenCursorShape::SteadyUnderline,
        CursorShape::BlinkingBar => ScreenCursorShape::BlinkingBar,
        CursorShape::SteadyBar => ScreenCursorShape::SteadyBar,
    }
}

fn color(color: Color) -> ScreenColor {
    match color {
        Color::Default => ScreenColor::Default,
        Color::Named(n) => ScreenColor::Indexed(n.index()),
        Color::Indexed(n) => ScreenColor::Indexed(n),
        Color::Rgb(r, g, b) => ScreenColor::Rgb(r, g, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> TerminalColors {
        TerminalColors {
            foreground: (0, 0, 0),
            background: (250, 250, 250),
            is_dark: false,
        }
    }

    #[test]
    fn colour_queries_are_answered_in_order_with_the_marker_after_them() {
        let mut screen = SessionScreen::new(24, 80, String::new(), 0);
        screen.set_colors(light());
        screen.feed(b"\x1b]11;?\x1b\\\x1b[c");
        assert_eq!(
            screen.take_replies(),
            vec![
                b"\x1b]11;rgb:fafa/fafa/fafa\x1b\\".to_vec(),
                b"\x1b[?6c".to_vec(),
            ]
        );
        screen.feed(b"\x1b[?996n");
        assert_eq!(screen.take_replies(), vec![b"\x1b[?997;2n".to_vec()]);
    }

    #[test]
    fn what_the_running_program_was_told_survives_a_theme_change() {
        let mut screen = SessionScreen::new(24, 80, String::new(), 0);
        screen.feed(b"\x1b]11;?\x1b\\");
        screen.set_colors(light());
        assert_eq!(screen.answered_colors, Some(TerminalColors::default()));
        screen.feed(b"\x1b]11;?\x1b\\");
        assert_eq!(screen.answered_colors, Some(light()));
    }

    #[test]
    fn a_scheme_flip_is_announced_only_to_an_app_that_asked() {
        let mut screen = SessionScreen::new(24, 80, String::new(), 0);
        assert_eq!(screen.set_colors(light()), None);
        screen.feed(b"\x1b[?2031h");
        // A new colour in the same scheme is not a flip.
        assert_eq!(
            screen.set_colors(TerminalColors {
                background: (240, 240, 240),
                ..light()
            }),
            None
        );
        assert_eq!(
            screen.set_colors(TerminalColors::default()),
            Some(b"\x1b[?997;1n".to_vec())
        );
    }

    #[test]
    fn reconnect_restores_running_command_and_modes_after_replay_eviction() {
        let mut screen = SessionScreen::new(4, 40, "/repo".into(), 0);
        screen.feed(b"\x1b]7979;precmd;0;/repo\x07\x1b]7979;preexec;claude --resume abc\x07");
        screen.feed(b"primary\x1b[?1049h\x1b[?1006h\x1b[?1000h\x1b[?2004h\x1b[>1uagent waiting");
        for _ in 0..600 {
            screen.feed(&[0; 1024]);
        }
        assert!(screen.replay.front().unwrap().base > 0);
        let replay = screen.replay_since(0).unwrap();
        let crate::fanout::Delivery::Operations(frame) = &replay[0] else {
            panic!("missing checkpoint")
        };
        assert_eq!(frame.base, screen.offset);
        assert!(frame.data.is_empty());
        let resume = frame.resume.as_ref().unwrap();
        assert_eq!(resume.command.as_deref(), Some("claude --resume abc"));
        let mut restored = Emulator::new(1, 1);
        restored
            .restore_display_checkpoint(&resume.display)
            .unwrap();
        assert!(restored.alt_screen_active());
        assert_eq!(restored.mode(), screen.emulator.mode());
        assert_eq!(
            restored.keyboard_stack_depth(),
            screen.emulator.keyboard_stack_depth()
        );
        assert_eq!(
            restored.cursor_position(),
            screen.emulator.cursor_position()
        );
        assert!(
            restored.take_events().is_empty(),
            "checkpoint must not replay replies/hooks"
        );
        restored.feed(b"\x1b[?1049l");
        assert!(restored.grid().screen_styled_lines()[0]
            .plain_text()
            .contains("primary"));
        let checkpoint = screen.operation_checkpoint();
        let mut adopted = SessionScreen::new(4, 40, String::new(), screen.offset);
        adopted.restore_operations(checkpoint).unwrap();
        assert!(adopted.complete);
        assert_eq!(adopted.command, screen.command);
        assert!(adopted.emulator.alt_screen_active());
        adopted.feed(b"\x1b[?1049l\x1b]7979;precmd;0;/repo\x07");
        assert!(adopted.command.is_none());
    }

    #[test]
    fn predecessor_from_another_build_is_adopted_on_a_blank_screen() {
        let mut screen = SessionScreen::new(4, 40, "/repo".into(), 0);
        screen.feed(b"\x1b]7979;preexec;claude\x07\x1b[?1049hagent");
        let mut checkpoint = screen.operation_checkpoint();
        let resume = checkpoint.resume.as_mut().unwrap();
        // An older build wrote its interpreter without a format header.
        resume.display.drain(..6);
        let mut adopted = SessionScreen::new(4, 40, String::new(), screen.offset);
        adopted.restore_operations(checkpoint).unwrap();
        assert!(adopted.complete);
        assert_eq!(adopted.command.as_deref(), Some("claude"));
        assert!(
            adopted.take_repaint_needed(),
            "the program must be asked to redraw"
        );
        assert!(!adopted.take_repaint_needed());
        assert!(adopted.resume().is_ok(), "clients can attach to it");
    }

    fn text(screen: &TerminalScreen) -> String {
        screen
            .lines
            .iter()
            .flat_map(|row| &row.spans)
            .map(|span| span.text.as_str())
            .collect()
    }

    #[test]
    fn fragmented_output_preserves_unicode_style_cursor_and_modes() {
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        let data = "\x1b]0;Agent\x07\x1b[?1049h\x1b[?1000h\x1b[?1006h\x1b[?2004h\x1b[38;2;1;2;3m日本 e\u{301}\x1b[3;7H\x1b[6 q";
        for byte in data.as_bytes() {
            screen.feed(&[*byte]);
        }
        let snapshot = screen.snapshot().unwrap();
        assert!(snapshot.complete);
        assert!(snapshot.alternate_screen);
        assert_eq!(snapshot.output_offset, data.len() as u64);
        assert_eq!(snapshot.title, "Agent");
        assert_eq!((snapshot.cursor_row, snapshot.cursor_col), (2, 6));
        assert_eq!(snapshot.cursor_shape, ScreenCursorShape::SteadyBar);
        assert_eq!(snapshot.lines.len(), 4);
        assert_eq!(
            snapshot.lines[0].spans[0].foreground,
            ScreenColor::Rgb(1, 2, 3)
        );
        assert!(text(&snapshot).contains("日本 e\u{301}"));
        assert_ne!(
            snapshot.modes & dragent_terminal::TermMode::BRACKETED_PASTE.bits(),
            0
        );
        // Phone reads modes without decoding the raw word.
        assert!(snapshot.mouse_reporting);
        assert!(snapshot.sgr_mouse);
        assert!(snapshot.bracketed_paste);
        let encoded = crate::protocol::encode_message(&crate::protocol::Response::TerminalScreen(
            snapshot.clone(),
        ))
        .unwrap();
        let decoded: crate::protocol::Response = crate::protocol::decode_message(&encoded).unwrap();
        assert!(
            matches!(decoded, crate::protocol::Response::TerminalScreen(back) if back == snapshot)
        );
    }

    #[test]
    fn screen_survives_output_beyond_raw_replay_capacity() {
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        screen.feed(b"primary\x1b[?1049h\x1b[Halt");
        for _ in 0..600 {
            screen.feed(&[0; 1024]);
        }
        assert!(screen.snapshot().unwrap().output_offset > crate::terminals::REPLAY_CAP as u64);
        assert!(text(&screen.snapshot().unwrap()).contains("alt"));
        screen.feed(b"\x1b[?1049l");
        assert!(text(&screen.snapshot().unwrap()).contains("primary"));
        assert!(!screen.snapshot().unwrap().alternate_screen);
    }

    /// While DEC 2026 holds a frame, no operation frame publishes and the
    /// snapshot stays at the pre-frame state; the releasing chunk publishes
    /// exactly one coalesced frame covering every held byte.
    #[test]
    fn synchronized_frames_publish_as_one_coalesced_frame() {
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        screen.feed(b"start");
        let frames_before = screen.replay.len();

        // What came before the frame shows at once.
        let open = b"\x1b[?1049h\x1b[2J\x1b[H\x1b[?2026hFRAME";
        let before = screen.feed_maybe(open).unwrap();
        assert_eq!(before.data, b"\x1b[?1049h\x1b[2J\x1b[H");
        let frames_before = frames_before + 1;
        // The pre-toggle alt-enter in the same chunk legitimately revises;
        // from here the held frame must not move the revision at all.
        let revision_at_open = screen.snapshot().unwrap().revision;
        assert!(screen.feed_maybe(b" \x1b[31mMID").is_none());
        let mid = screen.snapshot().unwrap();
        assert_eq!(mid.revision, revision_at_open, "no revision mid-frame");
        assert!(
            !text(&mid).contains("FRAME"),
            "snapshot must not tear: {mid:?}"
        );
        assert_eq!(screen.replay.len(), frames_before);
        assert_eq!(screen.sync_buffered_len(), Some("FRAME \x1b[31mMID".len()));

        let frame = screen
            .feed_maybe(b" END\x1b[0m\x1b[?2026l")
            .expect("release publishes one frame");
        assert_eq!(screen.replay.len(), frames_before + 1);
        assert_eq!(frame.data.len() as u64, screen.offset - frame.base);
        assert_eq!(frame.end(), screen.offset);
        assert_eq!(screen.sync_buffered_len(), None);

        // A mirror applying just this frame lands on the final frame.
        let mut mirror = Emulator::new(4, 40);
        mirror.feed(b"start");
        mirror.apply_operations(&before.operations);
        mirror.apply_operations(&frame.operations);
        assert!(mirror.alt_screen_active());
        let lines = mirror.alt_screen_lines();
        assert_eq!(lines[0].plain_text(), "FRAME MID END");
        // Replay from the frame boundary yields the same single frame.
        let replay = screen.replay_since(frame.base).unwrap();
        assert_eq!(replay.len(), 1);
    }

    /// An animation without a pause: hardly any chunk ends between two
    /// frames. Each frame is still published when it is complete, and
    /// whoever attaches in the middle of one can follow from there.
    #[test]
    fn an_animation_without_a_pause_is_published_and_can_be_joined() {
        let mut screen = SessionScreen::new(6, 40, "/tmp".into(), 0);
        let mut output = b"\x1b[?1049h".to_vec();
        for n in 0..400 {
            output.extend(format!("\x1b[?2026h\x1b[H\x1b[2J\x1b[38;5;{}mframe {n}", n % 256).bytes());
            output.extend(std::iter::repeat_n(b'.', 60 + n % 7));
            output.extend(b"\x1b[?2026l");
        }
        let now = std::time::Instant::now();
        // (what it shows, where its output ends), one per client.
        let mut clients: Vec<(Emulator, u64)> = Vec::new();
        let (mut published, mut largest) = (0, 0);
        for chunk in output.chunks(97) {
            let frame = screen.feed_maybe_at(chunk, now);
            for (mirror, end) in &mut clients {
                if let Some(frame) = &frame {
                    assert_eq!(frame.base, *end, "applied whole, without a gap");
                    mirror.apply_operations(&frame.operations);
                    *end = frame.end();
                }
            }
            if let Some(frame) = frame {
                published += 1;
                largest = largest.max(frame.data.len());
            }
            let crate::fanout::Delivery::Operations(join) =
                screen.replay_since(0).unwrap().remove(0)
            else {
                panic!("no screen to start from");
            };
            assert_eq!(screen.snapshot().unwrap().output_offset, join.base);
            // Coming back where the last screen ended, nothing is missing.
            assert!(screen.replay_since(join.base).unwrap().is_empty());
            // An offset inside a frame gets the whole screen, not a refusal.
            if screen.offset > join.base {
                let again = screen.replay_since(screen.offset).unwrap();
                assert!(matches!(&again[..], [crate::fanout::Delivery::Operations(frame)] if frame.resume.is_some()));
            }
            if clients.len() < 40 {
                let mut mirror = Emulator::new(1, 1);
                mirror
                    .restore_display_checkpoint(&join.resume.unwrap().display)
                    .unwrap();
                clients.push((mirror, join.base));
            }
        }
        assert!(published >= 300, "published only {published} times");
        assert!(largest < 400, "a backlog of {largest} bytes");
        for (mirror, end) in &clients {
            assert_eq!(*end, output.len() as u64);
            let shown = mirror.alt_screen_lines()[0].plain_text();
            assert!(shown.starts_with("frame 399..."), "{shown}");
        }
    }

    /// The coalesced frame also releases on the emulator's deadline when
    /// the writer goes idle mid-frame (empty tick past 150 ms).
    #[test]
    fn synchronized_frame_releases_on_deadline_tick() {
        use std::time::Duration;
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        let t0 = std::time::Instant::now();
        assert!(screen.feed_maybe_at(b"\x1b[?2026hstuck", t0).is_none());
        assert!(screen
            .feed_maybe_at(b"", t0 + Duration::from_millis(100))
            .is_none());
        let frame = screen
            .feed_maybe_at(b"", t0 + Duration::from_millis(200))
            .expect("deadline flush publishes");
        assert_eq!(frame.data, b"\x1b[?2026hstuck");
        assert_eq!(screen.sync_buffered_len(), None);
        let snapshot = screen.snapshot().unwrap();
        assert!(text(&snapshot).contains("stuck"));
    }

    #[test]
    fn resize_and_cwd_are_reflected_without_more_output() {
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        screen.feed(b"\x1b]7979;precmd;0;/repo\x07");
        let previous = screen.snapshot().unwrap();
        screen.resize(8, 60);
        let resized = screen.snapshot().unwrap();
        assert_eq!(
            (resized.rows, resized.cols, resized.lines.len()),
            (8, 60, 8)
        );
        assert_eq!(resized.cwd, "/repo");
        assert_eq!(resized.output_offset, previous.output_offset);
        assert!(resized.revision > previous.revision);
        screen.resize(8, 60);
        assert_eq!(screen.snapshot().unwrap().revision, resized.revision);
        screen.mark_incomplete();
        assert!(!screen.snapshot().unwrap().complete);
    }

    #[test]
    fn snapshot_reports_mouse_sgr_and_bracketed_modes() {
        let mut screen = SessionScreen::new(4, 40, "/tmp".into(), 0);
        let fresh = screen.snapshot().unwrap();
        assert!(!fresh.mouse_reporting);
        assert!(!fresh.sgr_mouse);
        assert!(!fresh.bracketed_paste);
        // Any tracking mode counts: 1002 (drag) also reports mouse on.
        screen.feed(b"\x1b[?1002h\x1b[?2004h");
        let on = screen.snapshot().unwrap();
        assert!(on.mouse_reporting);
        assert!(!on.sgr_mouse);
        assert!(on.bracketed_paste);
        screen.feed(b"\x1b[?1006h");
        assert!(screen.snapshot().unwrap().sgr_mouse);
        screen.feed(b"\x1b[?1002l\x1b[?2004l\x1b[?1006l");
        let off = screen.snapshot().unwrap();
        assert!(!off.mouse_reporting);
        assert!(!off.sgr_mouse);
        assert!(!off.bracketed_paste);
    }

    #[test]
    fn snapshot_carries_osc8_hyperlinks() {
        let mut screen = SessionScreen::new(4, 60, "/tmp".into(), 0);
        screen.feed(b"see \x1b]8;id=docs;https://example.com/docs\x07here\x1b]8;;\x07!");
        let snapshot = screen.snapshot().unwrap();
        let spans = &snapshot.lines[0].spans;
        assert_eq!(spans[0].hyperlink_uri, None);
        assert_eq!(spans[1].text, "here");
        assert_eq!(spans[1].hyperlink_id.as_deref(), Some("docs"));
        assert_eq!(
            spans[1].hyperlink_uri.as_deref(),
            Some("https://example.com/docs")
        );
        assert_eq!(spans[2].hyperlink_uri, None);
    }

    #[test]
    fn old_span_without_hyperlink_fields_still_parses() {
        // A daemon predating OSC 8 transport omits the fields entirely.
        let json = serde_json::json!({
            "text": "hi",
            "foreground": "Default",
            "background": "Default",
            "flags": 0,
            "underline_color": null
        });
        let span: ScreenSpan = serde_json::from_value(json).unwrap();
        assert_eq!(span.text, "hi");
        assert_eq!(span.hyperlink_id, None);
        assert_eq!(span.hyperlink_uri, None);
    }

    #[test]
    fn old_daemon_snapshot_without_modes_still_parses() {
        // Long-lived PTY daemons may omit the new booleans; they default off.
        let json = serde_json::json!({
            "revision": 1,
            "output_offset": 0,
            "complete": true,
            "rows": 2,
            "cols": 3,
            "cursor_row": 0,
            "cursor_col": 0,
            "cursor_visible": true,
            "cursor_shape": "Default",
            "alternate_screen": true,
            "modes": 0,
            "title": "",
            "cwd": "",
            "lines": []
        });
        let screen: TerminalScreen = serde_json::from_value(json).unwrap();
        assert!(screen.alternate_screen);
        assert!(!screen.mouse_reporting);
        assert!(!screen.sgr_mouse);
        assert!(!screen.bracketed_paste);
    }
}

#[cfg(test)]
mod seed_tests {
    use super::*;
    use crate::screen_protocol::terminal_seed;

    fn round_trip(bytes: &[u8], rows: u16, cols: u16) {
        let mut original = SessionScreen::new(rows, cols, String::new(), 0);
        original.feed(bytes);
        let expected = original.snapshot().unwrap();
        let seed = terminal_seed(&expected).unwrap();
        let mut restored = SessionScreen::new(rows, cols, String::new(), 0);
        restored.feed(&seed);
        let actual = restored.snapshot().unwrap();
        assert_eq!(actual.lines, expected.lines);
        assert_eq!(
            (actual.cursor_row, actual.cursor_col),
            (expected.cursor_row, expected.cursor_col)
        );
        assert_eq!(actual.cursor_visible, expected.cursor_visible);
        assert_eq!(actual.cursor_shape, expected.cursor_shape);
        assert_eq!(actual.modes, expected.modes);
        assert_eq!(actual.title, expected.title);
        assert_eq!(
            restored.emulator.mouse_state().reporting,
            original.emulator.mouse_state().reporting
        );
        assert_eq!(
            restored.emulator.mouse_state().encoding,
            original.emulator.mouse_state().encoding
        );
    }

    fn continuation(a: &[u8], b: &[u8]) {
        let mut desktop = SessionScreen::new(24, 80, String::new(), 0);
        desktop.feed(a);
        let snapshot = desktop.snapshot().unwrap();
        let seed = terminal_seed(&snapshot).unwrap();
        assert!(seed.len() <= 256 * 1024);
        assert_eq!(snapshot.output_offset, a.len() as u64);
        let mut phone = SessionScreen::new(24, 80, String::new(), 0);
        phone.feed(&seed);
        for bytes in [b"".as_slice(), b] {
            desktop.feed(bytes);
            phone.feed(bytes);
            let expected = desktop.snapshot().unwrap();
            let actual = phone.snapshot().unwrap();
            assert_eq!(actual.lines, expected.lines);
            assert_eq!(
                (actual.cursor_row, actual.cursor_col),
                (expected.cursor_row, expected.cursor_col)
            );
            assert_eq!(actual.cursor_visible, expected.cursor_visible);
            assert_eq!(actual.modes, expected.modes);
            assert_eq!(actual.scroll_region, expected.scroll_region);
            assert_eq!(actual.saved_cursor, expected.saved_cursor);
            assert_eq!(actual.pen, expected.pen);
            assert_eq!(actual.pending_wrap, expected.pending_wrap);
            assert_eq!(actual.parser_ground, expected.parser_ground);
            assert_eq!(actual.parser_prefix, expected.parser_prefix);
            assert_eq!(actual.title, expected.title);
        }
    }

    #[test]
    fn vt_seed_continues_scrolling_inside_margins() {
        let mut b = Vec::new();
        for i in 0..200 {
            b.extend_from_slice(format!("line {i:06}\r\n").as_bytes());
        }
        continuation(
            b"\x1b[?1049h\x1b[2J\x1b[1;1HHEADER READY\x1b[24;1HFOOTER\x1b[3;20r\x1b[3;1H",
            &b,
        );
    }

    #[test]
    fn vt_seed_continues_current_pen_and_saved_cursor() {
        continuation(
            b"\x1b[?1049h\x1b[2J\x1b[31mREADY\x1b7\x1b[4;1H",
            &b"x".repeat(200),
        );
        continuation(
            b"\x1b[?1049h\x1b[2JREADY\x1b7\x1b[4;1H",
            &b"\x1b8x\x1b7\x1b[4;1H".repeat(200),
        );
        continuation(
            b"\x1b[1;2;3;5;7;8;9;53;38;2;11;22;33;48;5;42;58;2;3;4;5m\x1b[4:3m",
            b"drawn with active attributes\x1b[2K\r\nnext",
        );
    }

    #[test]
    fn vt_seed_continues_origin_insert_and_disabled_wrap() {
        continuation(
            b"\x1b[?1049h\x1b[3;20r\x1b[?6h\x1b[2;3Hsaved\x1b7\x1b[?7l\x1b[4h\x1b[5;2H",
            b"abc\x1b8insert\r\nmore",
        );
        // The saved position can be outside the region when origin mode changes.
        continuation(
            b"\x1b[1;4H\x1b7\x1b[3;20r\x1b[?6h\x1b8",
            b"above margin\x1b[2;1Hinside",
        );
    }

    #[test]
    fn vt_seed_keeps_the_cursor_waiting_to_wrap_at_the_right_edge() {
        let full = "x".repeat(80);
        // A long line split exactly at the edge continues on the next row.
        continuation(
            format!("\x1b[?1049h\x1b[2;1H\x1b[32m{full}").as_bytes(),
            b"continued\r\nnext",
        );
        // A wide character ending at the edge, then text in insert mode.
        continuation(
            format!("\x1b[?1049h\x1b[4h\x1b[3;1H{}\u{4e2d}", "y".repeat(78)).as_bytes(),
            "z\u{4e2d}w".as_bytes(),
        );
        // The bottom row scrolls the region when the next character arrives.
        continuation(
            format!("\x1b[?1049h\x1b[2;24r\x1b[24;1H\x1b[44m{full}").as_bytes(),
            b"scrolled",
        );
        // With autowrap off the next character overwrites the edge.
        continuation(
            format!("\x1b[?1049h\x1b[?7l\x1b[5;1H{full}").as_bytes(),
            b"!\x1b[?7hwrapped",
        );
    }

    #[test]
    fn vt_seed_resumes_split_sequences_immediately_at_current_offset() {
        let cases: &[(&[u8], &[u8])] = &[
            (b"\x1b[?1049h\x1b[2JREADY\x1b[31", b"mX"),
            (b"\x1b[?1049h\x1b[2JREADY\xe4\xb8", b"\xadx"),
            (b"READY\x1b[3\n1", b"mX"),
            (b"READY\x1b]2;pending title", b"\x07text"),
            (b"READY\x1b]2;pending title\x1b", b"\\text"),
            (b"READY\x1bPpayload", b"\x1b\\text"),
            (b"READY\x1bPpayload\x1b", b"\\text"),
            (b"READY\x1b_ignored", b"\x1b\\text"),
        ];
        for (a, b) in cases {
            continuation(a, b);
        }
    }

    #[test]
    fn vt_seed_rejects_unknown_parser_state_from_older_daemon() {
        let mut screen = SessionScreen::new(2, 3, String::new(), 0)
            .snapshot()
            .unwrap();
        screen.parser_ground = false;
        assert!(terminal_seed(&screen).is_err());
    }

    #[test]
    fn vt_seed_lenient_accepts_old_daemon_snapshot_without_parser_boundary() {
        use crate::screen_protocol::terminal_seed_lenient;

        let mut original = SessionScreen::new(2, 20, String::new(), 0);
        original.feed(b"\x1b[?1049h\x1b[2J\x1b[Hagent screen");
        let expected = original.snapshot().unwrap();
        // Reshape the snapshot exactly as an older daemon sends it: the
        // parser-boundary fields are absent from the wire object entirely.
        let mut wire = serde_json::to_value(&expected).unwrap();
        wire.as_object_mut().unwrap().remove("parser_ground");
        wire.as_object_mut().unwrap().remove("parser_prefix");
        let old_daemon: TerminalScreen = serde_json::from_value(wire).unwrap();
        assert!(!old_daemon.parser_ground && old_daemon.parser_prefix.is_empty());
        assert!(old_daemon.alternate_screen);

        // Strict seeding still refuses; the lenient fallback seeds the grid.
        assert_eq!(
            terminal_seed(&old_daemon).unwrap_err(),
            "terminal parser continuation is unavailable"
        );
        let seed = terminal_seed_lenient(&old_daemon).unwrap();
        let mut restored = SessionScreen::new(2, 20, String::new(), 0);
        restored.feed(&seed);
        let actual = restored.snapshot().unwrap();
        assert!(actual.alternate_screen);
        assert_eq!(actual.lines, expected.lines);
    }

    #[test]
    fn vt_seed_restores_styled_alt_screen_and_input_modes() {
        round_trip(
            concat!(
                "\x1b[?1049h\x1b[38;5;203;48;2;10;20;30m┌─界🙂─┐   ",
                "\x1b[2;1H\x1b[0;1;2;3;4;5;7;8;9;53mstyled",
                "\x1b[4:2m\x1b[58;2;99;88;77m double",
                "\x1b[3;1H\x1b[0m\x1b[4:3mcurly e\u{301}",
                "\x1b[4;1H\x1b[0;48;5;42m                    ",
                "\x1b[0m\x1b[?25l\x1b[?1003h\x1b[?1006h\x1b[?2004h",
                "\x1b[?1h\x1b[?1004h\x1b[6 q\x1b]2;terminal title\x1b\\\x1b[2;4H"
            )
            .as_bytes(),
            6,
            20,
        );
    }

    #[test]
    fn vt_seed_restores_osc8_hyperlinks() {
        round_trip(
            b"see \x1b]8;id=docs;https://example.com/docs\x07here\x1b]8;;\x07 plain \
              \x1b]8;;https://second.example\x07two\x1b]8;;\x07",
            4,
            60,
        );
    }

    #[test]
    fn vt_seed_restores_dotted_dashed_and_underline_color() {
        round_trip(
            b"\x1b[?1049h\x1b[4:4m\x1b[58;2;9;8;7mdotted\x1b[4:5mdashed\x1b[4:3mcurly\x1b[21mdouble\x1b[4msingle",
            4,
            40,
        );
    }

    #[test]
    fn vt_seed_restores_wrapped_rows_and_disabled_wrap() {
        round_trip(b"abcdefghijklmnopqrstu\x1b[?7l\x1b[2;3H", 4, 10);
    }

    #[test]
    fn vt_seed_restores_cursor_shapes_and_drag_mouse() {
        for shape in 1..=6 {
            round_trip(
                format!(
                    "\x1b[?1002h\x1b[?1006h\x1b[?4h\x1b[?1h\x1b=\x1b[=3u\x1b[{} q",
                    shape
                )
                .as_bytes(),
                4,
                10,
            );
        }
    }

    #[test]
    fn vt_seed_rejects_incomplete_or_oversized_viewport() {
        let mut screen = SessionScreen::new(2, 3, String::new(), 0)
            .snapshot()
            .unwrap();
        screen.complete = false;
        assert!(terminal_seed(&screen).is_err());
        screen.complete = true;
        screen.title = "x".repeat(256 * 1024);
        assert!(terminal_seed(&screen).is_err());
    }
}
