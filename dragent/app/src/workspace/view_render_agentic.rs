//! Agentic (Shape / Coordinate / Review) body rendering extracted
//! verbatim from `view_render` (same type, same behavior).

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
    Theme, DEFAULT_LEFT_PANEL_WIDTH, HEADER_BAR_HEIGHT, MIN_PANEL_WIDTH, UI_FONT_SIZE,
    WORKSPACE_PADDING,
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
use super::shape_build::*;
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

use super::render_picker::{render_add_project_menu, render_new_tab_picker};
use super::view::WorkspaceView;
use super::view::{AddProjectMenu, MIN_RIGHT_PANEL_WIDTH};

impl WorkspaceView {
    pub(crate) fn render_agentic_or_dev_body(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        active_layout: BuiltInLayout,
        panels_row: Flex,
    ) -> Box<dyn Element> {
        let header_mouse_states = &self.header_mouse_states;
        let header_mouse_state = move |key: &'static str| {
            header_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_insert_with(MouseStateHandle::default)
                .clone()
        };
        // Agentic work layouts share the same work-item and surface
        // identities. Selecting a presentation changes only placement; live
        // Develop views and processes remain registered and untouched.
        // Only the agentic layouts (Shape, Coordinate, Review) show work
        // data; building it on every Develop render was pure waste.
        let agentic = matches!(
            active_layout,
            BuiltInLayout::Shape | BuiltInLayout::Coordinate | BuiltInLayout::Review
        );
        if agentic {
            let work_viewport = app
                .windows()
                .platform_window(self.window_id)
                .map(|window| window.size());
            let work_viewport_width = work_viewport
                .map(|size| size.x() - (WORKSPACE_PADDING * 2.0))
                .unwrap_or(1240.0)
                .max(1.0);
            let work_viewport_height = work_viewport
                .map(|size| size.y() - HEADER_BAR_HEIGHT - (WORKSPACE_PADDING * 2.0))
                .unwrap_or(760.0)
                .max(1.0);
            let active_work_status = self
                .workspace_state
                .active_work()
                .map(|work| work.status)
                .unwrap_or(WorkStatus::Draft);
            let active_work_title = self
                .workspace_state
                .active_work()
                .map(|work| work.title.clone());
            let legacy_account = crate::settings::AccountStore::handle(app);
            let (legacy_display_name, legacy_avatar_url) =
                app.read_model(&legacy_account, |store, _| {
                    store
                        .data
                        .as_ref()
                        .map(|d| (d.user.display_name.clone(), d.user.avatar_url.clone()))
                        .unwrap_or_default()
                });
            let mut shape_messages = self
                .workspace_state
                .events()
                .iter()
                .filter_map(|event| match &event.kind {
                    WorkspaceEventKind::UserMessagePosted { body } => {
                        Some(super::shape_workspace::ConversationMessage {
                            actor: crate::i18n::translate("teams.party.you", "You").to_string(),
                            time: chrono::DateTime::from_timestamp_millis(event.timestamp_unix_ms)
                                .map(|time| time.format("%-I:%M %p").to_string())
                                .unwrap_or_default(),
                            body: body.clone(),
                            principal: false,
                            display_name: legacy_display_name.clone(),
                            avatar_url: legacy_avatar_url.clone(),
                        })
                    }
                    WorkspaceEventKind::PrincipalMessagePosted { body } => {
                        Some(super::shape_workspace::ConversationMessage {
                            actor: crate::i18n::translate("workspace.render_editor.principal-agent", "Principal Agent").to_string(),
                            time: chrono::DateTime::from_timestamp_millis(event.timestamp_unix_ms)
                                .map(|time| time.format("%-I:%M %p").to_string())
                                .unwrap_or_default(),
                            body: body.clone(),
                            principal: true,
                            display_name: String::new(),
                            avatar_url: String::new(),
                        })
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let shape_proposal = self.workspace_state.latest_shaping_proposal().cloned();
            let shape_work_brief = self.workspace_state.latest_work_brief().cloned();
            let shape_records = self.workspace_state.shaping_records_projection();
            let shape_plan = self.workspace_state.latest_structured_plan().cloned();
            let shape_artifacts = self.workspace_state.artifacts();
            let (shape_model_routes, shape_model_picker_locked) = shape_model_route_catalog(app);
            let shape_proposed_roles =
                self.shaping_proposed_role_views(&shape_artifacts, shape_records.as_ref());
            let coordination_readiness = self.workspace_state.coordination_readiness();
            let coordination_ready = coordination_readiness.is_approvable()
                && matches!(
                    active_work_status,
                    WorkStatus::Planning | WorkStatus::ReadyToExecute
                );
            let coordination_summary = if active_work_title.is_none() {
                crate::i18n::translate("workspace.view_render.create-work-to-begin-coordination-review", "Create work to begin coordination review").to_string()
            } else if coordination_readiness.role_count == 0 {
                crate::i18n::translate("workspace.view_render.waiting-for-a-proposed-team", "Waiting for a proposed team").to_string()
            } else if !coordination_readiness.plan_present {
                crate::i18n::translate("workspace.view_render.waiting-for-a-structured-dependency-plan", "Waiting for a structured dependency plan").to_string()
            } else if coordination_readiness.issues.iter().any(|issue| {
                matches!(
                    issue,
                    dragent_workspace_model::CoordinationReadinessIssue::OpenDecisionsRemain(_)
                )
            }) {
                crate::i18n::translate("workspace.view_render.waiting-for-an-important-shaping-decision", "Waiting for an important shaping decision").to_string()
            } else if coordination_readiness.is_ready() {
                crate::i18n::translate_fmt(
                    "workspace.view_render.team-ready",
                    "Team ready · {approved}/{total} role contracts approved · no agents running",
                    &[("approved", &coordination_readiness.approved_role_count.to_string()), ("total", &coordination_readiness.role_count.to_string())],
                )
            } else if coordination_readiness.is_approvable() {
                crate::i18n::translate_fmt(
                    "workspace.view_render.plan-ready",
                    "Plan ready for approval · {approved}/{total} role contracts approved",
                    &[("approved", &coordination_readiness.approved_role_count.to_string()), ("total", &coordination_readiness.role_count.to_string())],
                )
            } else {
                crate::i18n::translate_fmt(
                    "workspace.view_render.team-review",
                    "Team review · {approved}/{total} role contracts approved",
                    &[("approved", &coordination_readiness.approved_role_count.to_string()), ("total", &coordination_readiness.role_count.to_string())],
                )
            };
            let local_workspace_actor_id =
                ActorRef::local_user(self.workspace_state.project().id, None).id;
            let mut shape_activity = self
                .workspace_state
                .events()
                .iter()
                .rev()
                .filter_map(|event| {
                    use super::shape_workspace::{ActivityItem, ActivityTone};
                    let time = chrono::DateTime::from_timestamp_millis(event.timestamp_unix_ms)
                        .map(|time| time.format("%-I:%M %p").to_string())
                        .unwrap_or_default();
                    let (actor, summary, kind, tone) = match &event.kind {
                        WorkspaceEventKind::WorkCreated { title } => (
                            crate::i18n::translate("workspace.view_render.actor-you", "You"),
                            crate::i18n::translate_fmt("workspace.view_render.created-work", "created {title}", &[("title", &format!("{title}"))]),
                            crate::i18n::translate("workspace.view_render.kind-work", "Work"),
                            ActivityTone::User,
                        ),
                        WorkspaceEventKind::WorkStatusChanged { status } => (
                            crate::i18n::translate("workspace.view_render.actor-workspace", "Workspace"),
                            crate::i18n::translate_fmt("workspace.view_render.moved-work", "moved work to {status}", &[("status", &format!("{status:?}"))]),
                            crate::i18n::translate("workspace.view_render.kind-lifecycle", "Lifecycle"),
                            ActivityTone::Work,
                        ),
                        WorkspaceEventKind::UserMessagePosted { .. } => (
                            crate::i18n::translate("workspace.view_render.actor-you", "You"),
                            crate::i18n::translate("workspace.view_render.added-context", "added shaping context").into(),
                            crate::i18n::translate("workspace.view_render.kind-message", "Message"),
                            ActivityTone::User,
                        ),
                        WorkspaceEventKind::PrincipalMessagePosted { .. } => (
                            crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent"),
                            crate::i18n::translate("workspace.view_render.responded-thread", "responded to the shaping thread").into(),
                            crate::i18n::translate("workspace.view_render.kind-message", "Message"),
                            ActivityTone::Principal,
                        ),
                        WorkspaceEventKind::ShapingProposalUpdated { .. } => (
                            crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent"),
                            crate::i18n::translate("workspace.view_render.updated-plan", "updated the proposed plan").into(),
                            crate::i18n::translate("teams.plan.title", &crate::i18n::translate("workspace.view_render.kind-plan", "Plan")).to_string(),
                            ActivityTone::Principal,
                        ),
                        WorkspaceEventKind::ShapingRecordsUpdated { records } => (
                            crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent"),
                            crate::i18n::translate_fmt(
                                "workspace.view_render.structured-records",
                                "structured {requirements} requirements, {decisions} decisions, and {criteria} criteria",
                                &[
                                    ("requirements", &records.requirements.len().to_string()),
                                    ("decisions", &records.decisions.len().to_string()),
                                    ("criteria", &records.acceptance_criteria.len().to_string()),
                                ],
                            ),
                            crate::i18n::translate("workspace.view_render.kind-work-brief", "Work brief"),
                            ActivityTone::Principal,
                        ),
                        WorkspaceEventKind::RoleDefinitionUpdated { role_definition } => (
                            crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent"),
                            crate::i18n::translate_fmt("workspace.view_render.proposed-role", "proposed the {name} role", &[("name", role_definition.name.as_str())]),
                            crate::i18n::translate("workspace.view_render.kind-role-draft", "Role draft"),
                            ActivityTone::Team,
                        ),
                        WorkspaceEventKind::ProposedTeamUpdated { proposed_team } => (
                            crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent"),
                            if proposed_team.roles.len() == 1 { crate::i18n::translate_fmt("workspace.view_render.assembled-roles-one", "assembled {count} draft role", &[("count", &proposed_team.roles.len().to_string())]) } else { crate::i18n::translate_fmt("workspace.view_render.assembled-roles-other", "assembled {count} draft roles", &[("count", &proposed_team.roles.len().to_string())]) },
                            crate::i18n::translate("workspace.view_render.kind-team-draft", "Team draft"),
                            ActivityTone::Team,
                        ),
                        WorkspaceEventKind::WorkContractUpdated { work_contract } => (
                            if work_contract.updated_by == local_workspace_actor_id {
                                crate::i18n::translate("workspace.view_render.actor-you", "You")
                            } else {
                                crate::i18n::translate("workspace.view_render.actor-principal", "Principal Agent")
                            },
                            crate::i18n::translate_fmt(
                                "workspace.view_render.updated-contract",
                                "updated a role contract to {status} (v{version})",
                                &[("status", &format!("{:?}", work_contract.status)), ("version", &work_contract.version.to_string())],
                            ),
                            crate::i18n::translate("workspace.view_render.kind-role-contract", "Role contract"),
                            ActivityTone::Team,
                        ),
                        WorkspaceEventKind::WorkBriefUpdated { .. }
                        | WorkspaceEventKind::RequirementUpdated { .. }
                        | WorkspaceEventKind::DecisionUpdated { .. }
                        | WorkspaceEventKind::AcceptanceCriterionUpdated { .. } => (
                            crate::i18n::translate("workspace.view_render.actor-you", "You"),
                            crate::i18n::translate("workspace.view_render.updated-record", "updated a shaping record").into(),
                            crate::i18n::translate("automations.row-menu.edit", "Edit").to_string(),
                            ActivityTone::User,
                        ),
                        _ => return None,
                    };
                    Some(ActivityItem {
                        time,
                        actor: actor.into(),
                        summary,
                        kind: kind.into(),
                        tone,
                    })
                })
                .take(6)
                .collect::<Vec<_>>();
            shape_activity.reverse();
            let workspace_checkpoints = self.workspace_execution_runtime.checkpoint_summaries();
            let review_evidence = self
                .workspace_state
                .evidence()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            let review_attention = self
                .workspace_state
                .attention_items()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            let completion_report = shape_plan.as_ref().and_then(|plan| {
                shape_records.as_ref().map(|records| {
                    dragent_workspace_model::build_completion_report(
                        plan,
                        &records.acceptance_criteria,
                        &review_evidence,
                        &review_attention,
                    )
                })
            });
            let (legacy_shape_models, legacy_shape_selected_label, legacy_shape_model_locked) =
                shape_composer_model_options(app);
            match active_layout {
                BuiltInLayout::Shape => Shrinkable::new(
                    1.0,
                    // Enter-to-send wraps INSIDE the Shrinkable: EventHandler does
                    // not forward FlexParentData, so wrapping outside would hide
                    // the flex factor and collapse layout (unbounded measure).
                    self.wrap_composer_enter_to_send(super::shape_workspace::render(
                        &theme,
                        ui,
                        work_viewport_width,
                        work_viewport_height,
                        self.shape_canvas_horizontal_scroll.clone(),
                        self.shape_canvas_vertical_scroll.clone(),
                        self.workspace_view_id,
                        header_mouse_state("approve_plan_and_coordinate"),
                        header_mouse_state("submit_shape_message"),
                        header_mouse_state("describe_shape_role"),
                        self.shape_composer_editor.clone(),
                        !self.shape_composer_text.trim().is_empty()
                            && !self.shape_principal_pending,
                        &shape_messages,
                        shape_proposal.as_ref(),
                        shape_work_brief.as_ref(),
                        shape_records.as_ref(),
                        &shape_artifacts,
                        shape_plan.as_ref(),
                        &shape_proposed_roles,
                        &shape_model_routes,
                        self.shape_model_picker_contract,
                        shape_model_picker_locked,
                        &shape_activity,
                        self.shape_selected_role,
                        self.shape_role_action_pending,
                        None,
                        self.shape_record_edit_target.as_ref(),
                        self.shape_record_editor.clone(),
                        !self.shape_record_edit_text.trim().is_empty(),
                        self.shape_record_edit_pending,
                        None,
                        coordination_ready,
                        self.shape_coordination_pending,
                        &coordination_summary,
                        None,
                        self.shape_principal_pending,
                        &[],
                        active_work_title.as_deref(),
                        active_work_status,
                        &self.shape_composer_attachments,
                        self.shape_composer_notice.as_deref(),
                        self.shape_voice_ui,
                        self.shape_voice_spin,
                        self.shape_model_menu_open,
                        &legacy_shape_models,
                        &legacy_shape_selected_label,
                        legacy_shape_model_locked,
                        header_mouse_state("shape_model_trigger"),
                        header_mouse_state,
                        self.shape_approved,
                        shape_proposal.is_some(),
                        header_mouse_state("approve_shape_message"),
                        self.shape_requirements_complete,
                        self.shape_remove_armed.as_ref(),
                    )),
                )
                .finish(),
                BuiltInLayout::Coordinate => Shrinkable::new(
                    1.0,
                    super::execution_workspace::render(
                        &theme,
                        ui,
                        work_viewport_width,
                        work_viewport_height,
                        self.coordinate_canvas_horizontal_scroll.clone(),
                        self.coordinate_canvas_vertical_scroll.clone(),
                        active_work_title.as_deref(),
                        active_work_status,
                        self.workspace_execution_runtime.active_count(),
                        shape_plan.as_ref(),
                        &shape_proposed_roles,
                        &self
                            .workspace_state
                            .execution_attempts()
                            .into_iter()
                            .cloned()
                            .collect::<Vec<_>>(),
                        &self
                            .workspace_state
                            .agent_messages()
                            .into_iter()
                            .map(|(message, routing)| (message.clone(), routing.clone()))
                            .collect::<Vec<_>>(),
                        &review_evidence,
                        &self
                            .workspace_state
                            .attention_items()
                            .into_iter()
                            .cloned()
                            .collect::<Vec<_>>(),
                        &workspace_checkpoints,
                        self.workspace_checkpoint_notice.as_deref(),
                        None,
                        self.workspace_view_id,
                        self.coordinate_activity_scroll.clone(),
                        self.coordinate_activity_dock_state.clone(),
                    ),
                )
                .finish(),
                BuiltInLayout::Review => Shrinkable::new(
                    1.0,
                    super::review_workspace::render(
                        &theme,
                        ui,
                        work_viewport_width,
                        work_viewport_height,
                        self.review_canvas_horizontal_scroll.clone(),
                        self.review_canvas_vertical_scroll.clone(),
                        active_work_title.as_deref(),
                        active_work_status,
                        completion_report.as_ref(),
                        &review_evidence,
                        self.workspace_view_id,
                    ),
                )
                .finish(),
                // The rail's edge turns into the header's bottom edge.
                _ => Shrinkable::new(
                    1.0,
                    super::chrome_frame::ChromeFrame::new(
                        panels_row.finish(),
                        super::app_rail::RAIL_WIDTH,
                        HEADER_BAR_HEIGHT,
                        self.theme.app_rail_edge(),
                        self.theme.app_rail_background(),
                    )
                    .finish(),
                )
                .finish(),
            }
        } else {
            // The rail's edge turns into the header's bottom edge.
            Shrinkable::new(
                1.0,
                super::chrome_frame::ChromeFrame::new(
                    panels_row.finish(),
                    super::app_rail::RAIL_WIDTH,
                    HEADER_BAR_HEIGHT,
                    self.theme.app_rail_edge(),
                    self.theme.app_rail_background(),
                )
                .finish(),
            )
            .finish()
        }
    }
}
