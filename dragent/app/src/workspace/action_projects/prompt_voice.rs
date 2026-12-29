//! Moved verbatim from `action_projects.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::super::share_sheet;
use super::super::viewer_bar;
use super::super::{InputEditor, InputEditorEvent, InputMode, LanguageNavigationCapabilities};
use crate::agent::workspace_execution::{
    next_workspace_launch_action, next_workspace_retry_wait_ms, WorkspaceExecutionRuntime,
    WorkspaceLaunchAction, WorkspaceLaunchPolicy, WorkspacePipelineAction,
    WorkspaceResolvedToolAction, WorkspaceToolRequest,
};
use crate::auth::{AuthManager, AuthManagerEvent};
use crate::realtime::manager::{SessionManager, SessionManagerEvent};
use crate::settings::AccountStore;
use crate::settings::{SettingsEvent, SettingsView};
use crate::setup::UiSettings;
use crate::terminal::{TerminalEvent, TerminalView};
use crate::theme::{
    Theme, DEFAULT_LEFT_PANEL_WIDTH, DEFAULT_RIGHT_PANEL_WIDTH, HEADER_BAR_HEIGHT, MIN_PANEL_WIDTH,
    UI_FONT_SIZE, WORKSPACE_PADDING,
};
use dragent_session_protocol::workspace::{
    CorrelationId, WorkspaceCommandEnvelope, WorkspaceCommandId, WorkspaceCommandPayload,
    WorkspaceEventEnvelope, WorkspaceEventPayload, WORKSPACE_PROTOCOL_VERSION,
};
use dragent_session_protocol::{AccessLevel, ParticipantId, Role};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use warpui::color::ColorU;
use warpui::elements::{
    drag_resize_handle, resizable_state_handle, resizable_state_handle_initialized, Align,
    ChildAnchor, ChildView, ClippedScrollStateHandle, ConstrainedBox, Container,
    CrossAxisAlignment, DispatchEventResult, DragBarSide, DragResizeAxis, DragResizeElement,
    DragResizeHandle, DropTarget, Element, Empty, EventHandler, Expanded, Flex, MainAxisAlignment,
    MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    PositionedElementAnchor, PositionedElementOffsetBounds, Resizable, ResizableStateHandle,
    SavePosition, Shrinkable, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::r#async::Timer;
use warpui::{
    AppContext, Entity, EntityId, GetSingletonModelHandle, ReadModel, ReadView, SingletonEntity,
    TypedActionView, UpdateModel, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::clipboard::ClipboardContent;
use warpui_core::elements::{Clipped, Hoverable, MouseStateHandle};
use warpui_core::fonts::Cache as FontCache;
use warpui_core::platform::Cursor;
use warpui_core::platform::FilePickerConfiguration;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_MD};
use crate::process_ext::NoWindow;
use dragent_editor::{
    char_index_to_lsp_position, lsp_position_to_char_index, LanguageRequest, LanguageRequestKind,
    TextPosition, TextRange,
};
use dragent_language_services::{
    LanguageServerCatalog, LanguageServerKey, LanguageServiceClient, LanguageServiceClientConfig,
    LanguageServiceEvent, SyncedDocument,
};

use super::super::pane::WorkspacePane;
use super::super::pane_layout::{
    LayoutNode, PaneLayout, SplitDirection, SplitId, SplitSide, EDITOR_PANE_ID, MIN_PANE_HEIGHT,
    MIN_PANE_WIDTH,
};
use super::super::project_sidebar::{
    find_git_root, ProjectSidebarModel, ProjectSidebarView, ReviewPrState,
};
// Re-exported so existing `super::super::view::ReviewShipState` paths keep working
// during the migration; new code should import from `review_pr_service`.
// Re-exported so existing `super::super::…` and test paths keep working during the
// migration; new code should import from `project_naming`.
// Glob import during migration: shaping helpers moved to `shape_parse`
// verbatim; call sites below are unchanged.
pub(crate) use super::super::project_naming::{
    clone_target_name, default_projects_dir, is_default_work_label, local_branch_name,
    parse_worktree_list, should_replace_project_tab_label, valid_project_name, worktree_dir,
};
pub(crate) use super::super::review_pr_service::{
    query_review_pr_state, query_review_ship_state, CachedReviewPr, ReviewShipState,
};
use super::super::shape_parse::*;
use super::super::sidebar::color_from_hex;
use super::super::view_overlays::ExplorerPrompt;
use super::super::{
    chrome_inset, content_header, header, left_panel, pane_layout, persistence, sidebar,
    split_tab_header, DropSide, PaneDropZone, ProjectFolderIntent, SidebarFocus, WorkItemView,
    WorkspaceAction, DEFAULT_SESSION_TITLE,
};
use dragent_persistence::{SerializedPaneLayout, SerializedSplitDirection};
use dragent_workspace_model::{
    task_coordination_thread_id, ActorKind, ActorRef, AgentMessage as WorkspaceAgentMessage,
    AgentMessageId, AgentMessageKind, AgentMessageRouting, AttentionItem, AttentionItemId,
    AttentionKind, AttentionResolution, AttentionStatus, BuiltInLayout, ChargingAuthorization,
    ChargingMode, CommunicationThread, ExecutionAttemptId, LayoutAxis, LayoutChromeState,
    LayoutCollection, LayoutInstance, LayoutPanelState, LayoutScope, MessageDeliveryState, Project,
    ProjectDocumentIndex, SurfaceDescriptor, SurfaceId, SurfaceKind, SurfaceLayoutNode,
    SurfaceRegistry, ThreadId, WorkItemId, WorkStatus, WorkspaceEvent, WorkspaceEventKind,
    WorkspaceState, MAX_LAYOUT_FOCUS_HISTORY,
};
use left_panel::LeftPanelView;
use persistence::{PersistedSession, WindowChrome, WriterHandles};

use super::super::language_nav::{parse_text_edits_for_path, DefinitionHoverResolution};
use super::super::view::WorkspaceView;
use super::super::view::{
    AddProjectMenu, ExplorerClipboardEntry, ExplorerClipboardMode, FolderGitBulkOp,
    FolderGitFileOp, LanguageDocumentSyncState, LanguageRequestPurpose,
};
use super::super::view_tabs::{apply_sidebar_visibility, refresh_sidebar_projects};

impl WorkspaceView {
    fn clear_prompt_voice_state(&mut self) {
        self.prompt_voice_ui = crate::voice::VoiceUiState::Idle;
        self.prompt_voice_gen = self.prompt_voice_gen.wrapping_add(1);
        self.prompt_voice_session = None;
        self.prompt_voice_fold = Default::default();
        self.prompt_voice_pending_confirm = None;
    }

    fn apply_prompt_voice_snapshot(
        &mut self,
        text: &str,
        is_final: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        let current = self
            .prompt_editor
            .read(ctx, |editor, _| editor.get_text().to_string());
        let updated = if is_final {
            Some(self.prompt_voice_fold.apply(&current, text, false))
        } else {
            self.prompt_voice_fold.apply_partial(&current, text, false)
        };
        let Some(updated) = updated else {
            self.prompt_notice = Some(crate::i18n::translate_fmt("teams.voice.dictating", "Dictating: {text}", &[("text", &format!("{text}"))]));
            return;
        };
        self.prompt_text = updated.clone();
        ctx.update_view(&self.prompt_editor, |editor, editor_ctx| {
            editor.set_text(&updated, editor_ctx);
        });
    }

    fn on_prompt_voice_event(
        &mut self,
        event: crate::voice::VoiceEvent,
        generation: u64,
        ctx: &mut ViewContext<Self>,
    ) {
        if generation != self.prompt_voice_gen {
            return;
        }
        match event {
            crate::voice::VoiceEvent::Live => {
                self.prompt_voice_ui = crate::voice::VoiceUiState::Recording;
            }
            crate::voice::VoiceEvent::Finishing => {
                self.prompt_voice_ui = crate::voice::VoiceUiState::Finishing;
                self.tick_prompt_voice_spinner(generation, ctx);
            }
            crate::voice::VoiceEvent::Partial(text) => {
                self.apply_prompt_voice_snapshot(&text, false, ctx)
            }
            crate::voice::VoiceEvent::Final(text) => {
                // Confirm-before-insert gate (Settings → Voice): hold the
                // finished dictation for explicit confirmation instead of
                // inserting it. The fold (rebase base) is kept so the later
                // confirm still merges cleanly with interim edits.
                match self.prompt_voice_fold.final_disposition(text) {
                    crate::voice::FinalDisposition::Insert(final_text) => {
                        self.apply_prompt_voice_snapshot(&final_text, true, ctx);
                        self.clear_prompt_voice_state();
                    }
                    crate::voice::FinalDisposition::AwaitingConfirm(final_text) => {
                        self.prompt_voice_session = None;
                        self.prompt_voice_gen = self.prompt_voice_gen.wrapping_add(1);
                        self.prompt_voice_ui = crate::voice::VoiceUiState::Idle;
                        self.prompt_notice = Some(crate::voice::review_notice(&final_text));
                        self.prompt_voice_pending_confirm = Some(final_text);
                    }
                }
            }
            crate::voice::VoiceEvent::Error(message) => {
                self.prompt_notice = Some(message);
                self.clear_prompt_voice_state();
            }
        }
        ctx.notify();
    }

    fn tick_prompt_voice_spinner(&mut self, generation: u64, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            Timer::after(Duration::from_millis(80)),
            move |view, _, ctx| {
                if view.prompt_voice_gen != generation
                    || !view.prompt_voice_ui.waits()
                {
                    return;
                }
                view.prompt_voice_spin =
                    (view.prompt_voice_spin + 1) % crate::icons::SPINNER_FRAMES;
                view.tick_prompt_voice_spinner(generation, ctx);
                ctx.notify();
            },
        );
    }

    pub(super) fn toggle_prompt_voice_input(&mut self, ctx: &mut ViewContext<Self>) {
        use crate::voice::VoiceUiState;
        // A held dictation confirms on the next toggle: insert it now.
        if self.prompt_voice_session.is_none() && self.prompt_voice_ui == VoiceUiState::Idle {
            if let Some(pending) = self.prompt_voice_pending_confirm.take() {
                self.apply_prompt_voice_snapshot(&pending, true, ctx);
                self.prompt_voice_fold = Default::default();
                self.prompt_notice = None;
                ctx.notify();
                return;
            }
        }
        if self.prompt_voice_ui == VoiceUiState::Finishing {
            return;
        }
        if let Some(session) = self.prompt_voice_session.take() {
            // Before anything could be said, it is thrown away instead.
            if self.prompt_voice_ui != VoiceUiState::Connecting {
                session.stop();
            }
            if self.prompt_voice_ui == VoiceUiState::Connecting {
                self.clear_prompt_voice_state();
            } else {
                let generation = self.prompt_voice_gen;
                ctx.spawn(Timer::after(crate::voice::finish_wait()), move |view, _, ctx| {
                    if view.prompt_voice_gen == generation
                        && view.prompt_voice_ui != VoiceUiState::Idle
                    {
                        view.clear_prompt_voice_state();
                        ctx.notify();
                    }
                });
            }
            ctx.notify();
            return;
        }
        if self.prompt_voice_ui != VoiceUiState::Idle {
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        match crate::voice::start(tx, ctx.view_id()) {
            Ok(session) => {
                self.prompt_voice_gen = self.prompt_voice_gen.wrapping_add(1);
                let generation = self.prompt_voice_gen;
                self.prompt_voice_session = Some(session);
                self.prompt_voice_ui = VoiceUiState::Connecting;
                self.prompt_voice_spin = 0;
                self.prompt_notice = None;
                let existing = self
                    .prompt_editor
                    .read(ctx, |editor, _| editor.get_text().to_string());
                self.prompt_voice_fold = crate::voice::new_fold(existing);
                self.prompt_voice_pending_confirm = None;
                self.tick_prompt_voice_spinner(generation, ctx);
                ctx.spawn_stream_local(
                    rx,
                    move |view, event, ctx| view.on_prompt_voice_event(event, generation, ctx),
                    |_, _| {},
                );
                ctx.spawn(
                    Timer::after(crate::voice::CONNECT_WAIT),
                    move |view, _, ctx| {
                        if view.prompt_voice_gen == generation
                            && view.prompt_voice_ui == VoiceUiState::Connecting
                        {
                            view.prompt_voice_session = None;
                            view.prompt_notice =
                                Some(crate::i18n::translate("workspace.action_projects.prompt_voice.dictation-did-not-connect", "The dictation engine did not connect."));
                            view.clear_prompt_voice_state();
                            ctx.notify();
                        }
                    },
                );
            }
            Err(message) => self.prompt_notice = Some(message),
        }
        ctx.notify();
    }
}

impl WorkspaceView {
    /// The dictation shortcut away from any text box: the box on the screen,
    /// else the tab in front.
    pub(in crate::workspace) fn dictate_into_what_is_open(&mut self, ctx: &mut ViewContext<Self>) {
        if !crate::voice::keys::pressed() {
            return;
        }
        if crate::voice::on_screen(self.workspace_view_id, ctx) {
            if self.project_start_visible {
                self.toggle_prompt_voice_input(ctx);
            } else {
                self.toggle_shape_voice_input(ctx);
            }
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        if crate::voice::on_screen(self.teams_view.id(), ctx) {
            let teams = self.teams_view.clone();
            return ctx.update_view(&teams, |teams, ctx| teams.toggle_voice(ctx));
        }
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
        match front.map(|tab| tab.pane.clone()) {
            Some(WorkspacePane::Chat(chat)) => chat.update(ctx, |chat, ctx| chat.dictate(ctx)),
            Some(WorkspacePane::Terminal(terminal)) => {
                ctx.update_view(&terminal, |terminal, ctx| terminal.toggle_voice_input(ctx))
            }
            _ => {}
        }
    }
}
