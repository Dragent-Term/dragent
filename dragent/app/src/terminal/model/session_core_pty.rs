use crate::theme::Theme;
use dragent_pty::PtyFeedStats;
use dragent_terminal::{
    Emulator, HookEvent, MouseEvent, MouseReportingMode, SemanticMarker, TermEvent, TermMode,
};
use std::path::PathBuf;

use super::alt_screen_state::AltScreenState;
use super::block::Block;
use super::block_context::block_context_from_plain;
use super::block_list::BlockList;
use super::events::TerminalEvent;
use super::input_mode::InputMode;
use super::selection::{selection_text, CellSelection};
use super::size::{SizeInfo, SizeReason, SizeUpdate};
use crate::terminal::model::session_core_cwd::cwd_changed;
use crate::terminal::model::session_core_cwd::is_default_shell_title;
use crate::terminal::model::session_core_cwd::normalize_shell_cwd;
use crate::terminal::model::session_core_cwd::resolve_cd_target;
use crate::terminal::model::session_core_types::current_rss_mb;
use crate::terminal::model::session_core_types::peak_rss_mb;
use crate::terminal::model::session_core_types::SessionEffect;
use std::sync::Arc;

/// The daemon answered this query when it parsed the frame, in order with the
/// app's other queries. Replay must never answer it again.
///
/// OSC 52 is deliberately absent: a clipboard read on a host-backed tab is
/// answered from *this* machine's clipboard by the replaying client (when
/// the user's clipboard-access policy allows reads), and a write replaces
/// this machine's clipboard under the same policy.
fn answered_by_daemon(event: &TermEvent) -> bool {
    matches!(
        event,
        TermEvent::Reply(_) | TermEvent::ColorQuery { .. } | TermEvent::ColorSchemeQuery
    )
}

/// The user's OSC 52 clipboard-access policy (Settings → Terminal).
fn osc52_policy() -> crate::console::editor_settings::Osc52ClipboardAccess {
    crate::console::editor_settings::EditorSettings::global()
        .terminal
        .osc52_clipboard_access
}

/// The effect for an OSC 52 write under `access`, or `None` when writes are
/// off. Pure so the policy matrix is testable without a settings file.
fn osc52_write_effect(
    text: String,
    access: crate::console::editor_settings::Osc52ClipboardAccess,
) -> Option<SessionEffect> {
    if access.allows_write() {
        Some(SessionEffect::Ui(TerminalEvent::ClipboardWrite(text)))
    } else {
        None
    }
}

/// The effect for an OSC 52 read query under `access`, or `None` when reads
/// are not enabled (the query is then left unanswered, as the protocol
/// expects of a terminal that denies clipboard access).
fn osc52_read_effect(
    targets: String,
    access: crate::console::editor_settings::Osc52ClipboardAccess,
) -> Option<SessionEffect> {
    if access.allows_read() {
        Some(SessionEffect::ClipboardReadRequest(targets))
    } else {
        None
    }
}

impl super::session_core_types::TerminalSessionCore {
    /// A folder the shell reported, in this Mac's path space.
    fn local_cwd(&self, reported: PathBuf) -> PathBuf {
        match &self.remote_machine {
            Some(machine) => crate::remote_fs::alias_remote_path(machine, &reported),
            None => reported,
        }
    }

    pub(crate) fn restore_host_resume(
        &mut self,
        resume: &dragent_host::screen_protocol::TerminalResume,
        theme: &Theme,
    ) -> Result<(), String> {
        let screen = Self::decode_host_resume(resume, self.size.rows, self.size.cols)?;
        self.apply_host_resume(resume, screen, theme)
    }

    /// Decode a resume's display checkpoint. Needs no session state, so
    /// callers run it without holding the session lock.
    pub(crate) fn decode_host_resume(
        resume: &dragent_host::screen_protocol::TerminalResume,
        rows: u16,
        cols: u16,
    ) -> Result<HostResumeScreen, String> {
        Self::decode_host_resume_with_snapshot(resume, rows, cols, None)
    }

    /// Decode a resume, falling back to a version-independent screen snapshot
    /// when the checkpoint came from another build. The snapshot is seeded
    /// through the ordinary VT path (`terminal_seed_lenient`), so alt-screen
    /// entry, modes and cursor land exactly as live output would leave them;
    /// `apply_host_resume` then treats the result as a real screen, not blank.
    /// Without a usable snapshot the historic blank-screen behaviour stands.
    pub(crate) fn decode_host_resume_with_snapshot(
        resume: &dragent_host::screen_protocol::TerminalResume,
        rows: u16,
        cols: u16,
        snapshot: Option<&dragent_host::screen_protocol::TerminalScreen>,
    ) -> Result<HostResumeScreen, String> {
        let scrollback = crate::console::editor_settings::EditorSettings::global()
            .terminal
            .clamped_scrollback_lines();
        let mut emulator = Emulator::with_scrollback(rows as usize, cols as usize, scrollback);
        if let Err(error) = emulator.restore_display_checkpoint(&resume.display) {
            if !dragent_terminal::checkpoint_format::is_foreign(&error) {
                return Err(error);
            }
            if let Some(screen) = snapshot {
                if let Ok(seed) = dragent_host::screen_protocol::terminal_seed_lenient(screen) {
                    let mut seeded = Emulator::with_scrollback(
                        screen.rows as usize,
                        screen.cols as usize,
                        scrollback,
                    );
                    seeded.feed(&seed);
                    // Seed-generated events (title, queries) must not be
                    // replayed as live output; the resume apply below emits
                    // the restore effects itself.
                    let _ = seeded.take_events();
                    log::info!("[host-tab] restored screen from snapshot (foreign checkpoint)");
                    return Ok(HostResumeScreen {
                        emulator: seeded,
                        blank: false,
                        from_snapshot: true,
                    });
                }
            }
            // Written by a terminal service from another build: its screen
            // can't be read here, but the session itself is fine. Continue
            // on a blank screen; `apply_host_resume` asks for a repaint.
            log::warn!("[host-tab] continuing with a blank screen: {error}");
            return Ok(HostResumeScreen {
                emulator,
                blank: true,
                from_snapshot: false,
            });
        }
        Ok(HostResumeScreen {
            emulator,
            blank: false,
            from_snapshot: false,
        })
    }

