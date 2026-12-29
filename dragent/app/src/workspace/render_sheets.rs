//! Sheet and modal overlays for workspace rendering (close-tab modal,
//! dialogs, notices). Moved verbatim from `render_overlays`.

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
    pub(crate) fn render_sheet_overlays(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        root: Box<dyn Element>,
    ) -> (Box<dyn Element>, Option<&std::path::PathBuf>) {
        let root = if let Some((tab_id, cmd)) = self.pending_close_tab.clone() {
            let modal = self.render_close_tab_modal(&theme, tab_id, &cmd);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if let Some((surface_id, summary)) = self.pending_close_workspace_tab.clone() {
            let display_name = self
                .pending_close_project_workspace
                .and_then(|id| self.workspaces.iter().find(|workspace| workspace.id == id))
                .map(|workspace| workspace.title.clone())
                .unwrap_or_else(|| self.surface_chip(app, surface_id).label);
            let modal =
                self.render_close_workspace_tab_modal(&theme, surface_id, &summary, &display_name);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = self.with_chat_overlays(root, theme, app);
        let root = if self.agents_panel_open {
            let modal = self.render_agents_modal(&theme);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        // Terminal-owned confirms only paint inside their pane's tree, so a
        // discard raised from the git sidebar (or the quit guard) while any
        // other screen is frontmost would otherwise sit invisibly in a
        // background tab. Mirror the first background tab's pending confirm
        // — or the quit guard when no terminal tab is active — at window
        // level. The owning pane still clears the request on resolve, and
        // the mirror hides for the active tab, so the two never double.
        let terminal_confirm_mirror: Option<(
            EntityId,
            String,
            String,
            String,
            bool,
            crate::terminal::view::actions::TerminalAction,
            crate::terminal::view::actions::TerminalAction,
        )> = {
            use crate::terminal::view::actions::TerminalAction;
            // The window mirror is the single renderer for terminal-owned
            // confirms (in-pane rendering is disabled): first pending
            // request across tab panes, then docked terminals.
            let background = self
                .tabs
                .iter()
                .find_map(|tab| match &tab.pane {
                    WorkspacePane::Terminal(handle) => handle
                        .read(app, |view, _| view.pending_confirm_request())
                        .map(|req| (handle.id(), req)),
                    _ => None,
                })
                .or_else(|| {
                    self.document_terminals
                        .iter()
                        .find_map(|tab| match &tab.pane {
                            WorkspacePane::Terminal(handle) => handle
                                .read(app, |view, _| view.pending_confirm_request())
                                .map(|req| (handle.id(), req)),
                            _ => None,
                        })
                });
            if let Some((pane_entity, req)) = background {
                let confirm = req
                    .on_confirm
                    .clone()
                    .map(|action| TerminalAction::ResolveConfirm {
                        confirm: true,
                        action: Box::new(action),
                    })
                    .unwrap_or(TerminalAction::DismissConfirm);
                Some((
                    pane_entity,
                    req.title,
                    req.body,
                    req.confirm_label,
                    req.danger,
                    confirm,
                    TerminalAction::DismissConfirm,
                ))
            } else {
                None
            }
        };
        let root = if let Some((
            pane_entity,
            title,
            body,
            confirm_label,
            danger,
            confirm_action,
            cancel_action,
        )) = terminal_confirm_mirror
        {
            let modal = self.render_terminal_confirm_window(
                &theme,
                &title,
                &body,
                &confirm_label,
                danger,
                confirm_action,
                cancel_action,
                pane_entity,
            );
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let pending_document_ready = self.pending_close_document.as_ref().filter(|pending| {
            self.project_sidebar_model.read(app, |model, _| {
                model.active_relative_path().as_ref() == Some(pending)
            })
        });
        let root = if let Some(pending_path) = pending_document_ready {
            let file_name = pending_path
                .file_name()
                .and_then(|name| name.to_str())
                .map(|n| n.to_string()).unwrap_or_else(|| crate::i18n::translate("workspace.render_sheets.this-file", "this file"))
                .to_string();
            let modal = self.render_close_document_modal(&theme, &file_name);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if let Some((rel_path, hunk_index, _, _)) = self.pending_discard_hunk.clone() {
            let modal = self.render_discard_hunk_modal(&theme, &rel_path, hunk_index);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if matches!(self.explorer_prompt, Some(ExplorerPrompt::Rename { .. })) {
            let modal = self.render_explorer_prompt_modal(&theme);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if self.pending_explorer_delete.is_some() {
            let modal = self.render_explorer_delete_modal(&theme);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if let Some((pid, name)) = self.pending_access_request.clone() {
            let modal = self.render_access_request_modal(&theme, &pid, &name);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        // Share-scope chooser: shown before a session starts, so it must sit above
        // the workspace but below the share sheet it leads into.
        let root = if let Some(tab_id) = self.share_scope_tab {
            let modal = self.render_share_scope_modal(&theme, tab_id);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if self.stop_confirm_open {
            let count = {
                let sm = SessionManager::handle(app);
                sm.read(app, |m, _| m.participants().len())
            };
            let modal = self.render_stop_sharing_modal(&theme, count);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = crate::voice::pill::over(root, &self.dictation_pill, &theme, self.ui_font, app);
        let root = self.overlay_agent_resources(root, &theme);
        let root = if self.agent_sleep_notice.is_some() {
            self.overlay_agent_sleep(root, &theme)
        } else {
            root
        };
        let root = self.overlay_sleep_prompt(root, &theme);

        let root = if self.idle_warning_open {
            let modal = self.render_idle_warning_modal(&theme);
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(modal);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if self.share_open {
            let sheet = share_sheet::render_share_sheet(
                &self.share_snapshot,
                &theme,
                self.ui_font,
                self.mono_font,
                &self.share_email_editor,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(sheet);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if self.share_open && self.share_qr_open {
            let qr = share_sheet::render_qr_sheet(
                &self.share_snapshot,
                &theme,
                self.ui_font,
                self.share_qr_asset.as_deref(),
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(qr);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if let Some(draft) = &self.feedback {
            let dialog = super::feedback::render_feedback_modal(
                draft,
                &theme,
                self.ui_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(dialog);
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        #[cfg(not(target_family = "wasm"))]
        let root = if let Some(ask) = self.computer_asks.front() {
            let states = &self.new_tab_picker_mouse_states;
            let modal = super::computer_tools::render_computer_ask(
                ask,
                self.computer_asks.len(),
                &theme,
                self.ui_font,
                self.workspace_view_id,
                &|key| {
                    states
                        .borrow_mut()
                        .entry(key.to_string())
                        .or_default()
                        .clone()
                },
                &self.computer_ask_scroll,
            );
            let modal = EventHandler::new(modal)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(modal);
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        let root = if self.logout_confirm_open {
            let states = &self.new_tab_picker_mouse_states;
            let modal = crate::settings::logout_confirm::logout_confirm_modal(
                &theme,
                self.ui_font,
                self.workspace_view_id,
                app,
                self.logout_dont_ask,
                |key| {
                    states
                        .borrow_mut()
                        .entry(format!("workspace-{key}"))
                        .or_default()
                        .clone()
                },
                crate::settings::logout_confirm::LogoutConfirmActions {
                    toggle_dont_ask: WorkspaceAction::ToggleLogoutDontAsk,
                    cancel: WorkspaceAction::CancelSignOut,
                    confirm: WorkspaceAction::ConfirmSignOut,
                },
            );
            // Nothing behind the dialog takes clicks while it is open.
            let modal = EventHandler::new(modal)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(modal);
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        let root = if self.login_prompt_open {
            let auth = crate::auth::AuthManager::handle(app);
            let (pending_code, problem) = app.read_model(&auth, |a, _| {
                (
                    a.pending_sign_in_code(),
                    a.sign_in_problem().map(str::to_string),
                )
            });
            let prompt = super::auth_modals::render_login_prompt(
                &theme,
                self.ui_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
                pending_code.as_deref(),
                problem.as_deref(),
            );
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(prompt);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        let root = if let Some(folder) = self.pending_workspace_trust.as_ref() {
            let prompt = super::trust_prompt::render(
                folder,
                &theme,
                self.ui_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            {
                let mut stack = Stack::new().with_child(root);
                stack.add_overlay_child(prompt);
                Box::new(stack) as Box<dyn Element>
            }
        } else {
            root
        };

        // Host collaborator presence sits above the entire shared window. Each
        // pointer is avatar-headed with a thin stem ending at the exact remote
        // mouse position; normalized wire coordinates are mapped to this window.
        let root: Box<dyn Element> = if self.remote_pointers.is_empty() {
            root
        } else if let Some(bounds) = app.window_bounds(&self.window_id) {
            let size = bounds.size();
            let mut stack = Stack::new().with_child(root);
            for pointer in self.remote_pointers.values() {
                let avatar = share_sheet::avatar_sized(
                    &pointer.display_name,
                    "",
                    &pointer.avatar_url,
                    &theme,
                    ui,
                    18.0,
                );
                let stem = Container::new(
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(2.0)
                        .with_height(20.0)
                        .finish(),
                )
                .with_background_color(theme.accent)
                .finish();
                let cursor = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(1.0)
                    .with_child(avatar)
                    .with_child(stem)
                    .finish();
                let offset = OffsetPositioning::offset_from_parent(
                    warpui::geometry::vector::vec2f(
                        pointer.position.x.clamp(0.0, 1.0) * size.x(),
                        pointer.position.y.clamp(0.0, 1.0) * size.y(),
                    ),
                    ParentOffsetBounds::WindowByPosition,
                    ParentAnchor::TopLeft,
                    ChildAnchor::BottomMiddle,
                );
                stack = stack.with_positioned_overlay_child(cursor, offset);
            }
            Box::new(stack)
        } else {
            root
        };

        let root = if let Some(modal) = self.render_workspace_move(theme, app) {
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(modal);
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        let root = self.overlay_update_notice(root);
        let root = self.overlay_error_notice(root);
        (root, pending_document_ready)
    }
}

impl WorkspaceView {
    /// The header bar's menus (disk, load, updates, awake, org/help,
    /// participants), layered over `root`. Moved verbatim from
    /// `render_menu_overlays`.
    pub(crate) fn render_header_menu_overlays(
        &self,
        app: &AppContext,
        theme: &Theme,
        ui: FamilyId,
        root: Box<dyn Element>,
    ) -> Box<dyn Element> {
        let root = if self.disk_menu_open {
            let (free, total) = super::status_disk::free_space();
            let (menu, catcher, offset) = super::status_disk::disk_menu_overlay(
                free,
                total,
                &super::status_disk::scan(),
                self.disk_clear_armed.as_deref(),
                self.disk_notice.as_deref(),
                &theme,
                ui,
                self.mono_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Load panel, above its status bar graph. Like the other bottom
        // popovers (Usage, Disk, Updates, Stay awake) its catcher closes
        // it on an outside click but propagates scroll wheel events, so
        // the main screen stays scrollable while it is open.
        #[cfg(not(target_family = "wasm"))]
        let root = if self.load_menu_open {
            let (menu, catcher, offset) = super::status_load::load_menu_overlay(
                &super::status_load::measured(),
                &self.load_agents(app),
                &self.load_agents_scroll,
                &theme,
                ui,
                self.mono_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Updates popover, above its status bar pill.
        #[cfg(not(target_family = "wasm"))]
        let root = if self.updates_menu_open {
            let (tools, checking) = super::status_updates::tool_updates();
            let (menu, catcher, offset) = super::status_updates::updates_menu_overlay(
                &crate::autoupdate::update_state(),
                &tools,
                &self.installs,
                checking,
                &theme,
                ui,
                self.mono_font,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Stay awake popover, above its status bar button.
        let root = if self.awake_menu_open {
            use crate::settings::shortcut_settings as wake;
            let dev = crate::settings::AppSettings::global()
                .dev_permissions
                .clone();
            let (menu, catcher, offset) = super::status_awake::awake_menu_overlay(
                wake::awake_status(&dev),
                wake::current_awake_choice(&dev),
                wake::wake_lock_supported(),
                &theme,
                ui,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            Box::new(stack.with_positioned_overlay_child(menu, offset)) as Box<dyn Element>
        } else {
            root
        };

        // Sidebar organisation area: the organisation menu (with its open
        // submenu) or the Help menu, anchored above their footer controls.
        let root = if self.org_menu_open || self.help_menu_open {
            let states = &self.new_tab_picker_mouse_states;
            let mut stack = Stack::new().with_child(root);
            if self.org_menu_open {
                let summary = super::org_menu::OrgSummary::read(app);
                let (catcher, menus) = super::org_menu::org_menu_overlays(
                    &summary,
                    self.org_submenu,
                    &theme,
                    ui,
                    self.workspace_view_id,
                    states,
                );
                stack.add_overlay_child(catcher);
                for (menu, offset) in menus {
                    stack = stack.with_positioned_overlay_child(menu, offset);
                }
            } else {
                let (catcher, menu, offset) = super::org_menu::help_menu_overlay(
                    crate::autoupdate::update_state(),
                    &theme,
                    ui,
                    self.workspace_view_id,
                    states,
                );
                stack.add_overlay_child(catcher);
                stack = stack.with_positioned_overlay_child(menu, offset);
            }
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        // Host: participants popover (from the presence stack) + per-participant
        // access sub-menu. Both anchor to SavePosition tags in the content header.
        let root = if self.participants_menu_open {
            let (menu, catcher, offset) = content_header::participants_menu_overlay(
                &self.share_snapshot.participants,
                &theme,
                ui,
                self.workspace_view_id,
                &self.header_mouse_states,
            );
            let mut stack = Stack::new().with_child(root);
            stack.add_overlay_child(catcher);
            stack = stack.with_positioned_overlay_child(menu, offset);
            if let Some(pid) = self.participant_access_open.clone() {
                if let Some(p) = self
                    .share_snapshot
                    .participants
                    .iter()
                    .find(|p| p.id == pid)
                {
                    let (amenu, acatcher, aoffset) = content_header::participant_access_overlay(
                        p,
                        &theme,
                        ui,
                        self.workspace_view_id,
                        &self.header_mouse_states,
                    );
                    stack.add_overlay_child(acatcher);
                    stack = stack.with_positioned_overlay_child(amenu, aoffset);
                }
            }
            Box::new(stack) as Box<dyn Element>
        } else {
            root
        };

        root
    }
}
