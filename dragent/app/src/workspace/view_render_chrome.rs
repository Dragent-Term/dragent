//! Start-screen, status-tray, ports-sheet overlay, and root-event
//! rendering extracted verbatim from `view_render` (same type, same
//! behavior, organized by responsibility).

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
    pub(crate) fn render_start_screen_if_visible(
        &self,
        app: &AppContext,
        terminal: Box<dyn Element>,
        theme: &Theme,
        ui: FamilyId,
        settings_active: bool,
    ) -> Box<dyn Element> {
        let start_width = app
            .windows()
            .platform_window(self.window_id)
            .map(|window| {
                let sidebars = self
                    .left_panel_visible
                    .then(|| self.left_panel_state.lock().ok().map(|state| state.size()))
                    .flatten()
                    .unwrap_or(0.0)
                    + (self.right_panel_visible && !self.project_start_visible)
                        .then(|| self.right_panel_state.lock().ok().map(|state| state.size()))
                        .flatten()
                        .unwrap_or(0.0);
                (window.size().x() - sidebars - 48.0).max(320.0)
            })
            .unwrap_or(680.0);
        let selected_project = self.selected_project_root();
        let start_machines = super::project_start::start_machines(app);
        if self.project_start_visible && !settings_active {
            // Both start screens (Start with a project, New Workspace) sit
            // on the slow theme glow.
            let screen = if let Some(root) = selected_project
                .as_ref()
                .filter(|root| super::canonical_memo::is_dir(root))
            {
                if self.project_start_mode.is_some() {
                    // Clone/SSH forms keep the classic start surface so their
                    // inputs stay visible while a project is selected.
                    super::project_start::render(super::project_start::ProjectStartProps {
                        workspace_view_id: self.workspace_view_id,
                        theme: &theme,
                        ui_font: ui,
                        editor: &self.project_start_editor,
                        mode: self.project_start_mode,
                        has_input: !self.project_start_text.trim().is_empty(),
                        busy: self.project_start_busy,
                        error: None,
                        active_project: Some(root),
                        recent_projects: &self.project_start_recent_projects,
                        recent_ssh_hosts: &self.project_start_recent_ssh_hosts,
                        ssh_config_hosts: &self.project_start_ssh_config_hosts,
                        machines: &start_machines,
                        available_width: start_width,
                        mouse_states: &self.new_tab_picker_mouse_states,
                    })
                } else {
                    let project_root = super::project_naming::worktree_main_checkout(root)
                        .unwrap_or_else(|| root.clone());
                    let project_name = project_root
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or(&crate::i18n::translate("reviews.dialog.project", "Project"))
                        .to_string();
                    let worktree_name = if self.prompt_selected_worktree.is_some()
                        || !self.prompt_worktree_available()
                    {
                        "Local".to_string()
                    } else {
                        "Worktree".to_string()
                    };
                    let repository_label = super::project_icons::repository_label(root);
                    let repository_url = super::project_icons::repository_url(root);
                    super::project_prompt::render(super::project_prompt::ProjectPromptProps {
                        workspace_view_id: self.workspace_view_id,
                        theme: &theme,
                        ui_font: ui,
                        mono_font: self.mono_font,
                        editor: &self.prompt_editor,
                        project_root: root,
                        project_name,
                        agent: self.prompt_agent,
                        environment_open: self.prompt_environment_open,
                        local_servers: super::local_servers::rows_here(),
                        servers_collapsed: self.servers_ui.collapsed,
                        servers_scroll: &self.creation_servers_scroll,
                        repository_label,
                        repository_url,
                        commit_editor: &self.creation_commit_editor,
                        // Diffed against the SELECTED start branch, so the
                        // counts change when the branch does.
                        changes: self.creation_changes,
                        changes_base: self
                            .worktree_start_branch
                            .clone()
                            .or_else(|| self.prompt_branch.clone()),
                        ahead_behind: self.creation_changes_ahead_behind,
                        expanded_repository: self.creation_expanded_repository.as_deref(),
                        pinned_repositories: &self.creation_pinned_repositories,
                        repo_status: &self.creation_repo_status,
                        repo_busy: self
                            .creation_repo_busy
                            .as_ref()
                            .map(|(key, op)| (key.as_str(), *op)),
                        repos_show_all: self.creation_repos_show_all,
                        member_bases: &self.creation_member_bases,
                        team_on: self.prompt_team,
                        lead_model: Some(crate::teams::models::display_label(
                            self.prompt_agent,
                            self.prompt_lead_model
                                .as_deref()
                                .or(self.prompt_model.as_deref()),
                            app,
                        )),
                        prompt_effort: self.prompt_effort_in_use(),
                        access: self.prompt_access,
                        team_agents: self.prompt_team_agents.clone(),
                        prompt_empty: self.prompt_text.trim().is_empty()
                            && self.prompt_attachments.is_empty()
                            && self.prompt_links.is_empty(),
                        busy: self.project_start_busy,
                        attachment_names: self
                            .prompt_attachments
                            .iter()
                            .map(|file| file.name().to_string())
                            .collect(),
                        attachment_images: self
                            .prompt_attachments
                            .iter()
                            .map(|file| file.image_path().map(std::path::Path::to_path_buf))
                            .collect(),
                        linked_items: self.prompt_links.clone(),
                        task: self
                            .prompt_task
                            .as_ref()
                            .map(|task| (task.key.clone(), task.title.clone())),
                        attachment_scroll: &self.prompt_attachment_scroll,
                        voice_ui: self.prompt_voice_ui,
                        voice_spin: self.prompt_voice_spin,
                        notice: self.prompt_notice.as_deref(),
                        current_branch: self.prompt_branch.clone(),
                        worktree_name,
                        device_label: crate::remote_fs::machine_name(root)
                            .unwrap_or_else(super::project_prompt::device_label),
                        machine: crate::remote_fs::resolve(root).map(|remote| {
                            use warpui::SingletonEntity;
                            let store = crate::settings::machines_store::MachinesStore::handle(app);
                            let store = store.as_ref(app);
                            super::project_prompt::PromptMachine {
                                name: store
                                    .machine(&remote.machine_id)
                                    .map(|m| m.name())
                                    .unwrap_or_else(|| crate::i18n::translate("workspace.view_render.this-machine", "This machine").into()),
                                status: store.status(&remote.machine_id),
                                error: store
                                    .connection(&remote.machine_id)
                                    .and_then(|c| c.error.clone()),
                                runtime_down: store.connection(&remote.machine_id).is_some_and(
                                    |c| {
                                        use crate::settings::machines_store::{
                                            RuntimeState, SshState,
                                        };
                                        c.ssh == SshState::Connected
                                            && matches!(
                                                c.runtime,
                                                RuntimeState::Stopped | RuntimeState::Failed
                                            )
                                    },
                                ),
                                id: remote.machine_id,
                            }
                        }),
                        error: None,
                        available_width: start_width,
                        mouse_states: &self.new_tab_picker_mouse_states,
                    })
                }
            } else {
                super::project_start::render(super::project_start::ProjectStartProps {
                    workspace_view_id: self.workspace_view_id,
                    theme: &theme,
                    ui_font: ui,
                    editor: &self.project_start_editor,
                    mode: self.project_start_mode,
                    has_input: !self.project_start_text.trim().is_empty(),
                    busy: self.project_start_busy,
                    error: None,
                    active_project: None,
                    recent_projects: &self.project_start_recent_projects,
                    recent_ssh_hosts: &self.project_start_recent_ssh_hosts,
                    ssh_config_hosts: &self.project_start_ssh_config_hosts,
                    machines: &start_machines,
                    available_width: start_width,
                    mouse_states: &self.new_tab_picker_mouse_states,
                })
            };
            super::ambient_background::AmbientBackground::new(screen, &theme).finish()
        } else {
            terminal
        }
    }

    pub(crate) fn render_status_tray(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        active_layout: BuiltInLayout,
    ) -> Box<dyn Element> {
        let sm = SessionManager::handle(app);
        // Feed the sidebar's source-control panel from the active
        // session's git model (single source of truth: the bottom-bar
        // chips, this snapshot, and the panel all read the same state).
        // A multi-repo workspace's chosen member repository wins over
        // the terminal's folder (see `sync_folder_git_model`).
        let member = self.member_panel();
        let member_changes = member.is_some();
        let (terminal_view_id, git_model, git_cwd) = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .filter(|_| !member_changes)
            .and_then(|tab| self.git_terminal_for(tab))
            .and_then(|(owner_id, handle)| {
                let owner = self.tabs.iter().find(|tab| tab.id == owner_id)?;
                Some((handle, owner.project_root.clone()?))
            })
            .map(|(handle, project_root)| {
                let status_model = handle.read(app, |view, _| view.git_repo_status());
                let root =
                    super::project_sidebar::find_git_root(&project_root).unwrap_or(project_root);
                (Some(handle.id()), Some(status_model), Some(root))
            })
            .unwrap_or_else(|| {
                // Folder-only state (no terminal): fall back to the
                // workspace-owned status model so the bottom rail and
                // Source Control stay populated for the selected folder.
                if let Some((model, root)) = member {
                    return (None, model, Some(root));
                }
                match (self.folder_git_model.clone(), self.folder_git_root.clone()) {
                    (Some(model), Some(root)) => (None, Some(model), Some(root)),
                    _ => (None, None, None),
                }
            });
        // No live git model anywhere: keep the folder path so the bottom
        // rail and Source Control still point at the user's actual folder
        // instead of going blank/root.
        let git_cwd = git_cwd.or_else(|| {
            self.selected_project_root()
                .filter(|_| self.project_start_visible || !self.home_in_front())
                .filter(|root| super::canonical_memo::is_dir(root))
        });
        {
            let armed = self.git_panel_state.borrow().armed_discard.clone();
            let repositories = self.changes_repositories();
            *self.git_panel_state.borrow_mut() = super::project_sidebar::GitPanelState {
                git_model,
                terminal_view_id,
                cwd: git_cwd,
                armed_discard: armed,
                repositories,
            };
        }
        let git = self
            .git_panel_state
            .borrow()
            .git_model
            .as_ref()
            .and_then(|model| {
                model.read(app, |m, _| {
                    m.status.clone().map(|status| (status, m.operation))
                })
            });
        let git_tab_active = self.right_panel_visible
            && self
                .project_sidebar_view
                .read(app, |view, _| view.sidebar_tab())
                == super::project_sidebar::SidebarTab::SourceControl;
        let ports_snapshot = sm.read(app, |m, _| super::ports_bar::PortsSnapshot {
            forwards: m
                .port_forwards()
                .iter()
                .map(|forward| super::ports_bar::PortRow {
                    id: forward.id.clone(),
                    port: forward.port,
                    url: forward.url.clone(),
                })
                .collect(),
            listening: Vec::new(),
            external: Vec::new(),
            external_open: false,
            local_open: false,
            busy: m.forward_busy(),
            error: m.forward_error().map(str::to_string),
            notice: self.ports_notice.clone(),
            git: git.map(|(status, operation)| super::ports_bar::GitSnapshot {
                branch: status.branch.clone(),
                changed_files: status.total_changes(),
                staged: status.staged,
                modified: status.modified,
                untracked: status.untracked,
                ahead: status.ahead,
                behind: status.behind,
                added: status.added,
                deleted: status.deleted,
                operation,
            }),
            language_services: self.language_service_status.clone(),
        });
        let right = self.status_bar_items(app);
        let mut ports_snapshot = ports_snapshot;
        let (listening, external) = self.listening_rows(
            app,
            &ports_snapshot
                .forwards
                .iter()
                .map(|f| f.port)
                .collect::<Vec<_>>(),
        );
        ports_snapshot.listening = listening;
        ports_snapshot.external = external;
        let bar = super::ports_bar::render_ports_bar(
            None,
            right,
            &ports_snapshot,
            self.ports_open,
            self.language_services_open,
            git_tab_active,
            false,
            &theme,
            ui,
            self.mono_font,
            self.workspace_view_id,
            &self.new_tab_picker_mouse_states,
        );
        // The tray: a rail-width spacer (the rail's own ground
        // continuing to the window's bottom edge), then the status
        // bar segment whose top-left corner curves from the rail's
        // straight edge into its top border — the mirror of the
        // chrome frame's turn at the header. The sidebar's right
        // border ends at the tray's top; it never cuts through it.
        // The rail's straight edge ends at the tray top and fillets
        // right into this segment's top border (rounded top-left
        // corner): the vertical stops at the horizontal line, it
        // does not cut through the tray.
        // Where the chrome frame is drawn it already rounds into this
        // edge (its bottom side); the full-screen agentic layouts have
        // no frame, so the bar draws its own.
        let framed = !matches!(
            active_layout,
            BuiltInLayout::Shape | BuiltInLayout::Coordinate | BuiltInLayout::Review
        );
        let segment = if framed {
            Container::new(bar).finish()
        } else {
            Container::new(bar)
                .with_border(Border::top(1.0).with_border_color(theme.app_rail_edge()))
                .with_corner_radius(CornerRadius::with_top_left(Radius::Pixels(
                    super::chrome_frame::CHROME_CORNER_RADIUS,
                )))
                .finish()
        };
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(
                Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(super::app_rail::RAIL_WIDTH)
                        .with_height(super::ports_bar::BOTTOM_BAR_HEIGHT)
                        .finish(),
                )
                // The tray's colour: the rail's shell tone, or the
                // body coat in whole-window glass (the tray sits outside
                // the body), so it always matches the rail above it.
                .with_background_color(theme.tray_background())
                .finish(),
            )
            .with_child(Expanded::new(1.0, segment).finish())
            .finish()
    }

    pub(crate) fn render_ports_sheet_overlay(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        root_inner: Box<dyn Element>,
    ) -> Box<dyn Element> {
        // Management sheets are overlays, not children of the terminal/editor
        // column. Keeping them out of that flex layout preserves the editor's
        // viewport, scroll position, and caret geometry while a sheet is open.
        if self.ports_open || self.language_services_open {
            let manager = SessionManager::handle(app);
            let snapshot = manager.read(app, |manager, _| super::ports_bar::PortsSnapshot {
                forwards: manager
                    .port_forwards()
                    .iter()
                    .map(|forward| super::ports_bar::PortRow {
                        id: forward.id.clone(),
                        port: forward.port,
                        url: forward.url.clone(),
                    })
                    .collect(),
                listening: Vec::new(),
                external: Vec::new(),
                external_open: self.ports_external_open,
                local_open: self.ports_local_open,
                busy: manager.forward_busy(),
                error: manager.forward_error().map(str::to_string),
                notice: self.ports_notice.clone(),
                git: None,
                language_services: self.language_service_status.clone(),
            });
            let mut snapshot = snapshot;
            let (listening, external) = self.listening_rows(
                app,
                &snapshot.forwards.iter().map(|f| f.port).collect::<Vec<_>>(),
            );
            snapshot.listening = listening;
            snapshot.external = external;
            let bar_width = app
                .element_position_by_id_at_last_frame(
                    self.window_id,
                    super::ports_bar::STATUS_BAR_TAG,
                )
                .map(|rect| rect.width());
            match super::ports_bar::render_workspace_sheet(
                &snapshot,
                self.ports_open,
                self.language_services_open,
                super::ports_bar::SheetLayout {
                    width: bar_width,
                    height: self.ports_sheet_height,
                    scroll: &self.ports_scroll,
                    local_scroll: &self.ports_local_scroll,
                    drag: &self.ports_drag,
                },
                &theme,
                ui,
                self.mono_font,
                &self.ports_editor,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            ) {
                Some((sheet, offset)) => Box::new(
                    Stack::new()
                        .with_child(root_inner)
                        // Overlay layer: workspace ChildViews (terminal,
                        // editor, sidebars) paint above normal Stack
                        // children, so every window-level popup, menu, and
                        // modal must use the overlay APIs or it hides
                        // behind the editor.
                        .with_positioned_overlay_child(sheet, offset),
                ) as Box<dyn Element>,
                None => root_inner,
            }
        } else {
            root_inner
        }
    }

    pub(crate) fn wrap_workspace_events(
        &self,
        app: &AppContext,
        ui: FamilyId,
        root_inner: Box<dyn Element>,
        new_tab_menu_open: bool,
        environment_float_right_inset: f32,
    ) -> Box<dyn Element> {
        let header_mouse_states = &self.header_mouse_states;
        let header_mouse_state = move |key: &'static str| {
            header_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_insert_with(MouseStateHandle::default)
                .clone()
        };
        // The floating Environment card sits under the menu overlays, so
        // menus opened from its own rows still paint above it.
        let root_inner = self.wrap_environment_float(
            app,
            &self.theme,
            environment_float_right_inset,
            root_inner,
        );
        // Layer popups above the workspace.
        let root = self.render_menu_overlays(app, &self.theme, ui, header_mouse_state, root_inner);
        let (root, pending_document_ready) = self.render_sheet_overlays(app, &self.theme, ui, root);
        // The first-run tour sits above every sheet and menu.
        let root = self.render_tour_overlay(app, &self.theme, ui, root);
        // Dev-only perf overlay: a small corner card above everything. Zero
        // cost when off (`render_overlay` returns None without building).
        #[cfg(not(target_family = "wasm"))]
        let root: Box<dyn Element> = match crate::perf_overlay::render_overlay(&self.theme, ui) {
            Some(card) => {
                use warpui::geometry::vector::vec2f;
                let offset = OffsetPositioning::offset_from_parent(
                    vec2f(-12.0, 12.0),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopRight,
                    ChildAnchor::TopRight,
                );
                Box::new(
                    Stack::new()
                        .with_child(root)
                        .with_positioned_overlay_child(card, offset),
                )
            }
            None => root,
        };
        let settings_active = self.full_window_screen();
        let environment_floating_open = self.environment_float_visible();
        let close_document_confirmation_open = pending_document_ready.is_some();
        let close_workspace_confirmation_open = self.pending_close_workspace_tab.is_some();
        let document_center_open = self.document_center_open;
        let editor_expanded = self.editor_expanded && self.document_center_open;
        let buffer_search_open = self
            .project_sidebar_view
            .read(app, |view, _| view.buffer_search_open());
        let language_results_open = self
            .project_sidebar_view
            .read(app, |view, _| view.language_results_open());
        let buffer_replace_focused = self
            .project_sidebar_view
            .read(app, |view, app| view.buffer_replace_focused(app));
        let (markdown_document_open, markdown_preview_open) =
            self.project_sidebar_view.read(app, |view, app| {
                (
                    view.markdown_document_open(app),
                    view.rendered_open(app),
                )
            });

        let workspace_view_id = self.workspace_view_id;
        EventHandler::new(root)
            .on_left_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(workspace_view_id, WorkspaceAction::BlurAll);
                DispatchEventResult::PropagateToParent
            })
            // Mouse side buttons: back / forward through the history.
            .on_back_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(workspace_view_id, WorkspaceAction::NavBack);
                DispatchEventResult::StopPropagation
            })
            .on_forward_mouse_down(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(workspace_view_id, WorkspaceAction::NavForward);
                DispatchEventResult::StopPropagation
            })
            .on_keydown(move |event_ctx, _app, keystroke| {
                // Bench hook (dev only, one atomic load when off): every
                // workspace keydown is the key side of key→frame latency.
                #[cfg(not(target_family = "wasm"))]
                crate::bench::note_key_received();
                if close_workspace_confirmation_open {
                    if keystroke.key == "escape" {
                        event_ctx.dispatch_typed_action_for(
                            workspace_view_id,
                            WorkspaceAction::CancelCloseWorkspaceTab,
                        );
                    }
                    return DispatchEventResult::StopPropagation;
                }
                if new_tab_menu_open && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseNewTabPicker,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                if environment_floating_open && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::ToggleEnvironmentOverlay,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                // Workspace shortcuts must not act on the hidden terminal or
                // editor. Back, Escape and close-window-tab return to it.
                if settings_active {
                    if keystroke.key == "escape"
                        || ((keystroke.cmd || keystroke.ctrl) && keystroke.key == "w")
                    {
                        event_ctx.dispatch_typed_action_for(
                            workspace_view_id,
                            WorkspaceAction::CloseSettings,
                        );
                        return DispatchEventResult::StopPropagation;
                    }
                    return DispatchEventResult::PropagateToParent;
                }
                if language_results_open && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::DismissLanguageResults,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                if buffer_search_open && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CloseBufferSearch,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                if buffer_search_open && keystroke.key == "enter" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        if buffer_replace_focused && !keystroke.shift {
                            WorkspaceAction::BufferSearchReplaceCurrent
                        } else if keystroke.shift {
                            WorkspaceAction::BufferSearchPrevious
                        } else {
                            WorkspaceAction::BufferSearchNext
                        },
                    );
                    return DispatchEventResult::StopPropagation;
                }
                if close_document_confirmation_open && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::CancelCloseOpenDocument,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                if editor_expanded && keystroke.key == "escape" {
                    event_ctx.dispatch_typed_action_for(
                        workspace_view_id,
                        WorkspaceAction::ToggleEditorExpanded,
                    );
                    return DispatchEventResult::StopPropagation;
                }
                let modifier = keystroke.cmd || keystroke.ctrl;
                if modifier {
                    match keystroke.key.as_str() {
                        "f" if document_center_open && !markdown_preview_open && !keystroke.alt => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::OpenBufferSearch {
                                    seed_selection: true,
                                },
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "v" if document_center_open
                            && markdown_document_open
                            && keystroke.shift
                            && !keystroke.alt =>
                        {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::ToggleMarkdownPreview,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "s" if !keystroke.shift && !keystroke.alt => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::SaveOpenDocument,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "t" if !keystroke.shift && !keystroke.alt => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::NewTab,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "w" if !keystroke.shift && !keystroke.alt => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::CloseActive,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "d" => {
                            if keystroke.shift {
                                event_ctx.dispatch_typed_action_for(
                                    workspace_view_id,
                                    WorkspaceAction::SplitActiveTabHorizontal,
                                );
                            } else {
                                event_ctx.dispatch_typed_action_for(
                                    workspace_view_id,
                                    WorkspaceAction::SplitActiveTabVertical,
                                );
                            }
                            DispatchEventResult::StopPropagation
                        }
                        "{" | "[" if keystroke.shift => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::SwitchTabPrev,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "}" | "]" if keystroke.shift => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::SwitchTabNext,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        "," if !keystroke.shift && !keystroke.alt => {
                            event_ctx.dispatch_typed_action_for(
                                workspace_view_id,
                                WorkspaceAction::OpenSettings,
                            );
                            DispatchEventResult::StopPropagation
                        }
                        _ => DispatchEventResult::PropagateToParent,
                    }
                } else {
                    DispatchEventResult::PropagateToParent
                }
            })
            .finish()
    }
}