    /// Adopt a resume whose checkpoint [`Self::decode_host_resume`] decoded.
    pub(crate) fn apply_host_resume(
        &mut self,
        resume: &dragent_host::screen_protocol::TerminalResume,
        screen: HostResumeScreen,
        theme: &Theme,
    ) -> Result<(), String> {
        let HostResumeScreen {
            emulator,
            blank,
            from_snapshot,
        } = screen;
        // An older, unintegrated shell cannot distinguish an idle prompt from
        // a running interactive program. Treating its missing command as idle
        // would complete the block and route keystrokes into our input editor.
        // A shell that is still starting has integration installed; its first
        // prompt is on the way, so it is not mistaken for an unintegrated one.
        if !resume.shell_ready && resume.command.is_none() && resume.starting.is_none() {
            return Err(crate::i18n::translate(
                crate::terminal::ids::ERR_SHELL_INTEGRATION,
                "Shell integration unavailable. Update the machine runtime and open a new terminal.",
            ));
        }
        // Decoded first (see `decode_host_resume`): a failed checkpoint
        // never reaches here, so it cannot alter routing/state.
        // The daemon's grid is the PTY's real size. Adopting it means the next
        // layout resizes the process only if the pane truly differs from it.
        let (rows, cols) = emulator.dimensions();
        self.size.rows = rows as u16;
        self.size.cols = cols as u16;
        self.host_resize_gate = super::session_core_types::HostResizeGate::AwaitingView;
        // A snapshot-seeded alt screen also asks for the one-time size-jiggle
        // repaint (see `apply_size_update`): the seed draws the grid, but the
        // program's own redraw is what re-syncs any state the lenient seed
        // had to drop (e.g. an unfinished sequence at the snapshot offset).
        self.host_repaint_pending = blank || (from_snapshot && emulator.alt_screen_active());
        self.suppress_startup_output = false;
        // Was this core already live before this resume? A first attach has
        // not bootstrapped yet, and a command submitted into it is queued
        // behind the starting shell — its block must stay open. On a
        // RECONNECT the core was live: an idle checkpoint then means the
        // shell already ran (and finished) whatever was submitted, and no
        // precmd will ever be replayed for it, so the optimistic block
        // would otherwise report "running" — and hide the input — forever.
        let was_bootstrapped = self.bootstrapped;
        self.bootstrapped = true;
        if !resume.cwd.is_empty() {
            self.cwd = self.local_cwd(PathBuf::from(&resume.cwd));
        }
        if let Some(command) = &resume.command {
            self.submitted_unseen = false;
            let command = dragent_terminal::shell_integration::agent_display_command(command);
            self.on_preexec(command.to_owned());
            self.input_mode = InputMode::from_submitted_command(command);
            let mut emulator = Some(emulator);
            if let Some(block) = self.active_block_id.and_then(|id| self.blocks.get_mut(id)) {
                // An unreadable checkpoint never wipes what the pane already
                // shows: keep it and let the repaint bring it up to date.
                if !blank || block.emulator.is_none() {
                    block.emulator = emulator.take().map(Box::new);
                }
                block.sync_live_line_count();
            }
            match emulator {
                // No block owns the restored screen (a mirror core, whose
                // blocks arrive as host snapshots): the session display IS
                // the restored screen, alt flag included. Dropping it here
                // left the pane out of the alt screen — block list and its
                // scrollbar — while the remote program was full-screen.
                Some(restored) => self.session = restored,
                // The shell's previous display cannot retain an obsolete alt flag.
                None => {
                    self.session = Emulator::with_scrollback(
                        self.size.rows as usize,
                        self.size.cols as usize,
                        crate::console::editor_settings::EditorSettings::global()
                            .terminal
                            .clamped_scrollback_lines(),
                    );
                }
            }
        } else {
            // A command the app just submitted that the shell hasn't run yet
            // is still queued behind this checkpoint, so its block stays open
            // for its own hooks. Any other running block ended unseen. A
            // block still holding an alt screen the checkpoint no longer has
            // has also ended unseen (its program exited while detached), so
            // it closes too — otherwise its stale full-screen picture would
            // keep the pane in the alt screen over the prompt.
            let stale_alt_owner = self.alt_screen_active() && !emulator.alt_screen_active();
            // A reconnect's idle, ready checkpoint is authoritative (see
            // `was_bootstrapped` above): even a just-submitted block whose
            // preexec this core never saw has already ended unseen.
            let reconnect_idle = was_bootstrapped && resume.starting.is_none();
            if self.active_block_id.is_some()
                && (!self.submitted_unseen || stale_alt_owner || reconnect_idle)
            {
                self.on_precmd(None, None, theme);
            }
            if reconnect_idle {
                self.submitted_unseen = false;
            }
            if !blank {
                self.session = emulator;
            } else {
                // Keep the prompt screen the pane already has (see above).
                self.session.resize(rows, cols);
                // An idle, ready checkpoint leaves no full-screen program
                // running, so an alt screen the kept session may still hold
                // is stale: dropping it is what lets the pane (and its
                // input) return to the block list instead of staying in
                // the alt path with no live output left to exit it.
                if resume.starting.is_none() && self.session.alt_screen_active() {
                    self.session.feed(b"\x1b[?1049l");
                    let _ = self.session.take_events();
                }
            }
            if self.active_block_id.is_none() {
                self.input_mode = InputMode::Idle;
            }
        }
        self.hooks_active =
            resume.shell_ready || resume.command.is_some() || resume.starting.is_some();
        self.host_shell_starting = resume.starting.clone();
        self.app_colors = resume.answered_colors;
        self.sync_alt_screen_edges();
        self.alt_ui.bump_paint();
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::OutputAppended));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::HostStateRestored));
        Ok(())
    }

    /// Process PTY output bytes. Emits events; does not touch the view layer.
    pub fn feed_pty_bytes(&mut self, bytes: &[u8], theme: &Theme) -> PtyFeedStats {
        self.feed_output(bytes, None, theme)
    }

    /// Bytes held back by synchronized output (DEC 2026) in the emulator
    /// that owns live output, when active. The PTY reader queries this to
    /// suppress wakeups mid-frame and to tick the deadline flush.
    pub(crate) fn sync_buffered_len(&self) -> Option<usize> {
        if let Some(id) = self.active_block_id.or(self.draining_block_id) {
            if let Some(block) = self.blocks.get(id) {
                if let Some(emulator) = block.emulator.as_ref() {
                    return emulator.sync_buffered_len();
                }
            }
        }
        self.session.sync_buffered_len()
    }

    /// Host output is already parsed. Keep the display interpreter and effects
    /// local during migration, without passing source bytes through a parser.
    pub fn feed_operations(
        &mut self,
        bytes: &[u8],
        operations: &[dragent_terminal::operations::Operation],
        theme: &Theme,
    ) -> PtyFeedStats {
        self.feed_output(bytes, Some(operations), theme)
    }

    fn feed_output(
        &mut self,
        bytes: &[u8],
        operations: Option<&[dragent_terminal::operations::Operation]>,
        theme: &Theme,
    ) -> PtyFeedStats {
        // An empty `bytes` with no operations is the PTY reader's expiry
        // tick for synchronized output: it still reaches the emulator
        // below, which flushes held bytes whose deadline has passed.
        let now = web_time::Instant::now();
        if self
            .output_at
            .is_none_or(|at| now.duration_since(at) > super::session_core_types::OUTPUT_RUN_GAP)
        {
            self.output_run_since = Some(now);
        }
        self.output_at = Some(now);

        let log_pty = std::env::var_os("DRAGENT_LOG_PTY").is_some();
        let t0 = if log_pty {
            Some(web_time::Instant::now())
        } else {
            None
        };

        let fed_block_id = self.active_block_id;
        // Bytes that actually reached the parser. While synchronized
        // output holds a frame this is 0 (or just the toggle), and the
        // caller uses it to suppress wakeups until the frame flushes.
        let mut emitted = bytes.len();
        if let Some(operations) = operations {
            self.apply_and_process(operations, theme);
        } else {
            emitted = self.feed_and_process(bytes, theme);
        }
        if emitted == 0 {
            // Fully held by synchronized output, or an expiry tick with
            // nothing due: nothing was parsed, so there is nothing to
            // repaint or broadcast yet.
            return PtyFeedStats { bytes_processed: 0 };
        }

        // ── Feed diagnostics ───────────────────────────────────────────────────
        // Runs on the PTY reader thread, UNDER the shared session lock, so the
        // measured duration IS the lock-hold time per feed. Periodic totals show
        // whether the drain is CPU-bound (high avg feed µs / low MB/s) and whether
        // memory is growing (blocks / total buffered lines climbing → OOM source).
        if let Some(t0) = t0 {
            use std::cell::RefCell;
            use std::time::Duration;
            use web_time::Instant;
            thread_local! {
                static PTY_STATS: RefCell<(u64, u64, Duration, Option<Instant>)> =
                    const { RefCell::new((0, 0, Duration::ZERO, None)) };
            }
            let dur = t0.elapsed();
            let blocks = self.blocks.blocks().len();
            let buffered_lines: usize = self
                .blocks
                .blocks()
                .iter()
                .map(|b| b.finished.line_count())
                .sum();
            PTY_STATS.with(|s| {
                let mut s = s.borrow_mut();
                s.0 += 1;
                s.1 += bytes.len() as u64;
                s.2 += dur;
                let now = Instant::now();
                let last = *s.3.get_or_insert(now);
                let elapsed = now.duration_since(last);
                if elapsed >= Duration::from_millis(500) {
                    let secs = elapsed.as_secs_f64().max(1e-6);
                    log::info!(
                        "[pty] {:.0} feeds/s, {:.2} MB/s, avg feed {:.0}µs | blocks={} buffered_lines={} rss={:.0}/{:.0}MB (cur/peak)",
                        s.0 as f64 / secs,
                        s.1 as f64 / 1e6 / secs,
                        s.2.as_micros() as f64 / s.0.max(1) as f64,
                        blocks,
                        buffered_lines,
                        current_rss_mb(),
                        peak_rss_mb(),
                    );
                    *s = (0, 0, Duration::ZERO, Some(now));
                }
            });
        }

        // Track alt-screen edges even while startup output is suppressed.
        //
        // Suppression hides pre-join noise, but it must not hide a MODE CHANGE.
        // A mirror sets it at construction and only clears it on the first
        // `precmd` — so a viewer that joins at a prompt (having missed that
        // hook) still had it set when the host started a full-screen program,
        // returned early here, and never learned the alt-screen had opened. The
        // effect was stark and looked unrelated: no AI-tool panel for Claude
        // Code, and a blank screen if the alt path was rendered anyway. It only
        // worked when a VIEWER started the program, because that round-trip
        // produced a `precmd` first and cleared suppression.
        let alt_before = self.alt_screen_active();
        self.sync_alt_screen_edges();

        if self.suppress_startup_output {
            // A mode change still has to reach the screen: suppression skips the
            // repaint events below, so entering or leaving the alt-screen while
            // suppressed would be recorded but never drawn.
            if self.alt_screen_active() != alt_before {
                self.alt_ui.bump_paint();
                self.pending_effects
                    .push(SessionEffect::Ui(TerminalEvent::OutputAppended));
            }
            return PtyFeedStats {
                bytes_processed: emitted,
            };
        }

        if fed_block_id.is_some() {}

        self.alt_ui.bump_paint();
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::OutputAppended));
        // Ride the same effect path so a shared session can mirror this pane's
        // output. The view broadcasts it only when this pane is being shared.
        // An expiry-tick flush has no new source bytes to mirror.
        if !bytes.is_empty() {
            self.pending_effects
                .push(SessionEffect::Ui(TerminalEvent::OutputChunk {
                    block_id: fed_block_id,
                    bytes: bytes.to_vec(),
                }));
        }
        return PtyFeedStats {
            bytes_processed: emitted,
        };
    }

    fn apply_and_process(
        &mut self,
        operations: &[dragent_terminal::operations::Operation],
        theme: &Theme,
    ) {
        // ConPTY's rendered fence belongs to the prompt. Split at the decoded
        // CSI so it works even when the source sequence crossed PTY reads.
        #[cfg(windows)]
        if self.draining_block_id.is_some() || self.active_block_id.is_some() {
            let mut rest = operations;
            while let Some(index) = rest.iter().position(|op| matches!(op,
                dragent_terminal::operations::Operation::Csi { params, private: None, action: b'm', .. }
                if params.windows(5).any(|p| p == [48, 2, 1, 2, 3]))) {
                let events = self.apply_active_operations(&rest[..index], theme);
                self.process_events(events, theme);
                self.finalise_draining_block(theme);
                let events = self.apply_active_operations(&rest[index..index + 1], theme);
                self.process_events(events, theme);
                rest = &rest[index + 1..];
            }
            let events = self.apply_active_operations(rest, theme);
            self.process_events(events, theme);
            return;
        }
        // Shell hooks change which emulator owns subsequent output. Apply
        // each hook before the following operation, including on cold replay.
        let mut start = 0;
        for (index, operation) in operations.iter().enumerate() {
            if matches!(operation, dragent_terminal::operations::Operation::Osc(payload)
                if payload.starts_with(b"7979;") || payload.starts_with(b"133;"))
            {
                let events = self.apply_active_operations(&operations[start..=index], theme);
                self.process_events(events, theme);
                start = index + 1;
            }
        }
        let events = self.apply_active_operations(&operations[start..], theme);
        self.process_events(events, theme);
    }

    /// Remember what the running program was told when it asked for colours.
    fn note_colors_answered(&mut self, events: &[TermEvent], theme: &Theme) {
        if events
            .iter()
            .any(|e| matches!(e, TermEvent::ColorQuery { .. }))
        {
            let current = self.reply_theme.as_ref().unwrap_or(theme);
            let rgb = |c: warpui::color::ColorU| (c.r, c.g, c.b);
            let (foreground, background) = current.reported_colors();
            self.app_colors = Some(dragent_host::screen_protocol::TerminalColors {
                foreground: rgb(foreground),
                background: rgb(background),
                is_dark: current.is_dark,
            });
        }
    }

    fn apply_active_operations(
        &mut self,
        operations: &[dragent_terminal::operations::Operation],
        theme: &Theme,
    ) -> Vec<TermEvent> {
        if operations.is_empty() {
            return Vec::new();
        }
        if let Some(id) = self.active_block_id.or(self.draining_block_id) {
            if let Some(block) = self.blocks.get_mut(id) {
                if let Some(emu) = block.emulator.as_mut() {
                    emu.apply_operations(operations);
                    let events: Vec<TermEvent> = emu.take_events();
                    block.sync_live_line_count();
                    self.note_colors_answered(&events, theme);
                    return events
                        .into_iter()
                        .filter(|event| !answered_by_daemon(event))
                        .collect();
                }
            }
        }
        self.session.apply_operations(operations);
        let events: Vec<TermEvent> = self.session.take_events();
        self.note_colors_answered(&events, theme);
        events
            .into_iter()
            .filter(|event| !answered_by_daemon(event))
            .collect()
    }

    /// Feed PTY bytes to whichever emulator owns them and process the events.
    ///
    /// While a block is active or draining (Windows), the chunk is scanned for
    /// the rendered fence so the block can be split and finalised at the exact
    /// point ConPTY finished repainting its output. The scan must also run for
    /// an ACTIVE block because a fast command's `precmd` and fence arrive in
    /// the same chunk — waiting for the drain state to exist would feed the
    /// prompt bytes into the block first.
    fn feed_and_process(&mut self, bytes: &[u8], theme: &Theme) -> usize {
        #[cfg(windows)]
        if self.draining_block_id.is_some() || self.active_block_id.is_some() {
            return self.feed_split_at_fence(bytes, theme);
        }
        // A shell hook changes which emulator owns what follows it, so each is
        // processed before the bytes behind it: else a prompt that arrives
        // together with a command's last output becomes part of that output.
        let mut emitted = 0;
        let mut rest = bytes;
        while let Some(end) = string_end(rest) {
            let (head, tail) = rest.split_at(end);
            let (events, fed) = self.feed_active_emulator(head);
            self.process_events(events, theme);
            emitted += fed;
            rest = tail;
        }
        // An empty chunk is the expiry tick, which has to get there too.
        if !rest.is_empty() || bytes.is_empty() {
            let (events, fed) = self.feed_active_emulator(rest);
            self.process_events(events, theme);
            emitted += fed;
        }
        emitted
    }

    /// Feed a chunk while a block is capturing, splitting at the rendered fence.
    ///
    /// The fence is the SGR that paints the sentinel prompt cell our shell
    /// hooks emit right after the `precmd` OSC (see `HookEvent::Fence`; bg RGB
    /// 1,2,3). Unlike OSC/DECSET passthrough — which ConPTY forwards ahead of
    /// the text it is still repainting — cell content and its attributes are
    /// re-emitted strictly in order, so every byte before the sentinel is
    /// fully-flushed command output and everything from it on belongs to the
    /// prompt. The scan matches the parameter substring rather than a full
    /// sequence because ConPTY may merge SGR parameters when re-emitting.
    ///
    /// Splitting the bytes (rather than only reacting to the emulator's Fence
    /// event) is what keeps the shell prompt OUT of the block's grid — the
    /// event alone fires at the right time but only after the whole chunk,
    /// prompt included, has already been fed. A stale sentinel from a repaint
    /// of an older prompt makes the split a harmless no-op: `finalise` does
    /// nothing unless a block is draining, and both halves route to the same
    /// still-active block.
    #[cfg(windows)]
    fn feed_split_at_fence(&mut self, bytes: &[u8], theme: &Theme) -> usize {
        const FENCE: &[u8] = b"48;2;1;2;3";
        let mut window = std::mem::take(&mut self.fence_scan_tail);
        let carry = window.len();
        window.extend_from_slice(bytes);

        if let Some(pos) = window.windows(FENCE.len()).position(|w| w == FENCE) {
            // Split THIS chunk at the fence START (the sentinel cell belongs to
            // the prompt side). Bytes from the previous chunk (the carry) were
            // already fed to the capturing block last time; backtrack past the
            // ESC[ introducer so the partial SGR doesn't leak into the block.
            let sgr_start = window[..pos]
                .iter()
                .rposition(|&b| b == 0x1b)
                .unwrap_or(pos);
            let split = sgr_start.saturating_sub(carry).min(bytes.len());
            let (head, rest) = bytes.split_at(split);
            log::debug!(
                "[drain] fence found: chunk={}B head={}B rest={}B",
                bytes.len(),
                head.len(),
                rest.len()
            );
            let (events, mut emitted) = self.feed_active_emulator(head);
            self.process_events(events, theme);
            self.finalise_draining_block(theme);
            if !rest.is_empty() {
                let (events, rest_emitted) = self.feed_active_emulator(rest);
                self.process_events(events, theme);
                emitted += rest_emitted;
            }
            emitted
        } else {
            let (events, emitted) = self.feed_active_emulator(bytes);
            self.process_events(events, theme);
            // Keep enough tail to detect a fence split across chunks, including
            // a preceding ESC[ introducer and parameters.
            let keep = window.len().min(FENCE.len() + 15);
            self.fence_scan_tail = window[window.len() - keep..].to_vec();
            emitted
        }
    }

    /// Feed bytes to the owning emulator. Returns its events plus how many
    /// bytes reached the parser (0 while synchronized output holds them).
    /// An empty `bytes` is the synchronized-output expiry tick: it still
    /// reaches the emulator so a due flush happens here.
    fn feed_active_emulator(&mut self, bytes: &[u8]) -> (Vec<TermEvent>, usize) {
        // A draining block (completed, output still flushing) keeps receiving
        // bytes until it is finalised; a newly-started block takes priority.
        if let Some(id) = self.active_block_id.or(self.draining_block_id) {
            if let Some(block) = self.blocks.get_mut(id) {
                if let Some(emu) = block.emulator.as_mut() {
                    let emitted = emu.feed(bytes);
                    let events = emu.take_events();
                    block.sync_live_line_count();
                    return (events, emitted);
                }
            }
        }

        let emitted = self.session.feed(bytes);
        (self.session.take_events(), emitted)
    }

    fn clear_session_surface(&mut self) {
        self.session.feed(b"\x1b[2J\x1b[H");
        let _ = self.session.take_events();
        self.blocks.bootstrap_lines.clear();
        self.blocks.bootstrap_height_px = 0.0;
    }

    pub(crate) fn clear_session_surface_preserving_bootstrap(&mut self) {
        self.session.feed(b"\x1b[2J\x1b[H");
        let _ = self.session.take_events();
    }

    fn process_events(&mut self, events: Vec<TermEvent>, theme: &Theme) {
        for event in events {
            match event {
                TermEvent::Hook(HookEvent::Preexec { command }) => {
                    self.submitted_unseen = false;
                    // An adopted older daemon may still emit the private
                    // launch monitor as the preexec command.
                    self.on_preexec(
                        dragent_terminal::shell_integration::agent_display_command(&command)
                            .to_string(),
                    );
                }
                TermEvent::Hook(HookEvent::Precmd { exit_code, cwd }) => {
                    let cwd_path = if cwd.is_empty() {
                        None
                    } else {
                        Some(PathBuf::from(&cwd))
                    };
                    self.on_precmd(Some(exit_code), cwd_path, theme);
                }
                TermEvent::Hook(HookEvent::Clear) => {
                    if self.should_clear_viewport() {
                        self.pending_effects
                            .push(SessionEffect::Ui(TerminalEvent::ScreenCleared));
                    }
                }
                TermEvent::Hook(HookEvent::Fence) => {
                    // The sentinel prompt cell rendered — every byte of the
                    // completed command's output has flushed through ConPTY.
                    // Event order is parse order, so this also works when the
                    // fence arrives in the same chunk as precmd (the raw
                    // byte-scanner below can't see that case). Repaint-driven
                    // repeats find nothing draining and no-op.
                    #[cfg(windows)]
                    {
                        log::debug!("[drain] fence cell rendered");
                        self.finalise_draining_block(theme);
                    }
                }
                TermEvent::SemanticPrompt(marker) => {
                    self.semantic_active = true;
                    self.handle_semantic(marker, theme);
                }
                TermEvent::TitleChanged(title) => {
                    let t = title.trim().to_string();
                    if !t.is_empty()
                        && !is_default_shell_title(&t)
                        && self.shell_title.as_deref() != Some(t.as_str())
                    {
                        self.shell_title = Some(t);
                        self.pending_effects
                            .push(SessionEffect::Ui(TerminalEvent::TitleChanged));
                    }
                }
                TermEvent::DcsReceived(response) => {
                    self.pending_effects.push(SessionEffect::PtyWrite(response));
                }
                TermEvent::Reply(response) => {
                    self.pending_effects.push(SessionEffect::PtyWrite(response));
                }
                TermEvent::ColorQuery { index } => {
                    self.note_colors_answered(&[TermEvent::ColorQuery { index }], theme);
                    let current = self.reply_theme.as_ref().unwrap_or(theme);
                    let (foreground, background) = current.reported_colors();
                    let c = if index == 10 { foreground } else { background };
                    self.pending_effects.push(SessionEffect::PtyWrite(
                        dragent_terminal::color_query_report(index, (c.r, c.g, c.b)),
                    ));
                }
                TermEvent::ColorSchemeQuery => {
                    let is_dark = self.reply_theme.as_ref().unwrap_or(theme).is_dark;
                    self.pending_effects.push(SessionEffect::PtyWrite(
                        dragent_terminal::color_scheme_report(is_dark),
                    ));
                }
                TermEvent::ClipboardWrite(text) => {
                    if let Some(effect) = osc52_write_effect(text, osc52_policy()) {
                        self.pending_effects.push(effect);
                    }
                }
                TermEvent::ClipboardReadRequest(targets) => {
                    if let Some(effect) = osc52_read_effect(targets, osc52_policy()) {
                        self.pending_effects.push(effect);
                    }
                }
                TermEvent::ScreenCleared => {
                    if self.should_clear_viewport() {
                        self.pending_effects
                            .push(SessionEffect::Ui(TerminalEvent::ScreenCleared));
                    }
                }
                // DECSCUSR: per-screen shapes live in the emulator; the
                // sync below (end of process_events) re-derives the UI
                // slots from the owning emulator, so alt enter/exit and
                // resets (0, RIS, DECSTR, precmd) all land correctly.
                TermEvent::CursorShape(_) => {}
                _ => {}
            }
        }
        self.sync_cursor_shapes();
    }

    pub(crate) fn on_preexec(&mut self, command: String) {
        #[cfg(not(target_family = "wasm"))]
        crate::agent::terminal_helper::typed::note(&command);
        self.app_colors = None;
        if std::env::var_os("DRAGENT_LOG_PTY").is_some() {
            log::info!(
                "[mem] on_preexec cmd={:?} blocks={} rss={:.0}MB",
                command.chars().take(40).collect::<String>(),
                self.blocks.blocks().len(),
                current_rss_mb(),
            );
        }
        self.hooks_active = true;
        if let Some(new_cwd) = resolve_cd_target(&self.cwd, &command).map(|cwd| self.local_cwd(cwd))
        {
            // Misspelt, the shell stays where it is.
            let is_there = self.remote_machine.is_some() || new_cwd.is_dir();
            if is_there && cwd_changed(&self.cwd, &new_cwd) {
                self.cwd = new_cwd;
                self.pending_effects
                    .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
            }
        }
        // A mirror's blocks are the host's; creating one here would duplicate it.
        if self.suppress_local_blocks {
            return;
        }
        if let Some(id) = self.active_block_id {
            if let Some(block) = self.blocks.get_mut(id) {
                block.on_preexec(Some(command));
            }
        } else {
            // No block yet means the command was typed straight at the shell
            // prompt rather than through the app's input bar, so this hook
            // report is the only text we have. Strip known shell-alias
            // expansions (e.g. Git Bash's `ls` -> `ls -F --color=auto
            // --show-control-chars`) to show what was actually typed.
            let command = crate::console::dir_listing::strip_ls_alias_flags(&command).into_owned();
            let id = self.blocks.next_id();
            let mut block = Block::new(
                id,
                command.clone(),
                self.cwd.clone(),
                self.size.rows as usize,
                self.size.cols as usize,
            );
            block.remote_filesystem = self.remote_machine.is_some();
            block.on_preexec(Some(command.clone()));
            self.blocks.begin(block);
            self.active_block_id = Some(id);
            self.input_mode = InputMode::from_submitted_command(&command);
        }
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
    }

    /// Start a command block when the user submits from the input bar (before shell hooks fire).
    /// The running program's session was closed on purpose and a new one will
    /// replace it. Without this, its block stays open and the next command is
    /// written using the old program's terminal modes, such as bracketed paste.
    /// Nothing failed or finished, so this neither marks the pane failed nor
    /// reports a completed command.
    pub fn end_running_command(&mut self, theme: &Theme) {
        if self.active_block_id.is_some() {
            self.on_precmd(Some(0), None, theme);
            self.finalise_draining_block(theme);
        }
        self.pending_effects.retain(|effect| {
            !matches!(
                effect,
                SessionEffect::Ui(TerminalEvent::BlockCompleted { .. })
            )
        });
        self.sync_alt_screen_edges();
    }

    pub fn begin_command(&mut self, command: String) {
        if Self::is_clear_command(&command) {
            self.clear_submitted = true;
        }
        if self.active_block_id.is_none() {
            self.on_preexec(command);
            self.submitted_unseen = self.active_block_id.is_some();
        }
    }

    pub(crate) fn on_precmd(
        &mut self,
        exit_code: Option<i32>,
        cwd: Option<PathBuf>,
        theme: &Theme,
    ) {
        self.app_colors = None;
        self.hooks_active = true;
        // The starting shell's first prompt. A command the app submitted
        // meanwhile is still queued in the daemon behind it, not finished.
        let startup_prompt = self.host_shell_starting.take().is_some();
        if startup_prompt {
            // Everything so far was the shell starting (its prompt, the
            // integration echo), not output of the queued command.
            if self.submitted_unseen {
                if let Some(block) = self.active_block_id.and_then(|id| self.blocks.get_mut(id)) {
                    block.discard_output();
                }
            }
            self.pending_effects
                .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
        }
        self.session.reset_pointer_modes();
        if !self.bootstrapped {
            self.bootstrapped = true;
            if self.suppress_startup_output {
                self.suppress_startup_output = false;
                self.clear_session_surface();
            } else {
                self.refresh_bootstrap_lines(theme);
            }
            self.pending_effects
                .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
        }
        if let Some(new_cwd) = cwd.map(normalize_shell_cwd).map(|cwd| self.local_cwd(cwd)) {
            if cwd_changed(&self.cwd, &new_cwd) {
                self.cwd = new_cwd;
                self.pending_effects
                    .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
            }
        }
        if self.active_block_id.is_some() && !(startup_prompt && self.submitted_unseen) {
            // Windows ConPTY interleaves this OSC into the middle of the
            // command's rendered output, so its stream position cannot be the
            // output boundary — defer the snapshot until the rendered fence.
            // Unix PTYs stream in order; finalise at the hook as usual.
            #[cfg(windows)]
            self.begin_drain(exit_code, theme);
            #[cfg(not(windows))]
            self.finalise_active_block(exit_code, theme);
        }
    }

    /// Windows ConPTY: mark the active block completed but defer its snapshot.
    ///
    /// ConPTY passes the `precmd` OSC through ahead of output it is still
    /// repainting, so finalising here would truncate the block (e.g. `ls`
    /// capturing only its first entry). Instead: record the exit code, return
    /// the input bar immediately, and keep feeding this block's emulator until
    /// the rendered `ESC[?2004h` fence, the next `preexec`, or the view's
    /// drain timeout — whichever comes first.
    #[cfg(windows)]
    fn begin_drain(&mut self, exit_code: Option<i32>, theme: &Theme) {
        // A previous block still draining (timeout not yet fired) must close
        // before the next one starts draining.
        self.finalise_draining_block(theme);
        self.submitted_unseen = false;

        let Some(id) = self.active_block_id.take() else {
            return;
        };
        if let Some(block) = self.blocks.get_mut(id) {
            block.set_completed_meta(exit_code);
        }
        self.draining_block_id = Some(id);
        self.draining_exit_code = exit_code;
        self.fence_scan_tail.clear();
        self.input_mode = self.input_mode.clone().on_block_completed();
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlockDraining));
    }

    /// Snapshot and close a block whose completion was deferred by the drain
    /// path. No-op when nothing is draining, so the fence, the drain timeout,
    /// and the next `precmd` can all call it without double-finalising.
    pub fn finalise_draining_block(&mut self, theme: &Theme) {
        let Some(id) = self.draining_block_id.take() else {
            return;
        };
        log::debug!("[drain] finalising block {id}");
        let exit_code = self.draining_exit_code.take();
        self.fence_scan_tail.clear();

        let context = if let Some(block) = self.blocks.get_mut(id) {
            block.snapshot_and_release(theme);
            let ctx = block_context_from_plain(
                block.id,
                block.command.clone(),
                block.cwd.clone(),
                exit_code,
                block.duration_ms,
                block.finished.line_count(),
                block.finished.plain_text(),
            );
            block.set_completion(ctx.clone());
            ctx
        } else {
            return;
        };

        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlockCompleted {
                context: Arc::new(context),
            }));
    }

    fn handle_semantic(&mut self, marker: SemanticMarker, theme: &Theme) {
        match marker {
            SemanticMarker::CommandStart => {
                self.submitted_unseen = false;
                let mark = self.session.cursor_abs_line();
                if self.active_block_id.is_some() {
                    self.apply_inferred_command(mark);
                } else {
                    self.start_block_for_semantic_command(mark);
                }
                self.pending_effects
                    .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
            }
            SemanticMarker::CommandEnd { exit_code } => {
                self.on_semantic_command_end(exit_code, theme);
            }
            SemanticMarker::PromptStart | SemanticMarker::PromptEnd => {
                if !self.bootstrapped {
                    self.refresh_bootstrap_lines(theme);
                }
            }
            SemanticMarker::Property { key, value } => {
                if key == "cwd" && !value.is_empty() {
                    let new_cwd = self.local_cwd(PathBuf::from(&value));
                    if cwd_changed(&self.cwd, &new_cwd) {
                        self.cwd = new_cwd;
                        self.pending_effects
                            .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
                    }
                }
            }
        }
    }

    fn start_block_for_semantic_command(&mut self, mark: usize) {
        let command = self.infer_command_text(mark);
        let id = self.blocks.next_id();
        let block = Block::new(
            id,
            command.clone(),
            self.cwd.clone(),
            self.size.rows as usize,
            self.size.cols as usize,
        );
        let mut block = block;
        block.remote_filesystem = self.remote_machine.is_some();
        block.on_preexec(if command.is_empty() {
            None
        } else {
            Some(command.clone())
        });
        self.blocks.begin(block);
        self.active_block_id = Some(id);
        if !command.is_empty() {
            self.input_mode = InputMode::from_submitted_command(&command);
        }
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
    }

    /// Read the command line from the bootstrap emulator — the line immediately
    /// above the OSC 133 output mark.
    fn infer_command_text(&self, output_mark: usize) -> String {
        if output_mark == 0 {
            return String::new();
        }
        self.session
            .styled_lines_in(output_mark.saturating_sub(1), output_mark)
            .last()
            .map(|line| line.plain_text().trim().to_string())
            .unwrap_or_default()
    }

    fn apply_inferred_command(&mut self, output_mark: usize) {
        let inferred = self.infer_command_text(output_mark);
        if inferred.is_empty() {
            return;
        }
        if let Some(id) = self.active_block_id {
            if let Some(block) = self.blocks.get_mut(id) {
                if block.command.is_empty() {
                    block.command = inferred;
                }
            }
        }
    }

    fn on_semantic_command_end(&mut self, exit_code: Option<i32>, theme: &Theme) {
        self.semantic_active = true;
        self.session.reset_pointer_modes();
        if !self.bootstrapped {
            self.bootstrapped = true;
            self.refresh_bootstrap_lines(theme);
            self.pending_effects
                .push(SessionEffect::Ui(TerminalEvent::StatusChanged));
        }
        if self.active_block_id.is_some() {
            self.finalise_active_block(exit_code, theme);
        }
    }

    fn finalise_active_block(&mut self, exit_code: Option<i32>, theme: &Theme) {
        self.submitted_unseen = false;
        let Some(id) = self.active_block_id.take() else {
            return;
        };

        let log_mem = std::env::var_os("DRAGENT_LOG_PTY").is_some();
        let rss_before = if log_mem { current_rss_mb() } else { 0.0 };
        let context = if let Some(block) = self.blocks.get_mut(id) {
            block.on_completed(exit_code, theme);
            if log_mem {
                log::info!(
                    "[mem] block {} completed: snapshot {} lines, rss {:.0}->{:.0}MB",
                    block.id,
                    block.finished.line_count(),
                    rss_before,
                    current_rss_mb(),
                );
            }
            let ctx = block_context_from_plain(
                block.id,
                block.command.clone(),
                block.cwd.clone(),
                exit_code,
                block.duration_ms,
                block.finished.line_count(),
                block.finished.plain_text(),
            );
            block.set_completion(ctx.clone());
            ctx
        } else {
            return;
        };

        if std::env::var_os("DRAGENT_LOG_BLOCK_CONTEXT").is_some() {
            log::debug!(
                "block completed id={} cmd={:?} exit={:?} failed={} out_bytes={} truncated={}",
                context.block_id,
                context.command,
                context.exit_code,
                context.failed,
                context.output_text.len(),
                context.output_truncated,
            );
        }

        self.input_mode = self.input_mode.clone().on_block_completed();
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlocksChanged));
        self.pending_effects
            .push(SessionEffect::Ui(TerminalEvent::BlockCompleted {
                context: Arc::new(context),
            }));
    }
}

