//! WorkspaceView construction.
//!
//! Responsible for:
//! - building the WorkspaceView with all child models and subscriptions
//! - restoring persisted session state into a new view
//!
//! Not responsible for:
//! - rendering, actions, or coordination drivers (sibling view_* modules)
//!
//! The block here is impl WorkspaceView: same type, same behavior.

use super::share_sheet;
use super::viewer_bar;
use super::{InputEditor, InputEditorEvent, InputMode, LanguageNavigationCapabilities};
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

use super::pane::WorkspacePane;
use super::pane_layout::{
    LayoutNode, PaneLayout, SplitDirection, SplitId, SplitSide, EDITOR_PANE_ID, MIN_PANE_HEIGHT,
    MIN_PANE_WIDTH,
};
use super::project_sidebar::{
    find_git_root, ProjectSidebarModel, ProjectSidebarView, ReviewPrState,
};
// Re-exported so existing `super::view::ReviewShipState` paths keep working
// during the migration; new code should import from `review_pr_service`.
// Re-exported so existing `super::…` and test paths keep working during the
// migration; new code should import from `project_naming`.
// Glob import during migration: shaping helpers moved to `shape_parse`
// verbatim; call sites below are unchanged.
// Glob import during migration: execution delivery helpers moved verbatim.
use super::execution_delivery::*;
// Glob import during migration: language navigation helpers moved verbatim.
use super::language_nav::*;
pub(crate) use super::project_naming::{
    clone_target_name, default_projects_dir, is_default_work_label,
    should_replace_project_tab_label, valid_project_name,
};
pub(crate) use super::review_pr_service::{
    query_review_pr_state, query_review_ship_state, CachedReviewPr, ReviewShipState,
};
use super::shape_parse::*;
use super::sidebar::color_from_hex;
use super::view_overlays::ExplorerPrompt;
use super::{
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
use uuid::Uuid;

use super::project_naming::default_pane_cwd;
use super::view::WorkspaceView;
use super::view::{
    AddProjectMenu, DocumentTerminalTab, PaneTab, ParkedWorkspaceWork, RemotePointer,
    WorkSurfaceIds, WorkspaceRuntimeSurface, MIN_RIGHT_PANEL_WIDTH,
};
use super::view_persistence::is_legacy_agentic_fixture;
use super::view_tabs::{
    apply_sidebar_visibility, refresh_sidebar_projects, subscribe_terminal_pane,
    subscribe_workspace_pane,
};
use super::workspace_tab::WorkspaceTab;

mod assemble;
mod build_restored;

impl WorkspaceView {
    pub(crate) fn build(ctx: &mut ViewContext<Self>, restore: bool) -> Self {
        Self::build_prepared(ctx, restore, super::prewarm::load_persistence())
    }

    /// Persistence and checkout discovery have already completed on a worker.
    pub(crate) fn build_prepared(
        ctx: &mut ViewContext<Self>,
        restore: bool,
        prepared: (
            Option<dragent_persistence::PersistedSession>,
            dragent_persistence::WriterHandles,
        ),
    ) -> Self {
        let organisation_id = dragent_persistence::current_org();
        let font_cache = ctx.get_singleton_model_handle::<FontCache>();

        let ui_font = ctx.update_model(&font_cache, |cache, _| super::prewarm::load_ui_font(cache));

        let mono_font = ctx.update_model(&font_cache, |cache, _| {
            super::prewarm::load_mono_font(cache)
        });

        // Extra (New Window) workspaces keep their own persistence writer for their
        // panes' blocks, but never restore the shared single-window session snapshot.
        let (loaded_session, persistence_writer) = prepared;
        let loaded = restore.then_some(loaded_session).flatten();
        let project_start_visible = loaded.as_ref().is_none_or(|loaded| {
            loaded.session.document.project_start_visible || loaded.session.tabs.is_empty()
        });
        let restored_document = loaded
            .as_ref()
            .map(|loaded| loaded.session.document.clone())
            .unwrap_or_default();
        let mut restored_open_project_roots = restored_document.open_project_roots.clone();
        restored_open_project_roots.retain(|root| !super::home::is_home(root));
        let workspace_trust = super::trust_store::WorkspaceTrustStore::load();
        for root in restored_document
            .workspace_tab_work_items
            .iter()
            .filter_map(|item| item.project_root.clone())
        {
            if root.is_dir()
                && !super::home::is_home(&root)
                && !restored_open_project_roots.contains(&root)
                && !super::project_naming::worktree_main_checkout(&root)
                    .is_some_and(|main| restored_open_project_roots.contains(&main))
            {
                restored_open_project_roots.push(root);
            }
        }
        if restored_open_project_roots.is_empty()
            && restored_document.root.is_dir()
            && restored_document.root != default_pane_cwd()
            && !super::home::is_home(&restored_document.root)
        {
            restored_open_project_roots.push(restored_document.root.clone());
        }
        if restore
            && restored_open_project_roots.is_empty()
            && loaded
                .as_ref()
                .is_none_or(|session| session.session.tabs.is_empty())
        {
            // Older empty-tab snapshots were discarded by the loader. Recover
            // the selected project from its independent recent-project list.
            restored_open_project_roots =
                workspace_trust.recent_roots().into_iter().rev().collect();
        }
        // Fresh installs (no saved agent) start on the configured default
        // agent (Settings → Agent → General); saved agents restore verbatim
        // even if since disabled.
        let restored_prompt_agent = match restored_document.prompt_agent.as_deref() {
            Some(saved) => Some(super::action::PromptAgent::from_saved(saved))
                .filter(|agent| *agent != super::action::PromptAgent::Dragent || crate::agent_offer::is_own(*agent))
                .unwrap_or_else(super::action_projects::default_prompt_agent),
            None => super::action_projects::default_prompt_agent(),
        };
        let restored_selected_worktree = restored_document
            .prompt_selected_worktree
            .clone()
            // A remote worktree's stand-in holds no `.git` here; the
            // machine decides, so any remote stand-in stays selected.
            .filter(|root| {
                crate::remote_fs::is_remote(root) || (root.is_dir() && root.join(".git").exists())
            });
        let restored_prompt_branch = restored_document.prompt_branch.clone().or_else(|| {
            restored_selected_worktree
                .as_ref()
                .or_else(|| restored_open_project_roots.last())
                .and_then(|root| super::project_naming::local_branch_name(root))
        });
        let restored_tab_work_items = restored_document
            .workspace_tab_work_items
            .iter()
            .map(|item| (item.owner_tab_id, item.clone()))
            .collect::<HashMap<_, _>>();
        let restored_working_copies = loaded
            .as_ref()
            .map(|loaded| loaded.working_copies.clone())
            .unwrap_or_default();
        let restored_blocks = loaded
            .as_ref()
            .map(|loaded| loaded.blocks.clone())
            .unwrap_or_default();
        let restored_agent_blocks = loaded
            .as_ref()
            .map(|loaded| loaded.agent_blocks.clone())
            .unwrap_or_default();
        let restored_layouts = loaded
            .as_ref()
            .map(|loaded| loaded.session.layouts.clone())
            .unwrap_or_default();
        let restored_workspace_work_items = loaded
            .as_ref()
            .map(|loaded| loaded.workspace_work_items.clone())
            .unwrap_or_default();
        let restored_workspace_events = loaded
            .as_ref()
            .map(|loaded| loaded.workspace_events.clone())
            .unwrap_or_default();
        let restored_canonical_workspace_events = loaded
            .as_ref()
            .map(|loaded| loaded.canonical_workspace_events.clone())
            .unwrap_or_default();
        let layout_migration_pending = restored_layouts.instances.is_empty();
        let restored_active_document = restored_document.active_relative_path.clone();
        let mut restored_open_documents = restored_document.open_relative_paths.clone();
        if let Some(active) = restored_active_document.as_ref() {
            if !restored_open_documents.contains(active) {
                restored_open_documents.push(active.clone());
            }
        }

        let locals = build_restored::build_restored(
            ctx,
            restore,
            organisation_id,
            ui_font,
            mono_font,
            persistence_writer,
            loaded,
            project_start_visible,
            restored_document,
            restored_open_project_roots,
            workspace_trust,
            restored_prompt_agent,
            restored_selected_worktree,
            restored_prompt_branch,
            restored_tab_work_items,
            restored_working_copies,
            restored_blocks,
            restored_agent_blocks,
            restored_layouts,
            restored_workspace_work_items,
            restored_workspace_events,
            restored_canonical_workspace_events,
            layout_migration_pending,
            restored_active_document,
            restored_open_documents,
        );
        assemble::assemble(ctx, restore, locals)
    }
}
