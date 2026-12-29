//! Overlay layers for workspace rendering.
//!
//! Responsible for: menu popovers, modals, sheets, presence overlays.
//! Each helper threads the root element through independent layers.
//! Blocks moved verbatim; same behavior.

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

use super::render_picker::{
    picker_mouse, render_add_project_menu, render_header_new_tab_menu, render_new_tab_picker,
};
use super::view::AddProjectMenu;
use super::view::WorkspaceView;

impl WorkspaceView {
    pub(crate) fn render_menu_overlays(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        header_mouse_state: impl Fn(&'static str) -> MouseStateHandle + Copy,
        root_inner: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let root: Box<dyn Element> = if self.new_tab_picker_open {
            let picker = if self.new_tab_picker_from_sidebar {
                render_new_tab_picker(
                    self.workspace_view_id,
                    &theme,
                    self.ui_font,
                    &self.new_tab_picker_mouse_states,
                )
            } else {
                render_header_new_tab_menu(
                    self.workspace_view_id,
                    &theme,
                    self.ui_font,
                    &self.new_tab_picker_mouse_states,
                    self.agentic_workspace_enabled,
                )
            };
            let picker = EventHandler::new(picker)
                .on_left_mouse_down(|_event_ctx, _app, _pos| DispatchEventResult::StopPropagation)
                .finish();
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(ColorU::new(0, 0, 0, 0))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseNewTabPicker,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = if self.new_tab_picker_from_sidebar {
                OffsetPositioning::offset_from_save_position_element(
                    "new_session_btn",
                    warpui::geometry::vector::vec2f(0.0, 2.0),
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                )
            } else {
                // Under the header + button.
                OffsetPositioning::offset_from_save_position_element(
                    super::header::NEW_TAB_BUTTON_POSITION,
                    warpui::geometry::vector::vec2f(0.0, 4.0),
                    PositionedElementOffsetBounds::WindowByPosition,
                    PositionedElementAnchor::BottomLeft,
                    ChildAnchor::TopLeft,
                )
            };
            let mut stack = Stack::new().with_child(root_inner);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(picker, offset))
        } else {
            root_inner
        };

        // The sidebar strip's add-tab menu, anchored under its `+` button —
        // same overlay mechanics as the new-tab picker above.
        let root: Box<dyn Element> = if self.sidebar_tab_menu_open {
            let menu = super::project_sidebar::render_sidebar_tab_menu(
                self.workspace_view_id,
                &theme,
                self.ui_font,
                &self.new_tab_picker_mouse_states,
                &self.sidebar_open_tabs,
            );
            let menu = EventHandler::new(menu)
                .on_left_mouse_down(|_event_ctx, _app, _pos| DispatchEventResult::StopPropagation)
                .finish();
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(ColorU::new(0, 0, 0, 0))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseSidebarTabMenu,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_save_position_element(
                super::project_sidebar::SIDEBAR_ADD_TAB_POSITION,
                warpui::geometry::vector::vec2f(0.0, 4.0),
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::BottomLeft,
                ChildAnchor::TopLeft,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(menu, offset))
        } else {
            root
        };

        // Add-project popover, anchored under the sidebar add button —
        // same overlay mechanics as the new-tab picker above.
        let root: Box<dyn Element> = match self.add_project_menu {
            AddProjectMenu::Closed => root,
            menu => {
                let content = match menu {
                    AddProjectMenu::Closed => Empty::new().finish(),
                    AddProjectMenu::Add => render_add_project_menu(
                        self.workspace_view_id,
                        &theme,
                        ui,
                        &self.new_tab_picker_mouse_states,
                    ),
                    AddProjectMenu::CloneForm => self.render_clone_url_form(&theme, ui),
                };
                let workspace_view_id = self.workspace_view_id;
                let is_clone = menu == AddProjectMenu::CloneForm;
                let content = EventHandler::new(content)
                    .on_keydown(move |event_ctx, _app, keystroke| {
                        if is_clone && matches!(keystroke.key.as_str(), "enter" | "escape") {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                if keystroke.key == "enter" {
                                    WorkspaceAction::SubmitAddProjectClone
                                } else {
                                    WorkspaceAction::CloseAddProjectMenu
                                },
                            );
                            return DispatchEventResult::StopPropagation;
                        }
                        DispatchEventResult::PropagateToParent
                    })
                    .on_left_mouse_down(|_event_ctx, _app, _pos| {
                        DispatchEventResult::StopPropagation
                    })
                    .finish();
                let workspace_view_id = self.workspace_view_id;
                let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                    .with_background_color(ColorU::new(
                        0,
                        0,
                        0,
                        if menu == AddProjectMenu::CloneForm {
                            140
                        } else {
                            0
                        },
                    ))
                    .finish();
                let scrim = EventHandler::new(scrim)
                    .on_left_mouse_down(move |event_ctx, _app, _pos| {
                        event_ctx.dispatch_typed_action_for(
                            workspace_view_id,
                            WorkspaceAction::CloseAddProjectMenu,
                        );
                        DispatchEventResult::StopPropagation
                    })
                    .finish();
                let offset = if menu == AddProjectMenu::CloneForm {
                    OffsetPositioning::offset_from_parent(
                        warpui::geometry::vector::vec2f(0.0, 0.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::Center,
                        ChildAnchor::Center,
                    )
                } else {
                    OffsetPositioning::offset_from_save_position_element(
                        "projects_add_btn",
                        warpui::geometry::vector::vec2f(0.0, 4.0),
                        PositionedElementOffsetBounds::WindowByPosition,
                        PositionedElementAnchor::BottomLeft,
                        ChildAnchor::TopLeft,
                    )
                };
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(scrim);
                Box::new(stack.with_positioned_overlay_child(content, offset))
            }
        };

        #[cfg(not(target_family = "wasm"))]
        let root: Box<dyn Element> = match self.agent_set_up.shown() {
            Some(screen) => Stack::new().with_child(root).with_child(screen).finish(),
            None => root,
        };

        // Add Project dialog (Local or a remote machine).
        let root: Box<dyn Element> = match self.render_add_project(theme, app) {
            Some(dialog) => Stack::new().with_child(root).with_child(dialog).finish(),
            None => root,
        };

        let root: Box<dyn Element> = if let Some(project) = self.project_context_menu_root.as_ref()
        {
            let pinned = self.left_panel_view.read(app, |panel, _| {
                panel.project_is_pinned(&project.to_string_lossy())
            });
            let dev_run = self.dev_runs.get(project);
            let hidden_groups = self.left_panel_view.read(app, |panel, _| {
                panel
                    .projects
                    .iter()
                    .find(|p| p.key == project.to_string_lossy().as_ref())
                    .map(|p| p.hidden_groups.clone())
                    .unwrap_or_default()
            });
            let machine = super::machine_sidebar::menu_machine(app, project);
            let menu = super::project_context::render_project_context_menu(
                self.workspace_view_id,
                theme,
                ui,
                project,
                &self.new_tab_picker_mouse_states,
                &hidden_groups,
                pinned,
                dev_run.is_some(),
                dev_run.and_then(|run| run.url.as_deref()),
                machine.as_ref(),
            );
            let menu = ConstrainedBox::new(menu).with_width(240.0).finish();
            let menu = EventHandler::new(menu)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let workspace_id = self.workspace_view_id;
            let scrim = EventHandler::new(
                Container::new(Align::new(Empty::new().finish()).finish()).finish(),
            )
            .on_left_mouse_down(move |event_ctx, _, _| {
                event_ctx.dispatch_typed_action_for(
                    workspace_id,
                    WorkspaceAction::CloseProjectContextMenu,
                );
                DispatchEventResult::StopPropagation
            })
            .finish();
            // Beside the project row, not under it: the menu's top-left
            // sits at the header's top-right, like a workspace's hover
            // card opens to the side.
            let offset = OffsetPositioning::offset_from_save_position_element(
                &format!("project_header_{}", project.display()),
                warpui::geometry::vector::vec2f(6.0, 0.0),
                PositionedElementOffsetBounds::WindowByPosition,
                PositionedElementAnchor::TopRight,
                ChildAnchor::TopLeft,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(menu, offset))
        } else {
            root
        };

        let root: Box<dyn Element> = if self.new_project_group_root.is_some() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(
                EventHandler::new(self.render_project_group_dialog(theme, ui))
                    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                    .finish(),
            );
            Box::new(stack)
        } else {
            root
        };
        let root: Box<dyn Element> = if self.project_rename_root.is_some() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(
                EventHandler::new(self.render_project_rename_dialog(theme, ui))
                    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                    .finish(),
            );
            Box::new(stack)
        } else {
            root
        };
        let root: Box<dyn Element> = if self.project_dev_root.is_some() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(
                EventHandler::new(self.render_project_dev_dialog(theme, ui))
                    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                    .finish(),
            );
            Box::new(stack)
        } else {
            root
        };
        // Setup-script review dialog: a click outside just closes it
        // (the sidebar card stays for a later decision).
        let root: Box<dyn Element> = if self.setup_review.is_some() {
            let workspace_view_id = self.workspace_view_id;
            let modal = self.render_setup_review_dialog(theme, ui);
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(140))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseSetupReview,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };
        let root: Box<dyn Element> = if self.importable_project_worktrees.is_some() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(
                EventHandler::new(self.render_project_import_dialog(theme, ui))
                    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                    .finish(),
            );
            Box::new(stack)
        } else {
            root
        };
        let root: Box<dyn Element> = if self.pending_project_removal.is_some() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(
                EventHandler::new(self.render_project_removal_dialog(theme, ui))
                    .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                    .finish(),
            );
            Box::new(stack)
        } else {
            root
        };

        // Centered create-project modal over a dimmed backdrop.
        let root: Box<dyn Element> = if self.create_project_open {
            let modal = self.render_create_project_modal(&theme, ui);
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(140))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseCreateProject,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        // Launch picker modal for rail agents: accounts (when there are
        // several), searchable models, effort slider, Chat/Terminal.
        let root: Box<dyn Element> = if let Some(picker) = self.agent_account_picker.clone() {
            let workspace_view_id = self.workspace_view_id;
            let modal = ConstrainedBox::new(
                Container::new(self.render_agent_launch_picker(app, theme, ui, &picker))
                    .with_background_color(theme.surface_1())
                    .with_border(Border::all(1.0).with_border_color(theme.outline()))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                    .finish(),
            )
            .with_width(392.0)
            .finish();
            let key_view = workspace_view_id;
            let modal = EventHandler::new(modal)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .on_keydown(move |ctx, _, key| {
                    let action = if key.key == "escape" {
                        Some(WorkspaceAction::CloseAgentAccountPicker)
                    } else if key.key == "enter" && (key.cmd || key.ctrl) {
                        Some(WorkspaceAction::AgentPickerLaunch { chat: true })
                    } else if key.key == "enter" {
                        Some(WorkspaceAction::AgentPickerLaunch { chat: false })
                    } else if (key.cmd || key.ctrl)
                        && key.key.len() == 1
                        && ('1'..='9').contains(&key.key.chars().next().unwrap_or('0'))
                    {
                        Some(WorkspaceAction::AgentPickerSelectModelIndex {
                            index: key.key.chars().next().unwrap_or('1') as usize - '1' as usize,
                        })
                    } else {
                        None
                    };
                    if let Some(action) = action {
                        ctx.dispatch_typed_action_for(key_view, action);
                        DispatchEventResult::StopPropagation
                    } else {
                        DispatchEventResult::PropagateToParent
                    }
                })
                .finish();
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(140))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseAgentAccountPicker,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        // Centered new-worktree modal over a dimmed backdrop.
        let root: Box<dyn Element> = if self.worktree_prompt_open {
            let modal = self.render_new_worktree_modal(&theme, ui);
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(140))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseNewWorktree,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        #[cfg(not(target_family = "wasm"))]
        let root: Box<dyn Element> = if let Some(review) = &self.review_setup {
            let modal = super::project_prompt::render_review_setup(
                self.workspace_view_id,
                &theme,
                ui,
                &self.new_tab_picker_mouse_states,
                review,
                &self.review_instructions_editor,
                self.prompt_agent,
                &crate::teams::models::display_label(
                    self.prompt_agent,
                    self.prompt_lead_model.as_deref(),
                    app,
                ),
                self.project_start_busy,
                self.project_start_error.as_deref(),
            );
            let id = self.workspace_view_id;
            let scrim = EventHandler::new(
                Container::new(Align::new(Empty::new().finish()).finish())
                    .with_background_color(theme.scrim(150))
                    .finish(),
            )
            .on_left_mouse_down(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(id, WorkspaceAction::CancelReviewSetup);
                DispatchEventResult::StopPropagation
            })
            .finish();
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            stack
                .with_positioned_overlay_child(
                    modal,
                    OffsetPositioning::offset_from_parent(
                        warpui::geometry::vector::vec2f(0.0, 0.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::Center,
                        ChildAnchor::Center,
                    ),
                )
                .finish()
        } else {
            root
        };

        // Prompt-screen dropdown menus (agent / device / worktree / branch).
        let root: Box<dyn Element> = if let Some(menu) = self.prompt_menu {
            // A remote project's agents are the ones on its machine.
            let machine = self.machine_agents(self.prompt_context_root().as_deref(), app);
            let (installed_agents, agent_checking) = match &machine {
                Some(machine) => (machine.agents(), !machine.checked),
                None => (
                    self.prompt_installed_agents.clone(),
                    self.prompt_agent_checking,
                ),
            };
            let (agent_accounts, _accounts_note) =
                self.picker_accounts(&self.prompt_agent.command_key(), &theme);
            let agent_definition = super::agent_definition::definition_by_id(
                &self.prompt_agent.command_key(),
                &self.cached_custom_agents,
                theme.is_dark,
            );
            let agent_favorites = crate::settings::AppSettings::global()
                .agent_model_favorites
                .clone();
            let agent_models = agent_definition
                .as_ref()
                .map(|def| {
                    super::agent_launch_picker::visible_picker_models(
                        app,
                        def,
                        &self.prompt_agent_search,
                        &agent_favorites,
                    )
                })
                .unwrap_or_default();
            let selected_prompt_model = self.prompt_model_in_use();
            let prompt_effort_stops = self.prompt_effort_levels();
            // The project the screen is working on (switched from the
            // Project menu or picked from a project's +), not merely the
            // last one opened: the check mark and the per-project menus
            // (Open in, Other repositories) follow it.
            let menu_project_root = self.selected_project_root();
            let workspace_repos = self.workspace_repos();
            let card = super::project_prompt::render_prompt_menu(
                self.workspace_view_id,
                &theme,
                ui,
                &self.new_tab_picker_mouse_states,
                &self.prompt_menu_scroll,
                &self.prompt_menu_strip_scroll,
                menu,
                self.prompt_agent,
                (
                    self.prompt_team,
                    &self.prompt_team_agents,
                    self.prompt_team_cost,
                ),
                &crate::teams::models::choices(self.prompt_agent, app),
                self.prompt_lead_model.as_deref(),
                Some(crate::teams::models::prompt_panel(
                    self.prompt_agent,
                    &installed_agents,
                    app,
                    self.prompt_model_tab,
                )),
                &installed_agents,
                agent_checking,
                &menu_project_root
                    .as_ref()
                    .and_then(|root| crate::remote_fs::machine_name(root))
                    .unwrap_or_else(super::project_prompt::device_label),
                self.prompt_device_remote_open,
                &{
                    let store = <crate::settings::machines_store::MachinesStore as warpui::SingletonEntity>::handle(app);
                    let mut machines: Vec<(String, String)> = store
                        .as_ref(app)
                        .registry
                        .machines
                        .iter()
                        .map(|m| (m.id.clone(), m.name()))
                        .collect();
                    machines.sort_by_key(|(_, name)| name.to_lowercase());
                    machines
                },
                &self.project_start_recent_projects,
                menu_project_root.as_ref(),
                self.prompt_selected_worktree.as_ref(),
                &self.prompt_branches,
                &self.prompt_busy_branches,
                self.prompt_branch.as_deref(),
                &self.prompt_branch_search_editor,
                &self.prompt_branch_search,
                &self.prompt_agent_search_editor,
                &self.prompt_agent_search,
                &self.prompt_link_search_editor,
                &self.prompt_links,
                &self.prompt_link_results,
                self.prompt_link_loading,
                self.prompt_link_error.as_deref(),
                self.prompt_link_query.trim().is_empty(),
                &super::project_links::LinkKind::items()
                    .filter(|kind| crate::integrations::is_connected(kind.provider()))
                    .collect::<Vec<_>>(),
                &agent_accounts,
                &self.prompt_agent_account,
                &agent_models,
                selected_prompt_model.as_deref(),
                self.prompt_effort_in_use().as_deref(),
                &prompt_effort_stops,
                self.prompt_has_no_effort(),
                // Another machine's agents may well be signed in there.
                &if machine.is_none() { crate::agent_offer::all_out() } else { Default::default() },
                self.prompt_access,
                self.prompt_mode_chat,
                Some(&self.creation_commit_editor),
                super::project_prompt::CreationReposMenu {
                    expanded: self.creation_expanded_repository.as_deref(),
                    statuses: &self.creation_repo_status,
                    pinned: &self.creation_pinned_repositories,
                    notice: self.prompt_notice.as_deref(),
                    member_bases: &self.creation_member_bases,
                    member_branches: self.creation_member_branches.as_ref(),
                    workspace_repos: &workspace_repos,
                    batch_excluded: &self.batch_excluded,
                    batch_busy: self.batch_busy,
                },
            );
            let workspace_view_id = self.workspace_view_id;
            let card = warpui_core::elements::Dismiss::new(card)
                .on_dismiss(move |event_ctx, _app| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::ClosePromptMenus,
                    );
                })
                .prevent_interaction_with_other_elements()
                .finish();
            // A menu opened from the Environment card anchors to that
            // card's row; the same menu opened from the input anchors to
            // its chip. The menu's content and the selection it writes
            // are shared either way.
            // The running workspace's Environment card saves its rows under
            // `wenv_*`; the creation card under `env_*`.
            let workspace = !self.project_start_visible;
            let anchor = match (self.prompt_menu_from_environment, menu) {
                (true, super::action::PromptMenu::Device) => {
                    if workspace {
                        "wenv_device"
                    } else {
                        "env_device"
                    }
                }
                (true, super::action::PromptMenu::Branch) => {
                    if workspace {
                        "wenv_branch"
                    } else {
                        "env_branch"
                    }
                }
                (_, super::action::PromptMenu::CreationRepositoryGit) if workspace => {
                    super::project_prompt::WORKSPACE_REPO_ANCHOR
                }
                _ => match menu {
                    super::action::PromptMenu::Agent => "prompt_agent_chip",
                    super::action::PromptMenu::Access => "prompt_access_chip",
                    super::action::PromptMenu::Team => "prompt_team_chip",
                    super::action::PromptMenu::LeadModel => "prompt_lead_model",
                    super::action::PromptMenu::Device => "prompt_device",
                    super::action::PromptMenu::Project => "prompt_project",
                    super::action::PromptMenu::Worktree => "prompt_worktree",
                    super::action::PromptMenu::Branch => "prompt_branch",
                    super::action::PromptMenu::CreationOpenIn => {
                        if workspace {
                            "wenv_open_in"
                        } else {
                            "env_open_in"
                        }
                    }
                    super::action::PromptMenu::CreationGitActions => {
                        if workspace {
                            "wenv_git_actions"
                        } else {
                            "env_git_actions"
                        }
                    }
                    super::action::PromptMenu::CreationOtherRepositories => {
                        "env_other_repositories"
                    }
                    super::action::PromptMenu::CreationRepositoryGit => {
                        super::project_prompt::CREATION_REPO_ANCHOR
                    }
                    super::action::PromptMenu::CreationMemberBase => "env_member_base",
                    super::action::PromptMenu::WorkspaceRepositoriesBatch => {
                        "wenv_repositories_batch"
                    }
                    super::action::PromptMenu::Add | super::action::PromptMenu::Links(_) => {
                        "prompt_add"
                    }
                },
            };
            let offset = OffsetPositioning::offset_from_save_position_element(
                anchor,
                warpui::geometry::vector::vec2f(
                    0.0,
                    if matches!(
                        menu,
                        super::action::PromptMenu::LeadModel
                            | super::action::PromptMenu::Agent
                            | super::action::PromptMenu::Team
                            | super::action::PromptMenu::Access
                    ) {
                        -6.0
                    } else {
                        6.0
                    },
                ),
                PositionedElementOffsetBounds::WindowByPosition,
                if menu == super::action::PromptMenu::LeadModel {
                    PositionedElementAnchor::TopRight
                } else if matches!(
                    menu,
                    super::action::PromptMenu::Agent
                        | super::action::PromptMenu::Team
                        | super::action::PromptMenu::Access
                ) {
                    // Footer chips sit near the bottom: open upward.
                    PositionedElementAnchor::TopLeft
                } else {
                    PositionedElementAnchor::BottomLeft
                },
                if menu == super::action::PromptMenu::LeadModel {
                    ChildAnchor::BottomRight
                } else if matches!(
                    menu,
                    super::action::PromptMenu::Agent
                        | super::action::PromptMenu::Team
                        | super::action::PromptMenu::Access
                ) {
                    ChildAnchor::BottomLeft
                } else {
                    ChildAnchor::TopLeft
                },
            );
            Box::new(
                Stack::new()
                    .with_child(root)
                    .with_positioned_overlay_child(card, offset),
            )
        } else {
            root
        };

        // Publish repository: a centered wizard over a dimmed backdrop,
        // above the creation overlay and its menus.
        let root: Box<dyn Element> = if let Some(dialog) = &self.creation_publish {
            let repository = self.publish_repository_editor.as_ref(app).get_text();
            let modal = super::publish_dialog::render(
                self.workspace_view_id,
                &theme,
                ui,
                &self.new_tab_picker_mouse_states,
                dialog,
                repository.trim(),
                &self.publish_repository_editor,
                &self.publish_remote_editor,
            );
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.modal_scrim())
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::PublishRepository(super::action::PublishAction::Close),
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        // The terminal over the page: a command of a page or a sign-in, or an
        // install that asks something or that the person wants to see.
        // (heading, subject, description, checking, retry with sudo)
        let install: Option<(String, String, String, bool, bool)> = if let Some((
            title,
            description,
        )) = &self.page_command
        {
            Some((
                title.clone(),
                String::new(),
                description.clone(),
                false,
                false,
            ))
        } else if let Some(install) = self.installs.shown() {
            Some(install.over_the_page())
        } else if let Some(agent) = self.prompt_install_agent {
            let label = agent.label().to_string();
            Some((
                crate::i18n::translate_fmt("workspace.render_overlays.install-label", "Install {label}", &[("label", label.as_str())]),
                label,
                crate::i18n::translate("workspace.render_overlays.agent-install", "Dragent runs the agent's official installer in this embedded terminal. You can watch its output here."),
                self.prompt_agent_checking,
                false,
            ))
        } else {
            self.custom_install_agent.as_ref().map(|custom| {
                let label = custom.name.clone();
                (
                    crate::i18n::translate_fmt("workspace.render_overlays.install-label", "Install {label}", &[("label", label.as_str())]),
                    label,
                    crate::i18n::translate("workspace.render_overlays.agent-install", "Dragent runs the agent's official installer in this embedded terminal. You can watch its output here."),
                    self.prompt_agent_checking,
                    false,
                )
            })
        };
        let root: Box<dyn Element> = if let Some(sign_in) = &self.provider_sign_in {
            // A provider-account sign-in: the guided dialog over the same
            // pop-up terminal. It stays until done or cancelled.
            let modal = super::provider_sign_in::render(super::provider_sign_in::SignInProps {
                view_id: self.workspace_view_id,
                theme: &theme,
                ui,
                states: &self.new_tab_picker_mouse_states,
                sign_in,
                terminal: self
                    .prompt_install_terminal
                    .as_ref()
                    .map(|terminal| ChildView::new(terminal).finish()),
                code: Some(super::provider_sign_in::code_field(&theme, &sign_in.code)),
            });
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.modal_scrim())
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else if let Some((heading, subject, description, checking, retry)) = install {
            let modal = super::project_prompt::render_embedded_terminal_modal(
                self.workspace_view_id,
                &theme,
                ui,
                &self.new_tab_picker_mouse_states,
                &heading,
                &subject,
                &description,
                self.prompt_install_terminal
                    .as_ref()
                    .map(|terminal| ChildView::new(terminal).finish()),
                checking,
                self.installs.shown().and_then(|one| one.why()).or(self.prompt_install_error.as_deref()),
                retry,
                self.installs.shown().is_some_and(|one| !one.state.busy()),
                self.installs.shown().filter(|one| one.state.busy()).map(|one| one.id),
                self.account_sign_in,
            );
            let workspace_view_id = self.workspace_view_id;
            // A sign-in stays until it's done or cancelled: a stray click
            // beside it must not throw it away.
            let held = self.account_sign_in.is_some();
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(150))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    if !held {
                        event_ctx.dispatch_typed_action_for(
                            workspace_view_id,
                            WorkspaceAction::ClosePromptAgentInstall,
                        );
                    }
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        // Git-init confirm: the picked folder is not a checkout yet.
        let root: Box<dyn Element> = if let Some(pending) = self.pending_git_init_root.clone() {
            let modal = self.render_git_init_modal(&theme, ui, &pending);
            let workspace_view_id = self.workspace_view_id;
            let scrim = Container::new(Align::new(Empty::new().finish()).finish())
                .with_background_color(theme.scrim(140))
                .finish();
            let scrim = EventHandler::new(scrim)
                .on_left_mouse_down(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::DismissGitInit,
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let offset = OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(0.0, 0.0),
                ParentOffsetBounds::WindowByPosition,
                ParentAnchor::Center,
                ChildAnchor::Center,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(scrim);
            Box::new(stack.with_positioned_overlay_child(modal, offset))
        } else {
            root
        };

        // The "..." tab context menu is owned by LeftPanelView, but rendered
        // here (WorkspaceView's own top-level window Stack) rather than
        // nested inside LeftPanelView's render tree — the sidebar is its own
        // bounded child view, and a positioned overlay anchored there ended
        // up clipped/blended incorrectly (looked partially transparent).
        let root: Box<dyn Element> = {
            let lp_ref = self.left_panel_view.as_ref(app);
            match lp_ref
                .sidebar_menu_tab_id
                .and_then(|id| lp_ref.tabs.iter().find(|t| t.id == id))
            {
                Some(tab) => {
                    let panel_width = lp_ref
                        .panel_state
                        .lock()
                        .ok()
                        .map(|s| s.size())
                        .unwrap_or(260.0);
                    let chat_menu = self.tabs.iter().find(|pane_tab| pane_tab.id == tab.id).and_then(|pane_tab| {
                        let super::pane::WorkspacePane::Chat(handle) = &pane_tab.pane else { return None };
                        handle.read(app, |chat, _| {
                            chat.chat_id().map(|id| (id, chat.snoozed_until().is_some()))
                        })
                    });
                    let (menu, scrim, offset) = left_panel::render_tab_menu_overlay(
                        lp_ref.ui_font,
                        &lp_ref.theme,
                        self.workspace_view_id,
                        tab,
                        lp_ref
                            .projects
                            .iter()
                            .find(|project| {
                                Some(project.key.as_str()) == tab.project_key.as_deref()
                            })
                            .map(|project| project.groups.as_slice())
                            .unwrap_or(&[]),
                        lp_ref.workspace_is_pinned(&tab.cwd),
                        &lp_ref.sidebar_mouse_states,
                        panel_width,
                        chat_menu,
                    );
                    let mut stack = Stack::new().with_child(root);
                    stack.add_overlay_child(scrim);
                    Box::new(stack.with_positioned_overlay_child(menu, offset))
                }
                None => root,
            }
        };

        // The Projects header's sort menu, owned by LeftPanelView and
        // rendered here for the same reason as the tab menu.
        let root: Box<dyn Element> = {
            let lp_ref = self.left_panel_view.as_ref(app);
            if lp_ref.sort_menu_open {
                let machine_rows = super::machine_sidebar::sort_menu_machine_rows(
                    app,
                    lp_ref.ui_font,
                    &lp_ref.theme,
                    self.left_panel_view.id(),
                    &lp_ref.projects,
                    &lp_ref.machine_filter,
                    &lp_ref.sidebar_mouse_states,
                );
                let (menu, scrim, offset) = super::panel_nav::render_sort_menu_overlay(
                    lp_ref.ui_font,
                    &lp_ref.theme,
                    self.left_panel_view.id(),
                    lp_ref.project_sort,
                    lp_ref.sidebar_sort,
                    lp_ref.working_on_top,
                    machine_rows,
                    &lp_ref.sidebar_mouse_states,
                );
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(scrim);
                Box::new(stack.with_positioned_overlay_child(menu, offset))
            } else {
                root
            }
        };

        // The Chats section's menus, owned by LeftPanelView like the others.
        let root: Box<dyn Element> = match super::chat_list::menu_overlay(
            self.left_panel_view.as_ref(app),
            self.left_panel_view.id(),
        ) {
            Some((menu, scrim, offset)) => {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(scrim);
                Box::new(stack.with_positioned_overlay_child(menu, offset))
            }
            None => root,
        };

        // The subgroup (folder) right-click menu, owned by LeftPanelView
        // state but rendered here like the tab menu (owning the window
        // Stack), anchored under the folder heading.
        let root: Box<dyn Element> = {
            let lp_ref = self.left_panel_view.as_ref(app);
            match lp_ref.sidebar_group_menu.clone() {
                Some((root_key, group_name)) => {
                    let current_color = lp_ref
                        .projects
                        .iter()
                        .find(|p| p.key == root_key)
                        .and_then(|p| p.group_colors.get(&group_name))
                        .map(String::as_str)
                        .map(str::to_string);
                    let (menu, scrim, offset) =
                        super::panel_nav::render_workspace_group_menu_overlay(
                            lp_ref.ui_font,
                            &lp_ref.theme,
                            self.workspace_view_id,
                            &root_key,
                            &group_name,
                            lp_ref.group_color_submenu_open,
                            current_color.as_deref(),
                            &lp_ref.sidebar_mouse_states,
                        );
                    let mut stack = Stack::new().with_child(root);
                    stack.add_overlay_child(scrim);
                    Box::new(stack.with_positioned_overlay_child(menu, offset))
                }
                None => root,
            }
        };

        // Content-header ⋮ share popover, anchored under the button via SavePosition.
        // Split panes anchor to their own ⋮ button; the main header uses the
        // active tab. Either way the menu acts on the owning tab.
        let share_menu_tab_id = self
            .split_share_menu_tab_id
            .or_else(|| self.content_header_menu_open.then_some(self.active_tab_id));
        let root = if let Some(menu_tab_id) = share_menu_tab_id {
            match self
                .tabs
                .iter()
                .find(|t| t.id == menu_tab_id)
                .filter(|t| !t.pane.is_settings() && !t.pane.is_browser() && !t.pane.is_chat())
            {
                Some(tab) => {
                    let sharing = {
                        let sm = SessionManager::handle(app);
                        let shared =
                            sm.read(app, |m, _| if m.is_host() { m.shared_pane() } else { None });
                        shared == Some(tab.pane.pane_uuid(app))
                    };
                    let anchor_tag = if Some(tab.id) == self.split_share_menu_tab_id {
                        split_tab_header::split_share_menu_tag(tab.id)
                    } else {
                        content_header::SHARE_MENU_TAG.to_string()
                    };
                    let (menu, catcher, offset) = content_header::share_menu_overlay(
                        sharing,
                        tab.id,
                        &theme,
                        ui,
                        self.workspace_view_id,
                        &self.header_mouse_states,
                        &anchor_tag,
                    );
                    let mut stack = Stack::new().with_child(root);
                    stack.add_overlay_child(catcher);
                    Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
                }
                None => root,
            }
        } else {
            root
        };

        // Workspace layout menu, anchored under the stable header switcher.
        let root = if self.layout_menu_open {
            let (menu, catcher, offset) = header::layout_menu_overlay(
                self.active_builtin_layout(),
                &theme,
                ui,
                self.workspace_view_id,
                header_mouse_state,
                self.agentic_workspace_enabled,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // The agent strip's + menu (agents to install), beside the +. Only
        // while the Environment summary, and so the +, is on screen.
        let strip_visible = self.agent_rail_expanded
            && !self.full_window_screen()
            && self.right_panel_visible
            && !self.project_start_visible
            && self.environment_page == super::environment_panel::EnvironmentPage::Home;
        let root = if strip_visible {
            let (menu, catcher, offset) = self.render_agent_install_menu(app, theme);
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Navbar attention bell, anchored under the bell. Lists open
        // requests across all work items, then unread automation results;
        // selecting a request shows its detail card with the same actions as
        // the Coordinate rail, and routing lands on the request's work item
        // and screen.
        let root = if self.attention_bell_open {
            let entries = self.open_attention_entries();
            let selected = self.attention_popover_item;
            #[cfg(not(target_family = "wasm"))]
            let automations = self.automation_notices(app);
            #[cfg(target_family = "wasm")]
            let automations = Vec::new();
            let (menu, catcher, offset) = header::attention_menu_overlay(
                &entries,
                &automations,
                selected,
                &self.attention_response_editor,
                &self.attention_response_text.clone(),
                &theme,
                ui,
                self.workspace_view_id,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Past sessions: a centred list over the whole window.
        #[cfg(not(target_family = "wasm"))]
        let root = if self.past_sessions_open {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(super::past_sessions::past_sessions_overlay(
                super::past_sessions::PastSessionsProps {
                    sessions: &self.past_sessions,
                    loading: self.past_sessions_loading,
                    theme: &theme,
                    ui,
                    view_id: self.workspace_view_id,
                    states: &self.header_mouse_states,
                    scroll: &self.past_sessions_scroll,
                    search_editor: &self.past_sessions_search_editor,
                    search: &self.past_sessions_search,
                    confirm: self.past_sessions_confirm,
                    snoozing: self.past_sessions_snoozing,
                    busy: self.past_sessions_busy.as_deref(),
                    note: self.past_sessions_note.as_deref(),
                    reclaimable: &self.past_sessions_reclaimable,
                },
            ));
            stack.finish()
        } else {
            root
        };

        // The search window (header magnifier, ⌘K) over everything here.
        let root = if let Some(state) = self.search_palette.as_ref() {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(super::search_palette_view::search_palette_overlay(
                super::search_palette_view::SearchPaletteProps {
                    state,
                    editor: &self.search_palette_editor,
                    theme: &theme,
                    ui,
                    view_id: self.workspace_view_id,
                    window: app
                        .windows()
                        .platform_window(self.window_id)
                        .map(|window| window.size()),
                },
            ));
            stack.finish()
        } else {
            root
        };

        // Usage popover, beside the rail's Usage button.
        #[cfg(not(target_family = "wasm"))]
        let root = if self.usage_menu_open {
            let agents = super::header_usage::popover_agents(
                &self.prompt_installed_agents,
                &self.agent_usage,
            );
            let rings = super::usage_ring::usage_rings_memo(
                self.workspace_view_id,
                &self.agent_usage,
                &self.prompt_installed_agents,
                super::rail_usage_card::now(),
            );
            let (menu, catcher, offset) = super::header_usage::usage_menu_overlay(
                false,
                Some(super::app_rail::RAIL_USAGE_TAG),
                &agents,
                self.usage_menu_agent,
                &self.agent_usage,
                &rings,
                self.agent_usage_loading,
                &theme,
                ui,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
                &self.usage_tabs_scroll,
                &self.usage_accounts_scroll,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // A rail usage ring's card, beside the ring while it or the card is
        // hovered (no click-catcher: leaving closes it).
        #[cfg(not(target_family = "wasm"))]
        let root = match self.rail_usage_card_tag() {
            Some(tag) => {
                let now = super::rail_usage_card::now();
                let rings = super::usage_ring::usage_rings_memo(
                    self.workspace_view_id,
                    &self.agent_usage,
                    &self.prompt_installed_agents,
                    now,
                );
                match rings.rail.iter().find(|ring| ring.tag() == tag) {
                    Some(ring) => {
                        let (card, offset) = super::rail_usage_card::usage_card_overlay(
                            super::rail_usage_card::CardProps {
                                theme: &theme,
                                ui,
                                view_id: self.workspace_view_id,
                                states: &self.new_tab_picker_mouse_states,
                                ring,
                                recent: self
                                    .rail_token_recent
                                    .get(ring.agent.command_key())
                                    .copied(),
                                details_open: self.rail_usage_details,
                                now,
                            },
                        );
                        Box::new(
                            Stack::new()
                                .with_child(root)
                                .with_positioned_overlay_child(card, offset),
                        ) as Box<dyn Element>
                    }
                    None => root,
                }
            }
            None => root,
        };

        // Disk space panel, above its status bar drive.
        #[cfg(not(target_family = "wasm"))]
        self.render_header_menu_overlays(app, theme, ui, root)
    }
}