/// Just behind the first BEL or `ESC \\` in `bytes`: where a shell hook may
/// end. The hook, or the ESC of its end, may have come in an earlier chunk.
fn string_end(bytes: &[u8]) -> Option<usize> {
    if bytes.first() == Some(&b'\\') {
        return Some(1);
    }
    let bell = bytes.iter().position(|&byte| byte == 0x07).map(|at| at + 1);
    let within = &bytes[..bell.unwrap_or(bytes.len())];
    within.windows(2).position(|pair| pair == b"\x1b\\").map(|at| at + 2).or(bell)
}

#[cfg(all(test, not(windows)))]
mod prompt_after_output_tests {
    use super::*;
    use crate::terminal::model::TerminalSessionCore;

    /// However the bytes of two commands arrive, the prompt behind each is
    /// not part of its output.
    #[test]
    fn a_prompt_never_ends_up_in_the_output_before_it() {
        let theme = Theme::default();
        let size = SizeInfo {
            cols: 80,
            rows: 24,
            cell_width: 8.0,
            cell_height: 14.0,
            viewport_width_px: 640.0,
            viewport_height_px: 336.0,
        };
        for end in ["\x07", "\x1b\\"] {
            let runs = [("make", "the disk is full", 1), ("ls", "one two", 0)].map(|(command, said, code)| {
                let echo = format!("{command}\r\n\x1b]7979;preexec;{command}{end}");
                (command, format!("{echo}{said}\r\n\x1b]7979;precmd;{code};/repo{end}me@box:~$ "))
            });
            for chunk in 1..=runs[0].1.len() {
                let mut core = TerminalSessionCore::new(PathBuf::from("/repo"), size, false);
                for (command, bytes) in &runs {
                    core.begin_command(command.to_string());
                    for bytes in bytes.as_bytes().chunks(chunk) {
                        core.feed_pty_bytes(bytes, &theme);
                    }
                }
                let blocks = core.blocks().blocks();
                let outputs: Vec<String> =
                    blocks.iter().map(|block| block.finished.plain_text().trim().to_string()).collect();
                assert_eq!(outputs, ["the disk is full", "one two"], "{chunk} bytes at a time");
            }
        }
    }
}

