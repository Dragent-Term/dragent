//! Second `TerminalView` impl block (restore, input plumbing); split from `terminal_session`.
use crate::workspace::ErrorNotice;

use super::actions::TerminalAction;
use super::terminal_helpers::*;
use super::terminal_session::terminal_colors;
use super::terminal_side_shell::*;
use super::terminal_view::{BranchDiffOp, TerminalView, RESIZE_PADDING_X, RESIZE_PADDING_Y};
use crate::agent::input_classifier::{
    heuristic::HeuristicInputClassifier, ClassifyContext, InputClassifier,
};
use crate::agent::{DetectedInputType, InputConfig, TabSessionKind};
#[cfg(target_family = "wasm")]
use crate::channel_ext::SendBlockingCompat;
use crate::console::ai_toolbar::{self, AiPanelActions, AiTool};
use crate::console::block_filter::{block_output_lines, count_block_matches};
use crate::console::command_intel;
use crate::console::dir_listing::{resolve_entry_path, DirSort, DirView};
use crate::console::editor_settings::EditorSettings;
use crate::console::escape_parse::styled_to_colored;
use crate::console::fs_suggest::should_suggest_paths;
use crate::console::history_search::HistorySearchState;
use crate::console::input_bar;
use crate::console::input_editing;
use crate::console::input_overlays;
use crate::console::path_picker::PathPicker;
use crate::console::prefixed_history;
use crate::console::shell_aliases::ShellAliases;
use crate::console::suggest_engine::SuggestEngine;
use crate::console::workflow_search::WorkflowSearchState;
use crate::console::workflows::{Workflow, WorkflowSession, WorkflowStore};
use crate::icons::ICON_SIZE_SM;
use crate::process_ext::NoWindow;
use crate::setup::UiSettings;
use crate::terminal::input::{
    encode_keystroke, encode_paste, map_pointer_to_cell, modifiers_from_ui, mouse_event,
    scroll_arrow_bytes, should_encode_wheel_as_mouse,
    should_forward_key_to_pty_while_ai_panel_open, should_passthrough_mouse, wheel_button,
    RichInputKeyContext,
};
use crate::terminal::manager::TerminalManager;
use crate::terminal::model::block_height_tree::BlockHeightIndex;
use crate::terminal::model::{
    ShellLinkStatus, SizeInfo, SizeReason, SizeUpdate, TerminalEvent, TerminalModel,
};
use crate::terminal::render::{
    build_alt_screen_ui, build_block_options_menu, build_bootstrap_grid_ui,
    build_sticky_block_header, build_visible_block_list_column, dir_grid_content_width,
    extract_prompt_tail, sample_ai_chrome, BlockListScrollAdapter, BlockRenderContext,
    CellGlyphCache, CellMetrics, DiagramCanvasState, StickyBlockHeader, TerminalSizeElement,
    BLOCK_HEADER_HEIGHT, BLOCK_LIST_BOTTOM_POSITION_ID,
};
use crate::terminal::viewport::{
    is_block_list_virtualization_enabled, ScrollMode, ScrollPosition, ViewportState,
};
use crate::terminal::TerminalEventListener;
use crate::theme::{Theme, INPUT_FONT_SIZE, TERMINAL_PADDING_LEFT};
use crate::workspace::persistence::PersistedBlock;
use crate::workspace::{InputEditor, InputEditorEvent, InputMode, DEFAULT_SESSION_TITLE};
use async_channel::Sender;
use dragent_pty::{resolve_shell, PtyEvent, SessionPlatform};
use dragent_resource_policy::{ActivityLevel, MemoryPressure, ResourceBudget};
use dragent_shell_hooks::ShellKind;
use dragent_terminal::{MouseButton, MouseEventKind, TermMode};
use parking_lot::{FairMutex, RwLock};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, Dismiss, DispatchEventResult, Element, EventHandler, Expanded,
    Fill, Flex, Hoverable, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement,
    ParentOffsetBounds, PositionedElementAnchor, PositionedElementOffsetBounds, SavePosition,
    ScrollStateHandle, Scrollable, ScrollableElement, ScrollbarWidth, SelectableArea,
    SelectionHandle, SelectionUpdateArgs, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::Vector2F;
