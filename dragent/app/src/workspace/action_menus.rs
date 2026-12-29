//! Workspace menus and header actions.
//!
//! Handles the corresponding WorkspaceAction variants. Called from the
//! dispatcher (view_actions); bodies moved verbatim.
//!
//! Blocks here are impl WorkspaceView: same type, same behavior.

//! Workspace action dispatch for WorkspaceView.
//!
//! Responsible for:
//! - translating WorkspaceAction intents into domain operations
//! - all action handlers (panes, tabs, terminal, agent, editor, git, sharing)
//!
//! Not responsible for:
//! - rendering (view_render / view_overlays)
//! - defining actions (action.rs)
//! - layout tree algorithms (pane_layout)
//!
//! The block here is the TypedActionView implementation for WorkspaceView:
//! same type, same behavior, organized by responsibility.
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

use super::language_nav::{parse_text_edits_for_path, DefinitionHoverResolution};
use super::view::WorkspaceView;
use super::view::{
    AddProjectMenu, ExplorerClipboardEntry, ExplorerClipboardMode, FolderGitBulkOp,
    FolderGitFileOp, LanguageDocumentSyncState, LanguageRequestPurpose,
};
use super::view_tabs::{apply_sidebar_visibility, refresh_sidebar_projects};

impl WorkspaceView {
    pub(crate) fn handle_menus_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::ToggleLayoutMenu => {
                self.layout_menu_open = !self.layout_menu_open;
                self.close_org_menus();
                ctx.notify();
            }
            WorkspaceAction::CloseLayoutMenu => {
                if self.layout_menu_open {
                    self.layout_menu_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::SelectWorkspaceLayout(layout) => {
                self.select_workspace_layout(*layout, ctx);
            }
            WorkspaceAction::ToggleAddProjectMenu => {
                // The sidebar's add button opens the Add Project dialog
                // (Local or a remote machine), not a menu.
                if self.clone_busy {
                    return;
                }
                self.clone_url_error = None;
                self.handle_add_project_action(
                    &super::add_project::AddProjectAction::Open { machine: None },
                    ctx,
                );
            }
            WorkspaceAction::CloseAddProjectMenu => {
                if self.clone_busy {
                    return;
                }
                self.add_project_menu = AddProjectMenu::Closed;
                self.clone_url_error = None;
                ctx.notify();
            }
            WorkspaceAction::ToggleNewTabPicker => {
                self.new_tab_picker_from_sidebar = false;
                self.new_tab_picker_open = !self.new_tab_picker_open;
                ctx.notify();
            }
            WorkspaceAction::ToggleNewTabPickerFromSidebar => {
                self.new_tab_picker_open = false;
                self.new_tab_picker_from_sidebar = false;
                if let Some(root) = self.active_project_root() {
                    self.handle_action(&WorkspaceAction::OpenProjectWorkspacePrompt { root }, ctx);
                } else {
                    self.project_start_visible = true;
                    self.project_start_mode = None;
                    self.project_start_error = None;
                    self.sync_left_panel(ctx);
                    ctx.notify();
                }
            }
            WorkspaceAction::CloseNewTabPicker => {
                self.new_tab_picker_open = false;
                ctx.notify();
            }
            WorkspaceAction::ToggleUsageMenu => {
                let open = !self.usage_menu_open;
                self.close_org_menus();
                self.sync_org_menu_highlight(ctx);
                self.layout_menu_open = false;
                self.usage_menu_open = open;
                if open {
                    // Each opening starts on the most relevant agent, with
                    // fresh readings.
                    self.usage_menu_agent = None;
                    #[cfg(not(target_family = "wasm"))]
                    self.refresh_agent_usage(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::RailUsageHover { tag, hovered } => {
                if *hovered {
                    if self.rail_usage_card.as_deref() != Some(tag.as_str()) {
                        self.rail_usage_card_hovered = false;
                    }
                    #[cfg(not(target_family = "wasm"))]
                    let opening = self.rail_usage_card_tag().is_none();
                    self.rail_usage_card = Some(tag.clone());
                    self.rail_usage_ring_hovered = true;
                    // A card opening checks for fresher limits.
                    #[cfg(not(target_family = "wasm"))]
                    if opening {
                        self.refresh_agent_usage(ctx);
                    }
                } else if self.rail_usage_card.as_deref() == Some(tag.as_str()) {
                    self.rail_usage_ring_hovered = false;
                }
                ctx.notify();
            }
            WorkspaceAction::RailUsageCardHover(hovered) => {
                self.rail_usage_card_hovered = *hovered;
                ctx.notify();
            }
            WorkspaceAction::ToggleRailUsageDetails => {
                self.rail_usage_details = !self.rail_usage_details;
                crate::settings::AppSettings::set_usage_card_details(self.rail_usage_details);
                ctx.notify();
            }
            WorkspaceAction::OpenRailUsageSettings => {
                self.rail_usage_card = None;
                self.rail_usage_ring_hovered = false;
                self.rail_usage_card_hovered = false;
                self.handle_org_menu_action(
                    &WorkspaceAction::OpenSettingsSection(crate::settings::SettingsSection::Usage),
                    ctx,
                );
            }
            WorkspaceAction::ToggleAwakeMenu => {
                let open = !self.awake_menu_open;
                self.close_status_menus();
                self.awake_menu_open = open;
                ctx.notify();
            }
            WorkspaceAction::CloseAwakeMenu => {
                if self.awake_menu_open {
                    self.awake_menu_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::ToggleDiskMenu => {
                let open = !self.disk_menu_open;
                self.close_status_menus();
                self.disk_menu_open = open;
                self.disk_clear_armed = None;
                self.disk_notice = None;
                #[cfg(not(target_family = "wasm"))]
                if open {
                    super::status_disk::rescan();
                    self.redraw_while_disk_measures(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::CloseDiskMenu => {
                if self.disk_menu_open {
                    self.disk_menu_open = false;
                    self.disk_clear_armed = None;
                    ctx.notify();
                }
            }
            WorkspaceAction::ClearDiskEntry(path) => {
                #[cfg(not(target_family = "wasm"))]
                if self.disk_clear_armed.as_ref() == Some(path) {
                    self.disk_clear_armed = None;
                    self.clear_disk_paths(vec![path.clone()], ctx);
                } else {
                    self.disk_clear_armed = Some(path.clone());
                }
                ctx.notify();
            }
            WorkspaceAction::ClearSafeBuildFolders => {
                #[cfg(not(target_family = "wasm"))]
                {
                    let paths: Vec<_> = super::status_disk::scan()
                        .entries
                        .into_iter()
                        .filter(|e| e.safe && e.kind == super::status_disk::Kind::Build)
                        .map(|e| e.path)
                        .collect();
                    self.clear_disk_paths(paths, ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::PortsSheetResized { delta } => {
                // Dragging the top edge up (negative) makes it taller.
                self.ports_sheet_height = (self.ports_sheet_height - delta).clamp(
                    super::ports_bar::PORTS_SHEET_MIN,
                    super::ports_bar::PORTS_SHEET_MAX,
                );
                ctx.notify();
            }
            WorkspaceAction::ToggleExternalPorts => {
                self.ports_external_open = !self.ports_external_open;
                ctx.notify();
            }
            WorkspaceAction::ToggleLocalPorts => {
                self.ports_local_open = !self.ports_local_open;
                ctx.notify();
            }
            WorkspaceAction::SharePort { port } => {
                if !self.account_logged_in_cache {
                    self.open_login_prompt(ctx);
                    return;
                }
                let port = *port;
                let sm = crate::realtime::manager::SessionManager::handle(ctx);
                ctx.update_model(&sm, |m, mctx| {
                    m.create_port_forward(mctx, port, crate::i18n::translate_fmt("workspace.action_menus.port-name", "Port {port}", &[("port", &format!("{port}"))]))
                });
                ctx.notify();
            }
            WorkspaceAction::StopListeningPort { pid } => {
                if self.port_stop_armed == Some(*pid) {
                    self.port_stop_armed = None;
                    #[cfg(not(target_family = "wasm"))]
                    {
                        // A terminal session that ends because of this stop
                        // was stopped, not lost: it isn't restarted.
                        super::host_tabs::note_deliberate_stop();
                        super::listening_ports::stop(*pid);
                    }
                } else {
                    self.port_stop_armed = Some(*pid);
                }
                ctx.notify();
            }
            WorkspaceAction::ToggleLoadMenu => {
                let open = !self.load_menu_open;
                self.close_status_menus();
                self.load_menu_open = open;
                #[cfg(not(target_family = "wasm"))]
                if open {
                    self.redraw_while_load_open(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::CloseLoadMenu => {
                if self.load_menu_open {
                    self.load_menu_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::LoadOpenAgent { tab_id } => {
                self.load_menu_open = false;
                self.handle_action(&WorkspaceAction::SelectTab { tab_id: *tab_id }, ctx);
                ctx.notify();
            }
            WorkspaceAction::LoadSleepAgents(panes) => {
                #[cfg(not(target_family = "wasm"))]
                self.sleep_agent_panes(panes.iter().copied().collect(), ctx);
                #[cfg(target_family = "wasm")]
                let _ = panes;
                ctx.notify();
            }
            WorkspaceAction::ToggleUpdatesMenu => {
                let open = !self.updates_menu_open;
                self.close_status_menus();
                self.updates_menu_open = open;
                ctx.notify();
            }
            WorkspaceAction::CloseUpdatesMenu => {
                if self.updates_menu_open {
                    self.updates_menu_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::CheckForUpdates => {
                #[cfg(not(target_family = "wasm"))]
                {
                    crate::autoupdate::request_check();
                    let agents: Vec<_> = self.prompt_installed_agents.iter().copied().collect();
                    super::status_updates::check_tools(agents, true);
                    self.redraw_while_checking_updates(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::UpdateAgentTools(agents) => {
                #[cfg(not(target_family = "wasm"))]
                self.update_agent_tools(agents, ctx);
                #[cfg(target_family = "wasm")]
                let _ = agents;
            }
            WorkspaceAction::UpdateAgentInTerminal(agent) => {
                #[cfg(not(target_family = "wasm"))]
                self.update_agent_in_terminal(*agent, ctx);
                #[cfg(target_family = "wasm")]
                let _ = agent;
            }
            WorkspaceAction::ChooseAwake(choice) => {
                crate::settings::shortcut_settings::choose_awake(*choice);
                self.awake_menu_open = false;
                ctx.notify();
            }
            WorkspaceAction::CloseUsageMenu => {
                if self.usage_menu_open {
                    self.usage_menu_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::SelectUsageAgent(agent) => {
                self.usage_menu_agent = Some(*agent);
                ctx.notify();
            }
            WorkspaceAction::OpenPastSessions => {
                #[cfg(not(target_family = "wasm"))]
                self.open_past_sessions(ctx);
            }
            WorkspaceAction::AskDeletePastSession(index) => {
                self.past_sessions_confirm = Some(*index);
                self.past_sessions_note = None;
                ctx.notify();
            }
            WorkspaceAction::CancelDeletePastSession => {
                self.past_sessions_confirm = None;
                ctx.notify();
            }
            WorkspaceAction::DeletePastSession(index) => {
                #[cfg(not(target_family = "wasm"))]
                self.delete_past_session(*index, ctx);
            }
            WorkspaceAction::CompactAgentHistory(provider) => {
                #[cfg(not(target_family = "wasm"))]
                self.compact_agent_history(provider.clone(), ctx);
            }
            WorkspaceAction::ClearPastSessionsSearch => {
                ctx.update_view(&self.past_sessions_search_editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                    editor_ctx.focus_self();
                });
            }
            WorkspaceAction::ClosePastSessions => {
                if self.past_sessions_open {
                    self.past_sessions_open = false;
                    ctx.notify();
                }
            }
            WorkspaceAction::ResumePastSession(index) => {
                #[cfg(not(target_family = "wasm"))]
                self.resume_past_session(*index, ctx);
                #[cfg(target_family = "wasm")]
                let _ = index;
            }
            WorkspaceAction::SnoozeChat { chat, until_ms } => {
                #[cfg(not(target_family = "wasm"))]
                self.snooze_chat(*chat, *until_ms, ctx);
            }
            WorkspaceAction::TogglePastSessionSnooze(index) => {
                self.past_sessions_snoozing = (self.past_sessions_snoozing != Some(*index)).then_some(*index);
                self.past_sessions_confirm = None;
                ctx.notify();
            }
            WorkspaceAction::SnoozePastSession { index, until_ms } => {
                #[cfg(not(target_family = "wasm"))]
                self.snooze_past_session(*index, Some(*until_ms), ctx);
            }
            WorkspaceAction::BringBackPastSession(index) => {
                #[cfg(not(target_family = "wasm"))]
                self.snooze_past_session(*index, None, ctx);
            }
            WorkspaceAction::ToggleContentHeaderMenu => {
                self.content_header_menu_open = !self.content_header_menu_open;
                self.split_share_menu_tab_id = None;
                ctx.notify();
            }
            WorkspaceAction::ToggleSplitShareMenu { tab_id } => {
                let tab_id = *tab_id;
                self.split_share_menu_tab_id = if self.split_share_menu_tab_id == Some(tab_id) {
                    None
                } else {
                    Some(tab_id)
                };
                self.content_header_menu_open = false;
                ctx.notify();
            }
            WorkspaceAction::CloseContentHeaderMenu => {
                self.content_header_menu_open = false;
                self.split_share_menu_tab_id = None;
                ctx.notify();
            }
            WorkspaceAction::ToggleParticipantsMenu => {
                self.participants_menu_open = !self.participants_menu_open;
                self.participant_access_open = None;
                ctx.notify();
            }
            WorkspaceAction::CloseParticipantsMenu => {
                self.participants_menu_open = false;
                self.participant_access_open = None;
                ctx.notify();
            }
            WorkspaceAction::ToggleTabMenu { tab_id } => {
                let tab_id = *tab_id;
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_menu_tab_id = if lp.sidebar_menu_tab_id == Some(tab_id) {
                        None
                    } else {
                        Some(tab_id)
                    };
                    lp_ctx.notify();
                });
                // The tab-menu overlay is painted by WorkspaceView's own
                // render (see `root` composition), not LeftPanelView's — it
                // needs its own notify to pick up the change immediately.
                ctx.notify();
            }
            WorkspaceAction::CloseTabMenu => {
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    lp.sidebar_menu_tab_id = None;
                    lp_ctx.notify();
                });
                ctx.notify();
            }
            WorkspaceAction::ToggleCreationRepository { key } => {
                let same = self.creation_expanded_repository.as_deref() == Some(key.as_str());
                self.creation_expanded_repository = if same { None } else { Some(key.clone()) };
                // Unfolding asks for that repository's pull request too.
                if !same {
                    self.refresh_creation_repo_statuses(ctx);
                    if !self.project_start_visible {
                        self.refresh_workspace_repo_statuses(false, ctx);
                    }
                }
                ctx.notify();
            }
            WorkspaceAction::PinCreationRepository { key } => {
                // Picked from "Other repositories…": show its row too,
                // unfolded, so the pick has a visible result.
                if !self
                    .creation_pinned_repositories
                    .iter()
                    .any(|pinned| pinned == key)
                {
                    self.creation_pinned_repositories.push(key.clone());
                }
                self.creation_expanded_repository = Some(key.clone());
                self.prompt_menu = None;
                // Picks beyond the first few would land folded away.
                if self.creation_pinned_repositories.len() > 4 {
                    self.creation_repos_show_all = true;
                }
                self.refresh_creation_repo_statuses(ctx);
                ctx.notify();
            }
            WorkspaceAction::ToggleCreationEnvironment => {
                self.prompt_environment_open = !self.prompt_environment_open;
                // Opening the card reads the working tree for its Changes
                // row (off-thread; the row fills in when git answers).
                if self.prompt_environment_open {
                    self.refresh_creation_changes(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::TogglePortsPanel => {
                self.ports_open = !self.ports_open;
                self.ports_local_open = false;
                if self.ports_open {
                    self.language_services_open = false;
                }
                ctx.notify();
            }
            WorkspaceAction::ToggleLanguageServicesPanel => {
                self.toggle_language_services(ctx);
            }
            WorkspaceAction::OpenShareDropdown { kind } => {
                self.share_open_dropdown = Some(kind.clone());
                self.refresh_share_snapshot(ctx);
                ctx.notify();
            }
            WorkspaceAction::CloseShareDropdown => {
                self.share_open_dropdown = None;
                self.refresh_share_snapshot(ctx);
                ctx.notify();
            }
            WorkspaceAction::BlurAll => {
                self.new_tab_picker_open = false;
                // Reset sidebar focus state explicitly — the framework's on_blur
                // chain doesn't know about SidebarFocus enum values.
                ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
                    let mut changed = false;
                    if lp.sidebar_focus != SidebarFocus::None {
                        lp.sidebar_focus = SidebarFocus::None;
                        changed = true;
                    }
                    if lp.sidebar_menu_tab_id.is_some() {
                        lp.sidebar_menu_tab_id = None;
                        changed = true;
                    }
                    changed |= lp.chats_state.menu.take().is_some();
                    if changed {
                        lp_ctx.notify();
                    }
                });
                // Give focus to WorkspaceView itself.  The framework fires on_blur
                // on whoever was focused (InputEditor, ConsolePane, sidebar editor)
                // which stops cursor blinking and clears is_focused automatically.
                ctx.focus_self();
                ctx.notify();
            }
            WorkspaceAction::ToggleProjectDirectory { relative_path } => {
                let relative_path = relative_path.clone();
                let (was_expanded, was_loaded) =
                    self.project_sidebar_model.read(ctx, |model, _| {
                        (
                            model.is_directory_expanded(&relative_path),
                            model.is_directory_loaded(&relative_path),
                        )
                    });
                ctx.update_model(&self.project_sidebar_model, |model, model_ctx| {
                    model.explorer_selection = Some((relative_path.clone(), true));
                    model.toggle_directory(relative_path.clone(), model_ctx);
                });
                if !was_expanded && !was_loaded {
                    // An older whole-tree snapshot must not overwrite newly
                    // expanded children when it finishes after this request.
                    self.document_tree_refresh_epoch =
                        self.document_tree_refresh_epoch.wrapping_add(1);
                    let root = self.document_index_root.clone();
                    let sidebar_model = self.project_sidebar_model.clone();
                    let expected_root = root.clone();
                    ctx.spawn(
                        async move {
                            (
                                root.clone(),
                                super::project_documents::discover_directory(&root, &relative_path),
                                relative_path,
                            )
                        },
                        move |view, (scanned_root, index, directory), ctx| {
                            if view.document_index_root != expected_root
                                || scanned_root != expected_root
                            {
                                return;
                            }
                            view.document_index.merge(index.entries().to_vec());
                            ctx.update_model(&sidebar_model, |model, model_ctx| {
                                model.mark_directory_loaded(directory);
                                model.merge_documents(index, model_ctx);
                            });
                            ctx.notify();
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

/// How often the header's usage chip re-reads the agents' plan limits.
#[cfg(not(target_family = "wasm"))]
const AGENT_USAGE_POLL: std::time::Duration = std::time::Duration::from_secs(60);

impl WorkspaceView {
    /// Re-read every agent account's limits off the UI thread, and ask the
    /// providers for any account whose live reading is older than five
    /// minutes (one after a failure); fresher ones come from memory. Each
    /// provider's answer shows as it arrives, whatever the others take.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn refresh_agent_usage(&mut self, ctx: &mut ViewContext<Self>) {
        self.reread_agent_usage(ctx);
        // Network and child processes: blocking work, off the shared pool.
        let due = crate::bg::run_result(|| Ok(dragent_host::agent_usage_live::claim_due()));
        ctx.spawn(due, |_, due, ctx| {
            for account in due.unwrap_or_default() {
                let check = crate::bg::run_result(move || {
                    account.check();
                    Ok(())
                });
                ctx.spawn(check, |view, _, ctx| view.reread_agent_usage(ctx));
            }
        });
        self.refresh_rail_tokens(ctx);
    }

    /// Read the accounts' latest readings (files and memory) off the UI thread.
    #[cfg(not(target_family = "wasm"))]
    fn reread_agent_usage(&mut self, ctx: &mut ViewContext<Self>) {
        if self.agent_usage_loading {
            self.agent_usage_stale = true;
            return;
        }
        self.agent_usage_loading = true;
        ctx.spawn(
            async { dragent_host::agent_usage::accounts() },
            |view, accounts, ctx| {
                view.agent_usage_loading = false;
                if view.agent_usage != accounts {
                    view.agent_usage = accounts;
                    ctx.notify();
                }
                if std::mem::take(&mut view.agent_usage_stale) {
                    view.reread_agent_usage(ctx);
                }
            },
        );
    }

    /// Re-read each agent's recent token use (the usage card's Details) off
    /// the UI thread: reading conversations is blocking file work.
    #[cfg(not(target_family = "wasm"))]
    fn refresh_rail_tokens(&mut self, ctx: &mut ViewContext<Self>) {
        use dragent_host::token_usage;
        if self.rail_tokens_loading {
            return;
        }
        self.rail_tokens_loading = true;
        let read = crate::bg::run_result(|| {
            let rows = token_usage::collect();
            let mut agents: Vec<String> = rows.iter().map(|row| row.agent.clone()).collect();
            agents.sort();
            agents.dedup();
            Ok(agents
                .into_iter()
                .map(|agent| {
                    let recent = super::rail_usage_card::RECENT_RANGES
                        .map(|(_, days)| token_usage::recent(&rows, &agent, days));
                    (agent, recent)
                })
                .collect::<std::collections::HashMap<_, _>>())
        });
        ctx.spawn(read, |view, recent, ctx| {
            view.rail_tokens_loading = false;
            if let Ok(recent) = recent {
                if view.rail_token_recent != recent {
                    view.rail_token_recent = recent;
                    ctx.notify();
                }
            }
        });
    }

    /// The usage ring whose card shows: the last one hovered, while the
    /// pointer is on it or on its card.
    pub(crate) fn rail_usage_card_tag(&self) -> Option<&str> {
        self.rail_usage_card
            .as_deref()
            .filter(|_| self.rail_usage_ring_hovered || self.rail_usage_card_hovered)
    }

    /// Read the repository's star count and the person's star off the UI
    /// thread, then redraw the places that show them.
    pub(crate) fn refresh_community(&mut self, ctx: &mut ViewContext<Self>) {
        // `gh` and an HTTP call: blocking work, kept off the shared async
        // pool (and a blocking HTTP client may not run inside it at all).
        let refresh = crate::bg::run_result(|| Ok(crate::community::refresh()));
        ctx.spawn(refresh, |view, _, ctx| {
            view.community_changed(ctx);
        });
    }

    /// Star right here, like any in-app action: "Starring…", then
    /// "Starred on GitHub". It stars with the person's own `gh` sign-in;
    /// only when that can't be done (no `gh`, signed out) does it open the
    /// repository in the system browser. Already starred: nothing to do.
    pub(crate) fn star_on_github(&mut self, ctx: &mut ViewContext<Self>) {
        if crate::community::state().starred == Some(true) || !crate::community::begin_starring() {
            return;
        }
        self.community_changed(ctx);
        ctx.spawn(
            crate::bg::run_result(crate::community::star),
            |view, result, ctx| {
                if let Err(error) = result {
                    log::warn!("starring on GitHub failed, opening the repository: {error}");
                    ctx.open_url(crate::community::GITHUB_URL);
                }
                view.community_changed(ctx);
            },
        );
    }

    fn community_changed(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.update_view(&self.left_panel_view, |_, lp_ctx| lp_ctx.notify());
        ctx.update_view(&self.settings_view, |_, settings_ctx| settings_ctx.notify());
        ctx.notify();
    }

    /// Keep the chip current: read now, then every minute.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn poll_agent_usage(&mut self, ctx: &mut ViewContext<Self>) {
        self.refresh_agent_usage(ctx);
        ctx.spawn(
            warpui::r#async::Timer::after(AGENT_USAGE_POLL),
            |view, _, ctx| view.poll_agent_usage(ctx),
        );
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn refresh_agent_usage(&mut self, _: &mut ViewContext<Self>) {}

    #[cfg(target_family = "wasm")]
    pub(crate) fn poll_agent_usage(&mut self, _: &mut ViewContext<Self>) {}
}

impl WorkspaceView {
    /// The status bar's items on the right, before Ports. Also tells Stay
    /// awake how many agents work in this window.
    pub(crate) fn status_bar_items(&self, app: &AppContext) -> Vec<Box<dyn Element>> {
        use crate::settings::shortcut_settings as wake;
        let working = self.left_panel_view.read(app, |panel, _| {
            panel
                .tabs
                .iter()
                .flat_map(|row| row.agents.iter())
                .filter(|agent| {
                    agent.activity_known
                        && matches!(
                            agent.status,
                            super::worktree_status::WorktreeAgentStatus::Working { .. }
                        )
                })
                .count()
        });
        wake::set_window_agents_working(&super::desktop_catalog::contributor_key(self), working);
        let dev = crate::settings::AppSettings::global()
            .dev_permissions
            .clone();
        let mut items = Vec::new();
        #[cfg(not(target_family = "wasm"))]
        {
            // Agents are checked now and then on their own (every few hours).
            super::status_updates::check_tools(
                self.prompt_installed_agents.iter().copied().collect(),
                false,
            );
            let (tools, _) = super::status_updates::tool_updates();
            items.push(super::status_updates::render_updates_button(
                &crate::autoupdate::update_state(),
                &tools,
                &self.installs,
                self.updates_menu_open,
                &self.theme,
                self.ui_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            ));
        }
        #[cfg(not(target_family = "wasm"))]
        items.push(super::status_load::render_load_button(
            &super::status_load::measured(),
            self.load_menu_open,
            &self.theme,
            self.ui_font,
            self.mono_font,
            self.workspace_view_id,
            &self.new_tab_picker_mouse_states,
        ));
        #[cfg(not(target_family = "wasm"))]
        {
            let (free, total) = super::status_disk::free_space();
            items.push(super::status_disk::render_disk_button(
                free,
                total,
                self.disk_menu_open,
                &self.theme,
                self.ui_font,
                self.mono_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            ));
        }
        items.push(super::status_awake::render_awake_button(
            wake::awake_status(&dev),
            self.awake_menu_open,
            &self.theme,
            self.ui_font,
            self.mono_font,
            self.workspace_view_id,
            &self.new_tab_picker_mouse_states,
        ));
        items
    }

    /// The Ports tray's rows: each workspace's listening ports (by
    /// workspace, then port), and every other one on the computer.
    pub(crate) fn listening_rows(
        &self,
        app: &AppContext,
        forwarded: &[u16],
    ) -> (
        Vec<super::ports_bar::ListeningRow>,
        Vec<super::ports_bar::ListeningRow>,
    ) {
        #[cfg(not(target_family = "wasm"))]
        {
            // Each workspace's own folder, named as the workspace.
            let roots: Vec<(std::path::PathBuf, String)> = self
                .workspaces
                .iter()
                .map(|w| (w.root.clone(), w.title.clone()))
                .collect();
            let (mut mine, mut external) = (Vec::new(), Vec::new());
            for (workspace, p) in super::listening_ports::placed_listening(&roots) {
                let row = super::ports_bar::ListeningRow {
                    port: p.port,
                    pid: p.pid,
                    // Any workspace's process can be stopped, an agent's
                    // too, except this very app.
                    stoppable: workspace.is_some() && p.pid != std::process::id(),
                    program: p.program,
                    workspace: workspace.clone().unwrap_or_default(),
                    address: p.address,
                    shared: forwarded.contains(&p.port),
                    stop_armed: self.port_stop_armed == Some(p.pid),
                };
                if workspace.is_some() {
                    mine.push(row)
                } else {
                    external.push(row)
                }
            }
            mine.sort_by(|a, b| a.workspace.cmp(&b.workspace).then(a.port.cmp(&b.port)));
            (mine, external)
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (app, forwarded);
            (Vec::new(), Vec::new())
        }
    }

    /// Close every status bar popover (one shows at a time).
    pub(crate) fn close_status_menus(&mut self) {
        self.usage_menu_open = false;
        self.awake_menu_open = false;
        self.updates_menu_open = false;
        self.load_menu_open = false;
        self.disk_menu_open = false;
    }

    /// Clear these Disk space entries off the UI thread, then say what
    /// was freed.
    #[cfg(not(target_family = "wasm"))]
    fn clear_disk_paths(&mut self, paths: Vec<std::path::PathBuf>, ctx: &mut ViewContext<Self>) {
        if paths.is_empty() {
            return;
        }
        self.disk_notice = Some(crate::i18n::translate(
            "workspace.action_menus.clearing",
            "Clearing…",
        ));
        let (tx, rx) = futures::channel::oneshot::channel();
        crate::bg::detach(move || {
            let (mut freed, mut failed) = (0u64, None);
            for path in paths {
                match super::status_disk::clear(&path) {
                    Ok(bytes) => freed += bytes,
                    Err(error) => failed = Some(error),
                }
            }
            let _ = tx.send((freed, failed));
        });
        ctx.spawn(rx, |view, result, ctx| {
            if let Ok((freed, failed)) = result {
                view.disk_notice = Some(match failed {
                    Some(error) => crate::i18n::translate_fmt("workspace.action_menus.disk-freed-partial", "Freed {size}. One couldn't be cleared: {error}", &[("size", super::status_load::size(freed).as_str()), ("error", error.as_str())]),
                    None => crate::i18n::translate_fmt("workspace.action_menus.disk-freed", "Freed {size}.", &[("size", super::status_load::size(freed).as_str())]),
                });
            }
            ctx.notify();
        });
    }

    /// Redraw while Disk space measures, so sizes show as they land.
    #[cfg(not(target_family = "wasm"))]
    fn redraw_while_disk_measures(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_millis(600)),
            |view, _, ctx| {
                ctx.notify();
                if view.disk_menu_open && super::status_disk::scan().measuring {
                    view.redraw_while_disk_measures(ctx);
                }
            },
        );
    }

    /// Keep the Load panel live while it's open.
    #[cfg(not(target_family = "wasm"))]
    fn redraw_while_load_open(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_secs(2)),
            |view, _, ctx| {
                if view.load_menu_open {
                    ctx.notify();
                    view.redraw_while_load_open(ctx);
                }
            },
        );
    }

    /// Every awake agent in this window, as the Load panel lists them: by
    /// workspace, working ones first. Asleep agents (and workspaces whose
    /// agents all sleep) are left out entirely: the panel is about what
    /// is using the machine now.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn load_agents(&self, app: &AppContext) -> Vec<super::status_load::LoadAgent> {
        use super::status_load::{AgentPhase, LoadAgent};
        use super::worktree_status::WorktreeAgentStatus as S;
        let names: std::collections::HashMap<usize, String> = self
            .workspaces
            .iter()
            .map(|w| (w.id, w.title.clone()))
            .collect();
        let resources = &self.agent_resources;
        let mut agents: Vec<LoadAgent> = self.left_panel_view.read(app, |panel, _| {
            panel
                .tabs
                .iter()
                .flat_map(|tab| tab.agents.iter().map(move |agent| (tab, agent)))
                .map(|(tab, agent)| {
                    let id = agent.pane_id.to_string();
                    let phase = if super::agent_sleep::is_pane_asleep(agent.pane_id) {
                        AgentPhase::Asleep
                    } else if resources.waiting.iter().any(|a| a.id == id) {
                        AgentPhase::WaitingForMemory
                    } else if resources.paused.iter().any(|a| a.id == id) {
                        AgentPhase::Paused
                    } else {
                        match agent.status {
                            S::Working { .. } => AgentPhase::Working,
                            S::Permission | S::Review | S::Failed => AgentPhase::NeedsYou,
                            S::Idle => AgentPhase::Idle,
                        }
                    };
                    LoadAgent {
                        workspace: tab
                            .workspace_id
                            .and_then(|w| names.get(&w).cloned())
                            .or_else(|| tab.project_label.clone())
                            .unwrap_or_else(|| {
                                crate::i18n::translate(
                                    "workspace.action_menus.this-window",
                                    "This window",
                                )
                            }),
                        workspace_id: tab.workspace_id,
                        tab_id: tab.id,
                        pane: agent.pane_id,
                        name: tab.label.clone(),
                        tool: agent
                            .tool
                            .map(|t| t.label().to_string())
                            .unwrap_or_else(|| crate::i18n::translate("workspace.action_menus.agent", "Agent").into()),
                        image: agent.image.clone(),
                        phase,
                        bytes: resources.memory_bytes.get(&agent.pane_id).copied(),
                    }
                })
                .collect()
        });
        agents.retain(|agent| agent.phase != AgentPhase::Asleep);
        let rank = |p: AgentPhase| match p {
            AgentPhase::Working => 0,
            AgentPhase::NeedsYou => 1,
            AgentPhase::WaitingForMemory | AgentPhase::Paused => 2,
            AgentPhase::Idle => 3,
            AgentPhase::Asleep => 4,
        };
        agents.sort_by(|a, b| {
            a.workspace
                .cmp(&b.workspace)
                .then(rank(a.phase).cmp(&rank(b.phase)))
        });
        agents
    }

    /// Redraw now and then while an update check runs, so its result shows.
    #[cfg(not(target_family = "wasm"))]
    fn redraw_while_checking_updates(&mut self, ctx: &mut ViewContext<Self>) {
        ctx.spawn(
            warpui::r#async::Timer::after(std::time::Duration::from_millis(700)),
            |view, _, ctx| {
                ctx.notify();
                if super::status_updates::tool_updates().1 {
                    view.redraw_while_checking_updates(ctx);
                }
            },
        );
    }
}