#[cfg(test)]
mod osc52_policy_tests {
    use super::*;
    use crate::console::editor_settings::Osc52ClipboardAccess;

    #[test]
    fn osc52_write_gating_per_mode() {
        // Off: the write never becomes an effect.
        assert!(osc52_write_effect("hi".to_string(), Osc52ClipboardAccess::Off).is_none());
        // Write-only and read-write: the write flows to the clipboard effect.
        for access in [
            Osc52ClipboardAccess::WriteOnly,
            Osc52ClipboardAccess::ReadWrite,
        ] {
            match osc52_write_effect("hi".to_string(), access) {
                Some(SessionEffect::Ui(TerminalEvent::ClipboardWrite(text))) => {
                    assert_eq!(text, "hi");
                }
                other => panic!("expected clipboard write effect, got {other:?}"),
            }
        }
    }

    #[test]
    fn osc52_read_gating_per_mode() {
        // Off and write-only: read queries are left unanswered.
        assert!(osc52_read_effect("c".to_string(), Osc52ClipboardAccess::Off).is_none());
        assert!(osc52_read_effect("c".to_string(), Osc52ClipboardAccess::WriteOnly).is_none());
        // Read-write: the model is asked to answer from the clipboard.
        match osc52_read_effect("c".to_string(), Osc52ClipboardAccess::ReadWrite) {
            Some(SessionEffect::ClipboardReadRequest(targets)) => assert_eq!(targets, "c"),
            other => panic!("expected clipboard read request effect, got {other:?}"),
        }
    }
}

/// A host checkpoint decoded for [`TerminalSessionCore::apply_host_resume`].
/// `blank` when the checkpoint came from a terminal service of another build
/// and a blank screen of the pane's size stands in for it. `from_snapshot`
/// when a version-independent screen snapshot was seeded instead: not blank,
/// but still worth one repaint nudge when it holds an alt screen.
pub(crate) struct HostResumeScreen {
    pub(crate) emulator: Emulator,
    pub(crate) blank: bool,
    pub(crate) from_snapshot: bool,
}