use warpui::keymap::Keystroke;
use warpui::platform::Cursor;
use warpui::ui_components::components::{Coords, UiComponent, UiComponentStyles};
use warpui::ui_components::tool_tip::Tooltip;
use warpui::units::{IntoPixels, Pixels};
use warpui::{
    r#async::Timer, AppContext, Entity, EntityId, FocusContext, GetSingletonModelHandle,
    ModelHandle, ReadModel, TypedActionView, UpdateModel, UpdateView, View, ViewContext,
    ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{LiveElement, ScrollTarget, ScrollToPositionMode};
use warpui_core::event::{KeyState, ModifiersState};
use warpui_core::fonts::Cache as FontCache;
use warpui_core::platform::keyboard::KeyCode;
use warpui_core::scene::Border;
use warpui_core::scene::{CornerRadius, Radius};
use warpui_core::WindowId;
use web_time::Instant;

/// Most mirror bytes parsed in one turn of the UI thread.
const REMOTE_FEED_SLICE: usize = 4 * 1024;
/// How long one turn may keep parsing before yielding the frame.
const REMOTE_FEED_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

impl TerminalView {
    #[cfg(any(test, feature = "performance-harness"))]
    pub fn new_with_restore(
        cwd: PathBuf,
        pane_uuid: Uuid,
        shell_title: Option<String>,
        clear_gap_height_px: f32,
        clear_gap_before_block_id: Option<i32>,
        clear_gap_after_all: bool,
        restored_blocks: Vec<PersistedBlock>,
        restored_agent_blocks: Vec<dragent_persistence::PersistedAgentBlock>,
        preferred_shell: Option<String>,
        env: Vec<(String, String)>,
        ctx: &mut ViewContext<Self>,
    ) -> Self {
        let mut view = Self::new_with_env(cwd.clone(), preferred_shell, env, ctx);
        view.restore_persisted_state(
            cwd,
            pane_uuid,
            shell_title,
            clear_gap_height_px,
            clear_gap_before_block_id,
            clear_gap_after_all,
            restored_blocks,
            restored_agent_blocks,
            ctx,
        );
        view
    }

    pub(crate) fn restore_persisted_state(
        &mut self,
        cwd: PathBuf,
        pane_uuid: Uuid,
        shell_title: Option<String>,
        clear_gap_height_px: f32,
        clear_gap_before_block_id: Option<i32>,
        clear_gap_after_all: bool,
        mut restored_blocks: Vec<PersistedBlock>,
        mut restored_agent_blocks: Vec<dragent_persistence::PersistedAgentBlock>,
        ctx: &mut ViewContext<Self>,
    ) {
        // Per-root restore: migrate legacy rows once, then prefer the
        // per-root file (None when empty so bulk-loaded state still applies).
        let org = dragent_persistence::current_org();
        if restored_blocks.is_empty() && restored_agent_blocks.is_empty() {
            if let Some((blocks, agent_blocks)) =
                dragent_persistence::restore_pane_blocks(&cwd, &org, pane_uuid)
            {
                restored_blocks = blocks;
                restored_agent_blocks = agent_blocks;
            }
        } else {
            let _ = dragent_persistence::migrate_pane_to_root(&cwd, &org, pane_uuid);
        }
        crate::agent::local_tools::rebind_activity_sender(self.pane_uuid, pane_uuid);
        crate::terminal::output_activity::rebind(self.pane_uuid, pane_uuid);
        crate::realtime::phone_agent::rebind(self.pane_uuid, pane_uuid);
        self.pane_uuid = pane_uuid;
        self.load_blocks(ctx);
        if self.manager.writer().is_host() {
            // Running state comes exclusively from the daemon checkpoint. A
            // persisted Running block cannot prove that a process survived.
            let running = dragent_persistence::PersistedRunStatus::Running;
            self.host_restart_command = restored_blocks
                .iter()
                .rev()
                .find(|block| block.status == running)
                .map(|block| block.command.clone());
            restored_blocks.retain(|block| block.status != running);
        }
        self.model.update(ctx, |model, model_ctx| {
            if let Some(title) = shell_title.filter(|t| !t.is_empty()) {
                model.set_restored_shell_title(title);
            }
            if !restored_blocks.is_empty() {
                let blocks = restored_blocks
                    .into_iter()
                    .enumerate()
                    .map(|(i, b)| crate::workspace::persistence::persisted_block_to_block(b, i))
                    .collect();
                model.restore_blocks(blocks, model_ctx);
            }
            if clear_gap_height_px > 0.0 {
                let before_id = clear_gap_before_block_id.map(|id| id as usize);
                model.restore_clear_gap(
                    clear_gap_height_px,
                    before_id,
                    clear_gap_after_all,
                    model_ctx,
                );
            }
            model_ctx.notify();
        });

        // Restore agent blocks from SQLite into the agent controller.
        if !restored_agent_blocks.is_empty() {
            // Older conversations for this pane can exist unloaded in SQLite
            // (only the latest is ever auto-restored) — the true pane-wide
            // max sort_order guards the renumbering below against colliding
            // with them. Fetch once, at startup, alongside the already-blocking
            // session load.
            let true_max_sort_order = (|| -> anyhow::Result<Option<i32>> {
                let org = dragent_persistence::current_org();
                let _ = dragent_persistence::migrate_pane_to_root(&cwd, &org, pane_uuid);
                let path = dragent_persistence::db_path_for_read(&cwd)?;
                let mut conn = dragent_persistence::setup_connection(&path)?;
                dragent_persistence::max_sort_order_for_pane(&mut conn, pane_uuid)
            })()
            .unwrap_or_default();
            ctx.update_model(&self.agent_controller, |ctrl, mctx| {
                ctrl.restore_blocks_from_sql(restored_agent_blocks, true_max_sort_order);
                mctx.emit(crate::agent::AgentControllerEvent::BlocksChanged);
            });
        }

        self.rebuild_height_index(ctx);
    }

    /// Wire up SQLite persistence for agent blocks produced by this pane.
    pub fn set_agent_persistence(
        &mut self,
        pane_uuid: Uuid,
        sender: std::sync::mpsc::SyncSender<dragent_persistence::ModelEvent>,
        ctx: &mut ViewContext<Self>,
    ) {
        ctx.update_model(&self.agent_controller, |ctrl, _| {
            ctrl.set_persistence(pane_uuid, sender);
        });
    }

    pub fn active_clear_gap<C: ReadModel>(
        &self,
        ctx: &C,
    ) -> Option<crate::terminal::model::terminal_session_core::ActiveClearGap> {
        self.model.read(ctx, |m, _| {
            m.with_core(|core| core.active_clear_gap().cloned())
        })
    }

    /// Persist the current clear-gap state to SQLite (via the persistence writer).
    /// Call this whenever terminal events change the gap height so it survives restart.
    pub fn persist_clear_gap_if_changed(
        &self,
        writer: &std::sync::mpsc::SyncSender<dragent_persistence::ModelEvent>,
        ctx: &mut ViewContext<Self>,
    ) {
        let gap = self.active_clear_gap(ctx);
        let (height_px, before_block_id, after_all) = match gap {
            Some(g) => (
                g.current_height_px,
                g.before_block_id.map(|id| id as i32),
                g.after_all,
            ),
            None => (0.0, None, false),
        };
        let _ = writer.send(dragent_persistence::ModelEvent::UpdateClearGap {
            pane_uuid: self.pane_uuid,
            height_px,
            before_block_id,
            after_all,
        });
    }

    pub fn pane_uuid(&self) -> Uuid {
        self.pane_uuid
    }

    /// Feed broadcast output from a shared session into this MIRROR view's core,
    /// exactly as if it came from a local PTY — so the same block/alt-screen
    /// rendering runs and the mirror looks identical to the host. Then drain the
    /// resulting effects to repaint.
    /// Show (or clear, with `None`) the host-connection notice under the
    /// input. Other notices are never overwritten by a clear.
    pub fn set_host_notice(&mut self, notice: Option<String>, ctx: &mut ViewContext<Self>) {
        match notice {
            Some(text) => {
                self.shell_starting_notice = false;
                self.input_notice = Some(text);
                self.host_notice_active = true;
                self.host_wait = None;
            }
            // Clearing the connection notice (every streamed output batch does)
            // must not lift the starting notice: submit stays blocked until the
            // shell's first prompt, or early input queues and runs later.
            None if self.shell_starting_notice
                && self
                    .model
                    .read(ctx, |m, _| m.host_shell_starting().is_some()) =>
            {
                return;
            }
            None if self.host_notice_active => {
                self.shell_starting_notice = false;
                self.input_notice = None;
                self.host_notice_active = false;
                self.host_error_notice = None;
                self.host_recovery_actions.clear();
                self.host_wait = None;
            }
            None => return,
        }
        ctx.notify();
    }

    pub(crate) fn set_host_error_notice(&mut self, notice: String, ctx: &mut ViewContext<Self>) {
        self.host_wait = None;
        if self.host_error_notice.as_ref() != Some(&notice) {
            self.show_error_notice(
                (ErrorNotice::TerminalConnectionFailed, notice.clone()),                ctx,
            );
            self.host_error_notice = Some(notice);
        }
        self.shell_starting_notice = false;
        self.input_notice = None;
        self.host_notice_active = true;
        ctx.notify();
    }

    /// Show the coloured "Starting <shell>…" line while the host shell is
    /// still starting (submit is blocked meanwhile, as for any host notice),
    /// and clear it at its first prompt.
    pub(crate) fn sync_shell_starting_notice(&mut self, ctx: &mut ViewContext<Self>) {
        match self.model.read(ctx, |m, _| m.host_shell_starting()) {
            Some(shell) if !self.shell_starting_notice => {
                let name = shell_display_name(&shell);
                self.set_host_notice(Some(crate::i18n::translate_fmt(
                        crate::terminal::ids::HOST_STARTING,
                        "Starting {name}…",
                        &[("name", name.as_str())],
                    )), ctx);
                self.shell_starting_notice = true;
                ctx.spawn(
                    warpui::r#async::Timer::after(Duration::from_secs(10)),
                    move |view, _, ctx| {
                        let still = view.model.read(ctx, |m, _| m.host_shell_starting().is_some());
                        if view.shell_starting_notice && still {
                            view.input_notice = Some(crate::i18n::translate_fmt(
                                crate::terminal::ids::HOST_STARTING_DETAIL,
                                "Starting {name}… it is slow to start on this machine. Input is held until it's ready.",
                                &[("name", name.as_str())],
                            ));
                            ctx.notify();
                        }
                    },
                );
            }
            None if self.shell_starting_notice => self.set_host_notice(None, ctx),
            _ => {}
        }
    }

    /// The pane's host session cannot be used. `actions` (empty while a
    /// replacement is starting) offer resuming or replacing it in this pane.
    pub fn set_host_unavailable(
        &mut self,
        notice: String,
        actions: Vec<super::terminal_view::HostRecoveryAction>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.set_host_error_notice(notice, ctx);
        self.host_recovery_actions = actions;
        ctx.notify();
    }

    /// Command running in this pane as last known: the daemon's checkpoint
    /// first, then the saved session.
    pub(crate) fn last_running_command(&self, app: &warpui::AppContext) -> Option<String> {
        self.model
            .read(app, |model, _| {
                model.with_core(|core| core.running_command())
            })
            .or_else(|| self.current_running_command.clone())
            .or_else(|| self.host_restart_command.clone())
    }

    /// A host-owned shell exited: same status a local PTY exit sets.
    pub fn mark_remote_exited(&mut self, code: i32, ctx: &mut ViewContext<Self>) {
        // Parsed output effects must be observed before the final lifecycle event.
        self.flush_remote_feed(ctx);
        self.handle_terminal_wakeup(ctx);
        self.on_pty_lifecycle_event(dragent_pty::PtyEvent::ProcessExited(code), ctx);
    }

    /// Apply daemon-parsed frames on the stream worker. Each frame is bounded
    /// by the daemon, releasing the display lock between replay frames.
    pub(crate) fn host_output_sink(
        &self,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> impl Fn(&dragent_host::TerminalChunk) -> bool + Send + 'static {
        let core = self.session_core.clone();
        let theme = self.theme.clone();
        let listener = self.event_listener.clone();
        move |chunk| {
            // Decode a checkpoint before taking the display lock: restoring
            // a full screen takes long enough (tens of milliseconds, far
            // more in a debug build) that the UI, which reads this terminal
            // on every frame, waited on it at launch for every restored tab.
            let decoded = chunk.resume.as_ref().map(|resume| {
                let (rows, cols) = {
                    let session = core.lock();
                    (session.size.rows, session.size.cols)
                };
                // `chunk.snapshot` rides along only when the stream worker
                // fetched it for a foreign checkpoint (see `host_streams`);
                // decoding it here stays on that background thread.
                crate::terminal::model::TerminalSessionCore::decode_host_resume_with_snapshot(
                    resume,
                    rows,
                    cols,
                    chunk.snapshot.as_ref(),
                )
            });
            let waiting = std::time::Instant::now();
            let mut session = core.lock();
            crate::terminal::performance::FEED_LOCK_WAIT.record(waiting.elapsed());
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return false;
            }
            let started = std::time::Instant::now();
            if let (Some(resume), Some(decoded)) = (&chunk.resume, decoded) {
                if let Err(error) =
                    decoded.and_then(|screen| session.apply_host_resume(resume, screen, &theme))
                {
                    log::error!("[host-tab] cannot restore terminal checkpoint: {error}");
                    return false;
                }
            }
            if let Some(operations) = chunk.operations.as_deref() {
                session.feed_operations(&chunk.data, operations, &theme);
            } else if !chunk.data.is_empty() {
                // No daemon operations (the snapshot trim in `host_streams`
                // hands over a raw suffix): parse locally so those bytes land
                // exactly once on the seeded screen.
                session.feed_pty_bytes(&chunk.data, &theme);
            }
            crate::terminal::performance::HOST_FEED.record(started.elapsed());
            drop(session);
            listener.send_wakeup();
            true
        }
    }

    pub fn feed_remote_output(&mut self, bytes: &[u8], ctx: &mut ViewContext<Self>) {
        self.remote_feed_pending.extend_from_slice(bytes);
        self.drain_remote_feed(ctx);
    }

    /// Parse everything still queued now. The host's authoritative updates
    /// (block deltas, surface, exit) describe the raw stream fed before them,
    /// so they must not be applied while a tail of it is still deferred.
    pub(crate) fn flush_remote_feed(&mut self, ctx: &mut ViewContext<Self>) {
        if self.remote_feed_pending.is_empty() {
            return;
        }
        let theme = self.theme.clone();
        while !self.remote_feed_pending.is_empty() {
            let take = self.remote_feed_pending.len().min(REMOTE_FEED_SLICE);
            let rest = self.remote_feed_pending.split_off(take);
            let slice = std::mem::replace(&mut self.remote_feed_pending, rest);
            self.session_core.lock().feed_pty_bytes(&slice, &theme);
        }
        self.handle_terminal_wakeup(ctx);
    }

    /// Parse queued mirror output in small slices, at most [`REMOTE_FEED_BUDGET`]
    /// per turn, releasing the session lock between turns so rendering (which
    /// reads the same core) is never held off by a big burst. The rest is
    /// parsed on the next turn; slices keep the byte order.
    fn drain_remote_feed(&mut self, ctx: &mut ViewContext<Self>) {
        if self.remote_feed_scheduled {
            return;
        }
        let theme = self.theme.clone();
        let started = std::time::Instant::now();
        let mut fed = false;
        {
            let mut core = self.session_core.lock();
            while !self.remote_feed_pending.is_empty() {
                let take = self.remote_feed_pending.len().min(REMOTE_FEED_SLICE);
                let rest = self.remote_feed_pending.split_off(take);
                let slice = std::mem::replace(&mut self.remote_feed_pending, rest);
                core.feed_pty_bytes(&slice, &theme);
                fed = true;
                if started.elapsed() >= REMOTE_FEED_BUDGET {
                    break;
                }
            }
        }
        if fed {
            self.handle_terminal_wakeup(ctx);
        }
        if !self.remote_feed_pending.is_empty() {
            self.remote_feed_scheduled = true;
            ctx.spawn(Timer::after(Duration::from_millis(0)), |view, _, ctx| {
                view.remote_feed_scheduled = false;
                view.drain_remote_feed(ctx);
            });
        }
    }

    pub fn terminal_model(&self) -> ModelHandle<TerminalModel> {
        self.model.clone()
    }
    pub fn cwd<C: ReadModel>(&self, ctx: &C) -> PathBuf {
        self.model.read(ctx, |m, _| m.cwd().clone())
    }
    /// Whether a full-screen program owns the terminal (vim, htop, an AI TUI).
    /// The workspace hides the right sidebar while this is true.
    /// Ids of the blocks already in this terminal. Captured when a share starts
    /// so a "clean screen" share can mark them as already-sent (see
    /// `SessionManager::suppress_scrollback`) and never replay them.
    pub fn current_block_ids<C: ReadModel>(&self, ctx: &C) -> Vec<usize> {
        self.model.read(ctx, |m, _| {
            m.with_core(|core| core.blocks().blocks().iter().map(|b| b.id).collect())
        })
    }

    pub fn is_alt_screen_active<C: ReadModel>(&self, ctx: &C) -> bool {
        self.model.read(ctx, |m, _| m.alt_screen_active())
    }
    pub fn shell_title<C: ReadModel>(&self, ctx: &C) -> Option<String> {
        self.model.read(ctx, |m, _| m.shell_title())
    }
    pub fn last_command<C: ReadModel>(&self, ctx: &C) -> Option<String> {
        self.model.read(ctx, |m, _| {
            m.with_core(|core| {
                core.blocks()
                    .blocks()
                    .last()
                    .map(|block| block.command.clone())
            })
        })
    }

    pub fn display_title<C: ReadModel>(&self, ctx: &C) -> String {
        self.model.read(ctx, |m, _| {
            if let Some(title) = m.shell_title() {
                if !title.is_empty() {
                    return title;
                }
            }
            m.cwd()
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string())
        })
    }

    pub fn is_running<C: ReadModel>(&self, ctx: &C) -> bool {
        self.model.read(ctx, |m, _| m.is_command_running())
    }

    /// Keep the global foreground-command registry in step with this pane's
    /// live command state, so tab-close and app-quit guards can see it.
    pub(crate) fn sync_foreground_registry<C: ReadModel>(&self, ctx: &C) {
        let running = self.model.read(ctx, |m, _| m.is_command_running());
        let cmd = if running {
            self.current_running_command
                .clone()
                .or(Some("a command".to_string()))
        } else {
            None
        };
        crate::confirm::set_foreground_command(self.pane_uuid, cmd);
    }
    /// Tell a daemon-owned terminal the colours it should answer queries with.
    pub(crate) fn send_terminal_colors(&self) -> bool {
        self.manager
            .writer()
            .set_terminal_colors(terminal_colors(&self.theme))
    }

    pub fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        let scheme_flipped = self.theme.is_dark != theme.is_dark;
        let previous = self.theme;
        self.theme = theme;
        // Update the reply first: an app told about the change asks again for
        // the background and picks its own colours from the answer. A
        // daemon-owned terminal does both on its side.
        let announce = {
            let mut core = self.session_core.lock();
            if scheme_flipped {
                core.note_scheme_flipped_from(&previous);
            }
            core.set_reply_theme(theme);
            scheme_flipped && !self.is_remote && core.color_scheme_updates_enabled()
        };
        if !self.send_terminal_colors() && announce {
            self.manager
                .writer()
                .write(&dragent_terminal::color_scheme_report(theme.is_dark));
        }
        // `InputEditor::set_theme` takes its OWN ctx and must call notify() on
        // it — passing `_` here (as this used to) updates the editor's color
        // fields correctly but schedules no repaint, so the old colors stayed
        // on screen until some unrelated event (focus, hover, a keystroke)
        // forced that editor to redraw anyway.
        ctx.update_view(&self.command_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        // The rich input follows the ACTIVE theme now (its background reveals the
        // theme image, so its text must match: dark on a light background, light
        // on a dark one). set_theme resets text_color but not is_agent_mode, so
        // shell highlighting stays off.
        ctx.update_view(&self.rich_input_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        // These three were missing entirely before — each is its own
        // InputEditor with its own internally-cached theme, so switching
        // themes left them showing stale colors until something else forced
        // them to rebuild: the approval-feedback box, the block output filter
        // box, and the branch-diff commit message box.
        ctx.update_view(&self.feedback_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        ctx.update_view(&self.question_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        ctx.update_view(&self.agent_box, |agent_box, ctx| {
            agent_box.set_theme(theme, ctx)
        });
        ctx.update_view(&self.block_filter_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        ctx.update_view(&self.branch_diff_commit_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        ctx.update_view(&self.new_branch_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        ctx.update_view(&self.model_search_editor, |editor, ectx| {
            editor.set_theme(theme, ectx)
        });
        // If this pane is shared, push the new theme id to viewers so their
        // mirror re-themes live (no-op when not hosting a session).
        self.broadcast_surface_state(ctx);
        ctx.notify();
    }
    pub fn active_ai_tool<C: ReadModel>(&self, ctx: &C) -> Option<AiTool> {
        self.active_ai_tool_inner(ctx)
    }

    /// True when this view is a shared-session mirror that currently HOLDS
    /// control (Edit) — i.e. a controlling viewer whose actions should drive the
    /// host desktop.
    pub(crate) fn is_remote_controller(&self) -> bool {
        self.is_remote && !self.remote_read_only
    }

    /// Controller → host: push a live input/scroll surface up so the host desktop
    /// reflects what this participant is doing. No-op unless this view is a
    /// controlling mirror (the core also role-gates it server-side).
    pub(crate) fn forward_control_surface(
        &self,
        surface: dragent_session_protocol::ControlSurface,
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.is_remote_controller() {
            return;
        }
        use warpui::SingletonEntity;
        let sm = crate::realtime::manager::SessionManager::handle(ctx);
        ctx.update_model(&sm, move |m, _| m.send_control(surface));
    }

    /// Publish the complete input-layer presentation state to a shared-session
    /// viewer. PTY output alone cannot reconstruct ghost text or AI-tool input.
    pub(crate) fn broadcast_surface_state(&self, ctx: &mut ViewContext<Self>) {
        use crate::realtime::manager::SessionManager;
        use dragent_session_protocol::TerminalSurfaceState;
        use warpui::SingletonEntity;

        // Only the shared pane publishes its surface — otherwise a theme change or
        // keystroke in a DIFFERENT pane would clobber the viewer's mirror with the
        // wrong pane's input state.
        {
            let sm = SessionManager::handle(ctx);
            let pane = self.pane_uuid;
            if !ctx.read_model(&sm, |m, _| m.shared_pane() == Some(pane)) {
                return;
            }
        }

        // The host's grid dimensions travel with every surface update so a
        // mirror sizes its emulator to the host, not its own browser window.
        let (rows, cols) = self.model.read(ctx, |m, _| {
            m.with_core(|c| {
                let s = c.size();
                (Some(s.rows), Some(s.cols))
            })
        });

        let Some(tool) = self.active_ai_tool(ctx) else {
            let sm = SessionManager::handle(ctx);
            let state = self
                .command_editor
                .read(ctx, |editor, _| TerminalSurfaceState {
                    command_input: editor.get_text().to_string(),
                    command_ghost: editor.ghost_suffix().map(str::to_string),
                    command_cursor: editor.cursor_char_index(),
                    command_running: self.current_running_command.is_some(),
                    theme_id: Some(self.theme.id.to_string()),
                    rows,
                    cols,
                    scroll_fraction: self.scroll_fraction_for_share(),
                    ..Default::default()
                });
            ctx.update_model(&sm, |m, _| m.broadcast_surface_state(state));
            return;
        };

        let sm = SessionManager::handle(ctx);
        let state = self
            .rich_input_editor
            .read(ctx, |editor, _| TerminalSurfaceState {
                command_running: self.current_running_command.is_some(),
                ai_tool: Some(tool.label().to_string()),
                ai_input: editor.get_text().to_string(),
                ai_ghost: editor.ghost_suffix().map(str::to_string),
                ai_cursor: editor.cursor_char_index(),
                theme_id: Some(self.theme.id.to_string()),
                rows,
                cols,
                scroll_fraction: self.scroll_fraction_for_share(),
                ..Default::default()
            });
        ctx.update_model(&sm, |m, _| m.broadcast_surface_state(state));
    }

    /// Host: broadcast the shared pane's block structure (command cards + styled
    /// output) to viewers. No-op unless this pane is the shared one. Only blocks
    /// not yet finalized to viewers are snapshotted, so this stays cheap to call
    /// per output chunk and on block lifecycle changes.
    pub(crate) fn broadcast_shared_blocks(&self, ctx: &mut ViewContext<Self>) {
        use warpui::SingletonEntity;
        let sm = crate::realtime::manager::SessionManager::handle(ctx);
        let pane = self.pane_uuid;
        let sharing = ctx.read_model(&sm, |m, _| m.shared_pane() == Some(pane));
        if !sharing {
            return;
        }
        let theme = self.theme;
        let skip = ctx.read_model(&sm, |m, _| m.shared_finalized_blocks());
        let snapshot = self
            .model
            .read(ctx, |m, _| m.block_share_snapshot(&theme, &skip));
        ctx.update_model(&sm, |m, _| m.broadcast_blocks(snapshot));
    }

    /// Host: broadcast the agent-block list (AI conversation) to viewers. No-op
    /// unless this pane is the shared one.
    pub(crate) fn broadcast_shared_agent_blocks(&self, ctx: &mut ViewContext<Self>) {
        use warpui::SingletonEntity;
        let sm = crate::realtime::manager::SessionManager::handle(ctx);
        let pane = self.pane_uuid;
        if !ctx.read_model(&sm, |m, _| m.shared_pane() == Some(pane)) {
            return;
        }
        let blocks = self.agent_controller.read(ctx, |c, _| {
            crate::agent::agent_share::wire_agent_blocks(c.agent_blocks())
        });
        ctx.update_model(&sm, |m, _| m.broadcast_agent_blocks(blocks));
    }

    /// Host: throttled (leading + trailing) wrapper over
    /// [`broadcast_shared_blocks`](Self::broadcast_shared_blocks) for the hot
    /// per-output-chunk path. A trailing timer guarantees the final state, so a
    /// long-running-then-idle command's last output isn't dropped by the throttle.
    pub(crate) fn broadcast_shared_blocks_throttled(&self, ctx: &mut ViewContext<Self>) {
        use crate::realtime::manager::{SessionManager, ThrottleTick};
        use warpui::SingletonEntity;
        let sm = SessionManager::handle(ctx);
        if !ctx.read_model(&sm, |m, _| m.shared_pane() == Some(self.pane_uuid)) {
            return;
        }
        match ctx.update_model(&sm, |m, _| m.block_throttle_tick(Duration::from_millis(50))) {
            ThrottleTick::Now => self.broadcast_shared_blocks(ctx),
            ThrottleTick::Arm(remaining) => {
                ctx.spawn(Timer::after(remaining), |view, _, ctx| {
                    use warpui::SingletonEntity;
                    let sm = crate::realtime::manager::SessionManager::handle(ctx);
                    ctx.update_model(&sm, |m, _| m.block_throttle_fire());
                    view.broadcast_shared_blocks(ctx);
                });
            }
            ThrottleTick::Skip => {}
        }
    }

    /// Host: throttled (leading + trailing) wrapper over
    /// [`broadcast_shared_agent_blocks`](Self::broadcast_shared_agent_blocks) for
    /// per-token streaming. The whole agent block list is re-serialized on each
    /// call, so this coalesces the flood; the trailing timer flushes the final
    /// text/state so the viewer never shows a stuck "streaming" spinner.
    pub(crate) fn broadcast_shared_agent_blocks_throttled(&self, ctx: &mut ViewContext<Self>) {
        use crate::realtime::manager::{SessionManager, ThrottleTick};
        use warpui::SingletonEntity;
        let sm = SessionManager::handle(ctx);
        if !ctx.read_model(&sm, |m, _| m.shared_pane() == Some(self.pane_uuid)) {
            return;
        }
        match ctx.update_model(&sm, |m, _| {
            m.agent_throttle_tick(Duration::from_millis(100))
        }) {
            ThrottleTick::Now => self.broadcast_shared_agent_blocks(ctx),
            ThrottleTick::Arm(remaining) => {
                ctx.spawn(Timer::after(remaining), |view, _, ctx| {
                    use warpui::SingletonEntity;
                    let sm = crate::realtime::manager::SessionManager::handle(ctx);
                    ctx.update_model(&sm, |m, _| m.agent_throttle_fire());
                    view.broadcast_shared_agent_blocks(ctx);
                });
            }
            ThrottleTick::Skip => {}
        }
    }

    /// Host: replay this pane's full current state to viewers (used when a new
    /// participant joins). The manager has already reset the block cursor, so a
    /// block snapshot re-announces every block. Also pushes agent blocks, the
    /// input surface, and the alt-screen grid if a full-screen program is active.
    pub(crate) fn resync_shared_state(&self, ctx: &mut ViewContext<Self>) {
        use warpui::SingletonEntity;
        let sm = crate::realtime::manager::SessionManager::handle(ctx);
        let pane = self.pane_uuid;
        if !ctx.read_model(&sm, |m, _| m.shared_pane() == Some(pane)) {
            return;
        }
        // DIMENSIONS FIRST. The surface state carries the host's rows×cols, and a
        // mirror re-parses the raw byte stream through its own emulator — so it
        // must know the host's WIDTH before any content arrives. Sent last (as it
        // was), a viewer joining mid-command parses the output still streaming
        // from the running command at its own default width; those lines wrap at
        // the wrong column and a terminal cannot re-wrap scrollback afterwards,
        // so the block stays visibly mangled for the rest of the session.
        self.broadcast_surface_state(ctx);
        self.broadcast_shared_blocks(ctx);
        self.broadcast_shared_agent_blocks(ctx);
        if self.model.read(ctx, |m, _| m.alt_screen_active()) {
            let theme = self.theme;
            let snap = self.model.read(ctx, |m, _| m.alt_screen_snapshot(&theme));
            ctx.update_model(&sm, |m, _| m.broadcast_alt_screen(snap));
        }
    }
}

/// What the user calls the shell at `path` ("Git Bash", "PowerShell", "zsh").
fn shell_display_name(path: &str) -> String {
    if let Some(choice) = dragent_pty::available_shells()
        .iter()
        .find(|choice| choice.path.eq_ignore_ascii_case(path))
    {
        return choice.label.clone();
    }
    let stem = std::path::Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path);
    let in_git = path
        .to_ascii_lowercase()
        .replace('/', r"\")
        .contains(r"\git\");
    match stem.to_ascii_lowercase().as_str() {
        "bash" if in_git => "Git Bash".into(),
        "pwsh" => "PowerShell".into(),
        "powershell" => "Windows PowerShell".into(),
        "cmd" => "Command Prompt".into(),
        _ => stem.to_string(),
    }
}
