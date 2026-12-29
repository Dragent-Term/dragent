//! Main render composition for WorkspaceView.
//!
//! Responsible for:
//! - composing the workspace frame (sidebar, tab bar, pane layout, panels)
//! - editor / split-tree / tab-pane rendering
//! - new-tab picker and add-project menu rendering
//! - the framework View impl (ui_name + render entry point)
//!
//! Not responsible for:
//! - overlay/modal rendering (view_overlays)
//! - event handling and actions (WorkspaceView handlers)
//! - layout tree mutations (pane_layout)
//!
//! Blocks here are impl WorkspaceView / impl View for WorkspaceView: same
//! type, same behavior, organized by responsibility.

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

impl Drop for WorkspaceView {
    fn drop(&mut self) {
        self.stop_document_tree_watcher();
        if let Some(terminal) = self.prompt_install_terminal.take() {
            self.close_host_pane_session(terminal.id());
        }
        let installs: Vec<_> = self.installs.terminals().map(|terminal| terminal.id()).collect();
        for terminal in installs {
            self.close_host_pane_session(terminal);
        }
        for owned in self.host_owned_tabs.values() {
            if let Some(cancel) = &owned.stream {
                cancel.store(true, std::sync::atomic::Ordering::Release);
            }
            owned.slot.detach();
        }
    }
}

impl Entity for WorkspaceView {
    type Event = ();
}

impl View for WorkspaceView {
    fn ui_name() -> &'static str {
        "WorkspaceView"
    }

    fn render(&self, app: &AppContext) -> Box<dyn Element> {
        // Observe the workspace itself: child mutations need not re-render
        // RootView. Collection only reads the resolved sidebar snapshot.
        #[cfg(not(target_family = "wasm"))]
        super::desktop_catalog::note_rendered(self, app);
        let active_layout = self.active_builtin_layout();
        if let Some(state) = &self.workspace_automation_state {
            let work = self.workspace_state.active_work();
            let plan = self.workspace_state.latest_structured_plan();
            // Latest Principal failure lives as an Error card in the work
            // item's conversation now (RELEASE-005 keeps it inspectable).
            let principal_error = self
                .work_item_agents
                .get(&self.workspace_work_item_id)
                .and_then(|agent| {
                    agent.read(app, |agent, _| {
                        agent.controller().read(app, |controller, _| {
                            controller.agent_blocks().iter().rev().find_map(|block| {
                                match &block.kind {
                                    crate::agent::AgentBlockKind::Error { message, .. } => {
                                        Some(message.clone())
                                    }
                                    _ => None,
                                }
                            })
                        })
                    })
                });
            let snapshot = serde_json::json!({
                "ready": true,
                "enabled": self.agentic_workspace_enabled,
                "layout": format!("{:?}", active_layout).to_ascii_lowercase(),
                "work": work.map(|work| serde_json::json!({
                    "id": work.id.0.to_string(),
                    "title": work.title,
                    "status": format!("{:?}", work.status).to_ascii_lowercase(),
                })),
                "plan": plan.map(|plan| serde_json::json!({
                    "status": format!("{:?}", plan.status).to_ascii_lowercase(),
                    "tasks": plan.tasks.len(),
                    "completed_tasks": plan.tasks.iter().filter(|task| task.status == dragent_workspace_model::PlanTaskStatus::Completed).count(),
                })),
                "attempts": self.workspace_state.execution_attempts().len(),
                "evidence": self.workspace_state.evidence().len(),
                "attention": self.workspace_state.attention_items().iter().filter(|item| matches!(item.status, AttentionStatus::Open | AttentionStatus::Acknowledged)).count(),
                "error": principal_error.as_deref().or(self.shape_coordination_error.as_deref()),
            });
            if let Ok(mut state) = state.lock() {
                *state = snapshot;
            }
        }
        // Workspace accents style content and its tabs, never global chrome.
        let theme = if self.settings_open
            || self.automations_open
            || self.teams_open
            || self.tasks_open
            || self.pull_requests_open
            || self.project_start_visible
        {
            self.theme
        } else {
            self.workspace_theme()
        };
        let ui = self.ui_font;

        let tabs = &self.tabs;

        let header_mouse_states = &self.header_mouse_states;
        let header_mouse_state = move |key: &'static str| {
            header_mouse_states
                .borrow_mut()
                .entry(key.to_string())
                .or_insert_with(MouseStateHandle::default)
                .clone()
        };

        let active_tab = tabs
            .iter()
            .find(|t| t.id == self.active_tab_id)
            .or_else(|| tabs.first());

        if !self.settings_open {
            if let (Some(reason), Some(tab)) = (self.shared_session_ended.as_deref(), active_tab) {
                if self.mirror_tab_id == Some(tab.id) {
                    return self.render_shared_session_ended(reason, &theme, ui);
                }
            }
        }

        // The Automations page is a full-page surface like Settings.
        let settings_active = self.full_window_screen();
        let new_tab_menu_open = self.new_tab_picker_open;

        // True empty state: the start surface with no tabs and no selected
        // project. The header (every segment but the sidebar's) and the
        // right panel hide here; only the left sidebar stays open. A
        // selected project keeps the window controls available. Workspace
        // tabs are masked separately whenever the creation surface is shown.
        let has_live_project = self
            .open_project_roots
            .iter()
            .any(|root| super::canonical_memo::is_dir(root));
        let start_empty = self.project_start_visible
            && !settings_active
            && self.tabs.is_empty()
            && !has_live_project;

        // Standalone and split terminals share one pane renderer so their
        // header geometry, controls, focus treatment, and body cannot drift.
        // Settings remains headerless because it owns its internal chrome.
        #[cfg(not(target_family = "wasm"))]
        let automations_page = if self.pull_requests_open && !self.settings_open {
            if let Some(window) = app.windows().platform_window(self.window_id) {
                // Full-window screen: everything right of the rail.
                let width = window.size().x() - super::app_rail::RAIL_WIDTH;
                self.pull_requests_view.read(app, |p, _| p.width.set(width));
            }
            Some(ChildView::new(&self.pull_requests_view).finish())
        } else if self.teams_open && !self.settings_open {
            // The page lays out by its width (the info column folds under
            // the header when it's narrow).
            if let Some(window) = app.windows().platform_window(self.window_id) {
                let width = window.size().x() - super::app_rail::RAIL_WIDTH;
                self.teams_view.read(app, |page, _| page.width.set(width));
            }
            Some(ChildView::new(&self.teams_view).finish())
        } else if self.kanban_open && !self.settings_open {
            Some(self.render_kanban_screen(app))
        } else if self.tasks_open && !self.settings_open {
            if let Some(window) = app.windows().platform_window(self.window_id) {
                let width = window.size().x() - super::app_rail::RAIL_WIDTH;
                self.tasks_view.read(app, |page, _| page.width.set(width));
            }
            Some(ChildView::new(&self.tasks_view).finish())
        } else {
            (self.automations_open && !self.settings_open)
                .then(|| ChildView::new(&self.automations_view).finish())
        };
        #[cfg(target_family = "wasm")]
        let automations_page: Option<Box<dyn Element>> = None;
        // The docked editor shows beside the Environment column; it takes
        // the main panes' place when expanded, or when no pane is open.
        // The editor and the explorer (or Changes) are one surface: going
        // back to the Environment summary, or closing the column, hides the
        // editor at once. Its documents stay open for when the column comes
        // back.
        // The sidebar's Browser tab shows a page in place of the explorer
        // and editor.
        let browser_page =
            self.environment_page == super::environment_panel::EnvironmentPage::Browser;
        let explorer_shown = !settings_active
            && self.right_panel_visible
            && !self.project_start_visible
            && self.environment_page != super::environment_panel::EnvironmentPage::Home
            && !browser_page;
        // Review is a page of its own, not a diff/file surface: it takes the
        // explorer's and editor's room together and never shows the editor.
        let review_page = explorer_shown
            && self.sidebar_open_tabs.active == Some(super::project_sidebar::SidebarTab::Review);
        let editor_open = self.document_center_open
            && explorer_shown
            && !self.work_item_tab_active
            && !review_page;
        // The editor docks beside the Environment column; a layout that
        // still holds an editor pane (saved by an older build) must not draw
        // it a second time among the panes.
        let pane_layout = self
            .split_tree
            .as_ref()
            .and_then(PaneLayout::without_editor);
        let no_panes = pane_layout.is_none() && active_tab.is_none();
        // Expanded (or with no pane to sit beside), the explorer and editor
        // widen together over the main panes' place: the explorer keeps its
        // width on the left and the editor takes the rest.
        // One expand serves every sidebar page (Files, Search, Changes,
        // Review, Browser): it widens the whole sidebar over the panes.
        let editor_fills = explorer_shown
            && !self.work_item_tab_active
            && (self.editor_expanded || (editor_open && no_panes));
        let browser_fills = browser_page
            && self.editor_expanded
            && !settings_active
            && self.right_panel_visible
            && !start_empty
            && !self.project_start_visible;
        let dock_fills = editor_fills || browser_fills;
        let docked_editor_shown = editor_open;
        let terminal = if let Some(page) = automations_page {
            page
        } else if settings_active {
            ChildView::new(&self.settings_view).finish()
        } else if dock_fills {
            Empty::new().finish()
        } else if let Some(layout) = &pane_layout {
            if layout.pane_count() > 1 {
                // Panes never draw narrower than their minimum: when the
                // area can't hold them all side by side, the focused pane
                // shows alone (the others keep running and come back once
                // there's room). Scrolling sideways let terminal text paint
                // over the columns beside the panes.
                let needed = layout.min_width(super::pane_layout::MIN_PANE_WIDTH);
                let area = app
                    .element_position_by_id_at_last_frame(self.window_id, PANE_AREA_TAG)
                    .map(|rect| rect.width())
                    .filter(|width| *width > 0.0);
                match area {
                    Some(area) if area + 0.5 < needed => {
                        let focused = if layout.contains(self.active_tab_id) {
                            Some(self.active_tab_id)
                        } else {
                            layout
                                .panes()
                                .into_iter()
                                .find(|id| *id != super::pane_layout::EDITOR_PANE_ID)
                        };
                        match focused {
                            Some(id) => self.render_split_tab_pane(id, &theme, ui, app),
                            None => self.render_split_tree(
                                layout.root(),
                                &theme,
                                ui,
                                app,
                                header_mouse_state,
                            ),
                        }
                    }
                    _ => self.render_split_tree(layout.root(), &theme, ui, app, header_mouse_state),
                }
            } else if let Some(tab) = active_tab {
                if tab.pane.is_settings() {
                    self.render_tab_pane(&tab.pane, app)
                } else {
                    self.render_split_tab_pane(tab.id, &theme, ui, app)
                }
            } else {
                Empty::new().finish()
            }
        } else if let Some(tab) = active_tab {
            if tab.pane.is_settings() {
                self.render_tab_pane(&tab.pane, app)
            } else {
                self.render_split_tab_pane(tab.id, &theme, ui, app)
            }
        } else {
            Empty::new().finish()
        };
        // The panes' area, measured so a split can tell whether two panes
        // of the minimum width fit.
        let terminal = SavePosition::new(terminal, PANE_AREA_TAG).finish();
        let terminal =
            self.render_start_screen_if_visible(app, terminal, &theme, ui, settings_active);

        let mut terminal_column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max);

        // A remote workspace's machine: its state, or an out-of-date
        // runtime, with the actions that fix it, above the content.
        if !settings_active && !self.project_start_visible {
            if let Some(root) = active_tab.and_then(|tab| tab.project_root.as_deref()) {
                if let Some(banner) = super::remote_banner::render(
                    app,
                    &theme,
                    ui,
                    self.workspace_view_id,
                    root,
                    &self.remote_update_dismissed,
                    &self.new_tab_picker_mouse_states,
                ) {
                    terminal_column = terminal_column.with_child(banner);
                }
            }
        }

        // Viewer status bar: shown only on the joined mirror tab.
        if !settings_active && active_tab.is_some_and(|t| Some(t.id) == self.mirror_tab_id) {
            let sm = SessionManager::handle(app);
            let snap = sm.read(app, |m, _| viewer_bar::ViewerBarSnapshot {
                online: m.is_online(),
                can_edit: m.viewer_can_edit(),
                participants: m
                    .participants()
                    .iter()
                    .map(|p| share_sheet::ShareParticipant {
                        id: p.id.0.to_string(),
                        name: if p.display_name.is_empty() {
                            crate::i18n::translate("workspace.view_overlays.guest", "Guest").to_string()
                        } else {
                            p.display_name.clone()
                        },
                        email: String::new(),
                        avatar_url: p.avatar_url.clone(),
                        control: p.role == Role::Controller,
                        is_host: false,
                    })
                    .collect(),
            });
            terminal_column = terminal_column.with_child(viewer_bar::render_viewer_bar(
                &snap,
                &theme,
                ui,
                self.workspace_view_id,
                &self.new_tab_picker_mouse_states,
            ));
        }

        terminal_column = terminal_column.with_children(self.render_worker_bar(app));
        let mut terminal_column =
            terminal_column.with_child(Shrinkable::new(1.0, terminal).finish());

        // Device forwarding is a first-class workspace surface, not part of a
        // shared terminal session. Keep its bar visible on every local terminal
        // tab and preserve it when sharing starts or stops. Editor-only
        // layouts (terminal closed, file open) keep the same bottom rail so
        // git/ports/language stay reachable without a terminal. A selected
        // folder with no tabs yet (just opened, terminal not started) also
        // keeps the rail — the welcome cards are only for the no-session
        // state (no project at all).
        // The bottom tray (status items) is always visible, on every
        // screen: it sits under the rail/sidebar curve at the window's
        // bottom (see the tray wrap below), never gated on a workspace
        // being open. The git snapshot feeding stays best-effort.
        self.usage_in_status_bar.set(true);
        let status_tray = self.render_status_tray(app, &theme, ui, active_layout);

        // Keep the settings overlay full-height without placing a max-sized
        // element inside the settings scroll content. This column is already
        // laid out against the bounded workspace viewport.
        let terminal_column: Box<dyn Element> = if settings_active {
            Container::new(terminal_column.finish())
                .with_background_color(theme.content_background())
                .finish()
        } else {
            terminal_column.finish()
        };

        let mut panels_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max);

        // The app rail: far left, full height under its header cell, and
        // there whether or not the panel beside it is shown.
        let rail_width = super::app_rail::RAIL_WIDTH;
        panels_row = panels_row.with_child(
            ConstrainedBox::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_child(header::render_rail_segment(&self.theme))
                    .with_child(Shrinkable::new(1.0, self.render_app_rail(app)).finish())
                    .finish(),
            )
            .with_width(rail_width)
            .finish(),
        );
        // The header controls start after the traffic lights, which now sit
        // over the rail's header cell.
        let nav_state = header::NavState {
            can_back: self.nav_can_back(),
            can_forward: self.nav_can_forward(),
        };
        let header_inset =
            (chrome_inset::header_left_padding(app, self.window_id) - rail_width).max(8.0);

        // The panel belongs to Home (the workspace): a full-window screen
        // (Tasks, Code reviews, Automations, Agent Coordination, Settings)
        // hides it without touching the person's own show/hide choice.
        let left_slide = self.left_panel_slide;
        if (self.left_panel_visible || left_slide.is_some()) && !settings_active {
            let left_panel_view_id = self.left_panel_view.id();
            // Full-height column: the navbar segment sits above the panel
            // so the sidebar demarcation passes through the navbar, and the
            // collapse toggle stays reachable on the empty start screen. The
            // panel is Shrinkable (not a bare child): a Flex column
            // measures bare children with an unbounded main axis, which
            // the panel's Max-size column correctly rejects.
            let left_column = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(header::render_left_segment(
                    ui,
                    &self.theme,
                    header_inset,
                    self.workspace_view_id,
                    nav_state,
                    header_mouse_state,
                ))
                .with_child(
                    Shrinkable::new(1.0, ChildView::new(&self.left_panel_view).finish()).finish(),
                )
                .finish();
            let left_panel = Resizable::new(self.left_panel_state.clone(), left_column)
                .with_dragbar_side(DragBarSide::Right)
                .on_resize(move |ctx, _| {
                    ctx.dispatch_typed_action_for(
                        left_panel_view_id,
                        left_panel::LeftPanelAction::Resize,
                    );
                    ctx.notify();
                })
                .with_bounds_callback(Box::new(|window_size| {
                    let max = window_size.x() * 0.5;
                    (MIN_PANEL_WIDTH, max.max(MIN_PANEL_WIDTH))
                }))
                .finish();
            let left_panel = match left_slide {
                Some(slide) => super::slide_panel::SlidePanel::new(left_panel, slide).finish(),
                None => left_panel,
            };
            panels_row = panels_row.with_child(left_panel);
        }

        // Maximize/restore glyph choice for the Windows caption buttons.
        let window_maximized = app
            .windows()
            .platform_window(self.window_id)
            .is_some_and(|w| {
                w.fullscreen_state() == warpui_core::platform::FullscreenState::Maximized
            });
        // The project sidebar is workspace chrome, not terminal chrome. An AI
        // CLI entering the terminal's alternate screen must not hide it or
        // prevent the user from reopening it. Only Settings and the user's
        // explicit collapse control visibility.
        let right_panel_shown = !settings_active
            && self.right_panel_visible
            && !start_empty
            && !self.project_start_visible;
        // The header spans everything right of the sidebar (main panes,
        // agent rail, Environment column, docked editor), so its tabs get
        // the whole width and its right-hand controls stay put however the
        // columns below change.
        let header_workspace_tabs = if !self.workspace_tab_header_visible()
            || self.only_workers_here(app)
        {
            None
        } else {
            Some(self.render_workspace_tab_strip(app, &theme))
        };
        let header_row = header::render_center_segment(
            ui,
            &self.theme,
            self.workspace_view_id,
            self.left_panel_visible && !settings_active,
            nav_state,
            header_inset,
            !settings_active,
            header_mouse_state,
            self.account_logged_in_cache,
            self.open_attention_entries().len(),
            self.unread_automation_results(app),
            self.attention_bell_open,
            window_maximized,
            right_panel_shown,
            start_empty,
            header_workspace_tabs,
            self.header_pills(app, &self.theme, settings_active || start_empty),
            None,
            self.project_start_visible
                .then_some(self.prompt_environment_open),
            right_panel_shown
                && self.environment_page != super::environment_panel::EnvironmentPage::Home,
            self.environment_page == super::environment_panel::EnvironmentPage::Home,
            self.environment_float_visible(),
        );

        // The right sidebar (Environment, Files or Changes, and the editor
        // beside them) runs up into the top bar with a header of its own:
        // the top bar is cut in two at its edge.
        let dock_window_width = app
            .windows()
            .platform_window(self.window_id)
            .map(|window| window.size().x())
            .unwrap_or(1400.0);
        // What the panes and the sidebar share: the window right of the left
        // panel, following the panel's slide.
        let left_shown = match (settings_active, left_slide) {
            (true, _) => 0.0,
            (false, Some(slide)) => slide.shown(),
            (false, None) => f32::from(u8::from(self.left_panel_visible)),
        };
        let left_width = self
            .left_panel_state
            .lock()
            .map(|state| state.size())
            .unwrap_or(MIN_PANEL_WIDTH)
            .clamp(MIN_PANEL_WIDTH, (dock_window_width * 0.5).max(MIN_PANEL_WIDTH));
        let dock_room = dock_window_width - rail_width - left_width * left_shown;
        let empty_editor_wanted = right_panel_shown
            && explorer_shown
            && !editor_open
            && !start_empty
            && !self.work_item_tab_active
            // The card grid (no tab open) and Review have nothing to show
            // beside them: no empty "select a file" pane.
            && !self.sidebar_open_tabs.is_empty()
            && self.sidebar_open_tabs.active != Some(super::project_sidebar::SidebarTab::Review);
        // In a narrow window the empty pane goes, and the explorer stays.
        let empty_editor_shown = empty_editor_wanted
            && (dock_fills || super::dock_fit::empty_editor_fits(dock_room));
        let dock_has_editor = docked_editor_shown || empty_editor_shown;
        // The person put the file list away: the open file has the sidebar's
        // whole width. With no file open the list is what there is to see.
        let explorer_hidden = docked_editor_shown
            && !self.no_file_picked(app)
            && self.project_sidebar_view.read(app, |view, _| {
                view.explorer_hidden() && view.explorer_can_hide()
            });
        // Review and the card grid stand alone like the browser page: they
        // take the explorer's and editor's room together, so switching to
        // them keeps the sidebar's width (and never grows it past the
        // explorer + editor width), and dragging its edge sizes the editor
        // side, leaving the explorer's width for when a file opens.
        let solo_page = right_panel_shown
            && explorer_shown
            && !dock_has_editor
            && !empty_editor_wanted
            && !start_empty
            && !self.work_item_tab_active;
        let wide_page = browser_page || solo_page;
        // The card grid (no tab open) can be narrowed on its own, down to
        // about the cards' width; it never grows past the tabbed width.
        let cards_page = solo_page && self.sidebar_open_tabs.is_empty();
        // The sidebar's column widths, inside the bounds their dividers keep.
        let sized = |state: &warpui::elements::ResizableStateHandle, min: f32, max_share: f32| {
            let size = state.lock().ok().map(|state| state.size()).unwrap_or(min);
            size.clamp(min, (dock_window_width * max_share).max(min))
        };
        let dock_tree_width = sized(&self.right_panel_state, MIN_RIGHT_PANEL_WIDTH, 0.5);
        let dock_editor_width = if dock_has_editor || wide_page {
            sized(
                &self.docked_editor_state,
                super::environment_panel::MIN_DOCKED_EDITOR_WIDTH,
                0.6,
            )
        } else {
            0.0
        };
        // Those are the person's widths; what is drawn also fits the window.
        let fit_dock = move |wished: super::dock_fit::Columns| {
            if dock_fills {
                super::dock_fit::Columns {
                    tree: super::dock_fit::expanded_tree(dock_room, wished.tree),
                    ..wished
                }
            } else if wide_page {
                super::dock_fit::single_page(dock_room, wished)
            } else {
                super::dock_fit::beside_panes(dock_room, wished)
            }
        };
        let super::dock_fit::Columns {
            tree: dock_tree_width,
            editor: dock_editor_width,
        } = fit_dock(super::dock_fit::Columns {
            tree: dock_tree_width,
            editor: dock_editor_width,
        });
        let dock_limit = super::dock_fit::limit(
            dock_room,
            if wide_page {
                super::environment_panel::MIN_DOCKED_EDITOR_WIDTH
            } else if dock_has_editor {
                MIN_RIGHT_PANEL_WIDTH + super::environment_panel::MIN_DOCKED_EDITOR_WIDTH
            } else {
                MIN_RIGHT_PANEL_WIDTH
            },
        );
        // The sidebar column's full width (plus its two 1pt dividers): the
        // floating Environment card anchors just left of it.
        let environment_float_right_inset = if cards_page {
            super::sidebar_cards_width::width(
                &self.sidebar_cards_state,
                dock_tree_width + dock_editor_width,
            )
            .min(dock_limit)
                + 2.0
        } else {
            dock_tree_width + dock_editor_width + 2.0
        };
        let mut work_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max);
        // With no pane open the right column would otherwise start at the
        // window's left edge. Keep a main area reserved on its left.
        let reserve_main = no_panes && editor_open;
        if reserve_main {
            work_row = work_row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
        }

        let environment_home =
            self.environment_page == super::environment_panel::EnvironmentPage::Home;
        if right_panel_shown {
            let right_panel_content: Box<dyn Element> = if environment_home {
                self.render_environment_home(app, &theme)
            } else if browser_page {
                match self.active_dock_browser() {
                    Some((_, browser)) => ChildView::new(&browser).finish(),
                    None => Empty::new().finish(),
                }
            } else {
                let sidebar = ChildView::new(&self.project_sidebar_view).finish();
                // A multi-repo workspace's history picks its repository from
                // a bar above the column. The changes list them all, and are
                // the panel's default mode.
                let history = self.project_sidebar_view.read(app, |view, _| {
                    view.git_panel_mode != Default::default()
                });
                let repo_bar = (self.environment_page
                    == super::environment_panel::EnvironmentPage::Changes
                    && history
                    && !self.sidebar_open_tabs.is_empty())
                .then(|| self.render_changes_repo_bar(&theme))
                .flatten();
                match repo_bar {
                    Some(bar) => Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                        .with_child(bar)
                        .with_child(Expanded::new(1.0, sidebar).finish())
                        .finish(),
                    None => sidebar,
                }
            };
            // The panes keep their right edge before every right column: a
            // plain line before the Environment overlay, a drag divider before
            // Files and Changes (see below).
            // The position marker goes inside the sizing below: around it, the
            // row can't see an `Expanded` and lays the page out unbounded.
            let right_column = SavePosition::new(
                Container::new(right_panel_content)
                    .with_background_color(theme.content_background())
                    .finish(),
                "workspace_right_panel",
            )
            .finish();
            let right_panel = if environment_home {
                // The summary keeps the creation overlay's measure, its
                // edge line included.
                ConstrainedBox::new(right_column)
                    .with_width(super::environment_panel::ENVIRONMENT_WIDTH - 1.0)
                    .finish()
            } else if browser_fills || (solo_page && dock_fills) {
                // Expanded, the page takes all the room there is.
                Expanded::new(1.0, right_column).finish()
            } else if cards_page {
                let full = dock_tree_width + dock_editor_width;
                ConstrainedBox::new(right_column)
                    .with_width(
                        (super::sidebar_cards_width::width(&self.sidebar_cards_state, full)
                            .min(dock_limit)
                            - 1.0)
                            .max(0.0),
                    )
                    .finish()
            } else if wide_page {
                // The page takes the explorer's and editor's room together.
                ConstrainedBox::new(right_column)
                    .with_width((dock_tree_width + dock_editor_width - 1.0).max(0.0))
                    .finish()
            } else {
                ConstrainedBox::new(right_column)
                    .with_width((dock_tree_width - 1.0).max(0.0))
                    .finish()
            };
            if environment_home {
                // A chat runs into the column without a line between them.
                let beside_chat = self
                    .tabs
                    .iter()
                    .any(|tab| tab.id == self.active_tab_id && tab.pane.is_chat());
                work_row = work_row.with_child(if beside_chat {
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(1.0)
                        .finish()
                } else {
                    dock_divider_line(&theme)
                });
            }
            if !environment_home {
                // The sidebar's outer edge widens the editor side (the
                // explorer keeps its width); with no editor it sizes the
                // explorer. Expanded, there is nothing to its left to take.
                let outer = if dock_fills {
                    dock_divider_line(&theme)
                } else {
                    let tree_state = self.right_panel_state.clone();
                    let editor_state = self.docked_editor_state.clone();
                    // The page widens like the editor side does.
                    let has_editor = dock_has_editor || wide_page;
                    let window_width = dock_window_width;
                    // The most the dragged column can take.
                    let outer_room = if has_editor {
                        dock_limit - dock_tree_width
                    } else {
                        dock_limit
                    };
                    let cards_state = cards_page.then(|| self.sidebar_cards_state.clone());
                    let full_width = dock_tree_width + dock_editor_width;
                    warpui::elements::DragResizeElement::with_axis(
                        self.dock_outer_drag.clone(),
                        dock_divider_line(&theme),
                        warpui::elements::DragResizeAxis::Horizontal,
                        move |delta, ctx, _app| {
                            if let Some(cards) = &cards_state {
                                super::sidebar_cards_width::drag(cards, full_width, delta);
                                ctx.notify();
                                return;
                            }
                            let (state, min, share) = if has_editor {
                                (
                                    &editor_state,
                                    super::environment_panel::MIN_DOCKED_EDITOR_WIDTH,
                                    0.6,
                                )
                            } else {
                                (&tree_state, MIN_RIGHT_PANEL_WIDTH, 0.5)
                            };
                            if let Ok(mut state) = state.lock() {
                                let max = (window_width * share).max(min);
                                // From the width on screen, which may be
                                // less than the one last asked for.
                                let size = state.size().clamp(min, max).min(outer_room.max(min));
                                let new =
                                    super::dock_fit::dragged(size, delta, min, max, outer_room);
                                if new != size {
                                    state.set_size(new);
                                }
                            }
                            ctx.notify();
                        },
                        None,
                    )
                    .with_hit_slop(3.0)
                    .finish()
                };
                work_row = work_row.with_child(outer);
            }
            if !explorer_hidden {
                work_row = work_row.with_child(right_panel);
            }
        }
        // An open file docks to the right of the Environment column, with
        // its own width; expanded, the column and editor take the main
        // panes' place together (explorer left, editor right).
        // With nothing open, the explorer still comes with its editor side:
        // an empty pane that says how to fill it.
        if dock_has_editor {
            let pane = if docked_editor_shown {
                self.render_editor_pane(&theme, ui, app, header_mouse_state)
            } else {
                super::environment_panel::render_empty_docked_editor(
                    &theme,
                    ui,
                    self.environment_page,
                )
            };
            // The line between explorer and editor sizes the explorer; the
            // editor gives up (or takes back) what the explorer takes, so
            // the sidebar keeps its width.
            let tree_state = self.right_panel_state.clone();
            let editor_state = self.docked_editor_state.clone();
            let window_width = dock_window_width;
            let fills = editor_fills;
            let divider = warpui::elements::DragResizeElement::with_axis(
                self.dock_inner_drag.clone(),
                dock_divider_line(&theme),
                warpui::elements::DragResizeAxis::Horizontal,
                move |delta, ctx, _app| {
                    let tree_max = (window_width * 0.5).max(MIN_RIGHT_PANEL_WIDTH);
                    let editor_min = super::environment_panel::MIN_DOCKED_EDITOR_WIDTH;
                    let editor_max = (window_width * 0.6).max(editor_min);
                    let (Ok(mut tree), Ok(mut editor)) = (tree_state.lock(), editor_state.lock())
                    else {
                        return;
                    };
                    let super::dock_fit::Columns { tree: t, editor: e } =
                        fit_dock(super::dock_fit::Columns {
                            tree: tree.size().clamp(MIN_RIGHT_PANEL_WIDTH, tree_max),
                            editor: editor.size().clamp(editor_min, editor_max),
                        });
                    let tree_max = if fills {
                        super::dock_fit::expanded_tree(dock_room, tree_max)
                    } else {
                        tree_max
                    };
                    let (lo, hi) = if fills {
                        (MIN_RIGHT_PANEL_WIDTH - t, tree_max - t)
                    } else {
                        (
                            (MIN_RIGHT_PANEL_WIDTH - t).max(e - editor_max),
                            (tree_max - t).min(e - editor_min),
                        )
                    };
                    let d = if lo <= hi { delta.clamp(lo, hi) } else { 0.0 };
                    if d == 0.0 {
                        return;
                    }
                    tree.set_size(t + d);
                    if !fills {
                        editor.set_size(e - d);
                    }
                    drop((tree, editor));
                    ctx.notify();
                },
                None,
            )
            .with_hit_slop(3.0)
            .finish();
            let editor = Container::new(pane)
                .with_background_color(theme.content_background())
                .finish();
            if !explorer_hidden {
                work_row = work_row.with_child(divider);
            }
            work_row = work_row.with_child(if reserve_main {
                let explorer = if explorer_hidden { dock_tree_width } else { 0.0 };
                ConstrainedBox::new(editor)
                    .with_width(dock_editor_width + explorer)
                    .finish()
            } else {
                Expanded::new(1.0, editor).finish()
            });
        }

        // The Environment overlay keeps the full-width top bar; only the
        // sidebar (Files, Changes) cuts it in two.
        let main_area: Box<dyn Element> = if right_panel_shown && !environment_home {
            let dock_width = if environment_home {
                super::environment_panel::ENVIRONMENT_WIDTH
            } else if cards_page && !dock_fills {
                super::sidebar_cards_width::width(
                    &self.sidebar_cards_state,
                    dock_tree_width + dock_editor_width,
                )
                .min(dock_limit)
            } else {
                dock_tree_width + dock_editor_width
            };
            // Files | Search (or Changes | Review) move up into the top bar,
            // straight over the column they switch.
            let leading = (!environment_home).then(|| {
                let tree_width = dock_tree_width;
                // The open tabs in strip order, and the active one: the
                // workspace view owns the list (see `sidebar_open_tabs`).
                let open_tabs = super::project_sidebar::ordered_open_tabs(
                    &self.sidebar_open_tabs,
                    &crate::settings::AppSettings::global().sidebar_tab_order,
                );
                let active_sidebar_tab = self.sidebar_open_tabs.active;
                let tabs = self.project_sidebar_view.read(app, |view, app| {
                    let tabs = super::project_sidebar::render_sidebar_tab_row(
                        &open_tabs,
                        active_sidebar_tab,
                        view.changed_file_count(app),
                        self.workspace_view_id,
                        ui,
                        &theme,
                        &view.sidebar_tab_mouse_states,
                        &view.sidebar_tab_drag_states,
                        HEADER_BAR_HEIGHT,
                    );
                    let clear = warpui::color::ColorU::new(0, 0, 0, 0);
                    let tabs = warpui::elements::ClippedScrollable::horizontal(
                        self.sidebar_tab_strip_scroll.clone(),
                        tabs,
                        warpui::elements::ScrollbarWidth::None,
                        clear.into(),
                        clear.into(),
                        clear.into(),
                    )
                    .with_overlayed_scrollbar()
                    .finish();
                    let add_mouse = view
                        .sidebar_tab_mouse_states
                        .borrow_mut()
                        .entry("sidebar_tab_add".to_string())
                        .or_default()
                        .clone();
                    let add = super::project_sidebar::render_sidebar_add_tab_button(
                        &theme,
                        self.workspace_view_id,
                        add_mouse,
                    );
                    // The `+` sits outside the chips' scroll state, right
                    // after them while there is room and pinned just before
                    // the expand button when they overflow — the header
                    // workspace tabs' add button, in the sidebar strip.
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(6.0)
                        .with_child(Shrinkable::new(1.0, tabs).finish())
                        .with_child(
                            SavePosition::new(
                                add,
                                super::project_sidebar::SIDEBAR_ADD_TAB_POSITION,
                            )
                            .finish(),
                        )
                        .finish()
                });
                (tabs, tree_width)
            });
            let dock_header = header::render_dock_segment(
                ui,
                &self.theme,
                self.workspace_view_id,
                header_mouse_state,
                leading,
                Some(self.editor_expanded),
                window_maximized,
                if dock_fills && !(self.left_panel_visible && !settings_active) {
                    header_inset
                } else {
                    0.0
                },
            );
            let dock = Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(dock_header)
                .with_child(Shrinkable::new(1.0, work_row.finish()).finish())
                .finish();
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max);
            if dock_fills {
                // Expanded: the sidebar takes the whole width, header too.
                row = row.with_child(Expanded::new(1.0, dock).finish());
            } else {
                let left = Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_child(header_row)
                    .with_child(Shrinkable::new(1.0, terminal_column).finish())
                    .finish();
                row = row
                    .with_child(Shrinkable::new(1.0, left).finish())
                    .with_child(ConstrainedBox::new(dock).with_width(dock_width).finish());
            }
            row.finish()
        } else {
            // Full-width top bar; below it the panes and, when shown, the
            // Environment overlay column beside them.
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max);
            if !dock_fills {
                row = row.with_child(Shrinkable::new(1.0, terminal_column).finish());
            }
            if dock_fills {
                row = row.with_child(Expanded::new(1.0, work_row.finish()).finish());
            } else if right_panel_shown {
                row = row.with_child(
                    ConstrainedBox::new(work_row.finish())
                        .with_width(super::environment_panel::ENVIRONMENT_WIDTH)
                        .finish(),
                );
            }
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_main_axis_size(MainAxisSize::Max)
                .with_child(header_row)
                .with_child(Shrinkable::new(1.0, row.finish()).finish())
                .finish()
        };
        panels_row = panels_row.with_child(Shrinkable::new(1.0, main_area).finish());

        let body = self.render_agentic_or_dev_body(app, &theme, ui, active_layout, panels_row);

        let is_develop = matches!(active_layout, BuiltInLayout::Develop);
        let mut workspace_column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max);
        if !is_develop {
            // Agentic full-screen layouts have no side columns: a single
            // strip carries the navbar segments (toggle and center controls).
            let mut strip = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
            if self.left_panel_visible {
                strip = strip.with_child(header::render_left_segment(
                    ui,
                    &self.theme,
                    chrome_inset::header_left_padding(app, self.window_id),
                    self.workspace_view_id,
                    nav_state,
                    header_mouse_state,
                ));
            }
            strip = strip.with_child(
                Shrinkable::new(
                    1.0,
                    header::render_center_segment(
                        ui,
                        &self.theme,
                        self.workspace_view_id,
                        self.left_panel_visible,
                        nav_state,
                        chrome_inset::header_left_padding(app, self.window_id),
                        !settings_active,
                        header_mouse_state,
                        self.account_logged_in_cache,
                        self.open_attention_entries().len(),
                        self.unread_automation_results(app),
                        self.attention_bell_open,
                        window_maximized,
                        right_panel_shown,
                        start_empty,
                        // No open panes means no workspace: hide the
                        // workspace tabs and their add button too.
                        if !self.workspace_tab_header_visible() {
                            None
                        } else {
                            Some(self.render_workspace_tab_strip(app, &theme))
                        },
                        self.header_pills(app, &self.theme, settings_active || start_empty),
                        None,
                        self.project_start_visible
                            .then_some(self.prompt_environment_open),
                        false,
                        self.environment_page == super::environment_panel::EnvironmentPage::Home,
                        self.environment_float_visible(),
                    ),
                )
                .finish(),
            );
            workspace_column = workspace_column.with_child(strip.finish());
        }
        workspace_column = workspace_column.with_child(body);

        // `theme.background` is translucent for background-image themes, so this
        // fill reveals the image (painted behind, below). Opaque chrome that uses
        // blended surface colors (sidebars, popovers, menus) covers it.
        // The 1pt ring of workspace padding takes the shell (rail) tone, so
        // the rail, header and bottom tray meet with no dark seam; the body
        // colour stays inside, in the gaps between panes.
        // In whole-window glass the shell is clear: keep the single body
        // coat on the outer box only, so the inside isn't coated twice.
        let shell = self.theme.app_rail_background();
        let (shell_ring, inner_fill) = if shell.a == 0 {
            (
                self.theme.window_background(),
                warpui::color::ColorU::transparent_black(),
            )
        } else {
            (shell, self.theme.window_background())
        };
        let workspace_fill = Container::new(
            Container::new(workspace_column.finish())
                .with_background_color(inner_fill)
                .finish(),
        )
        .with_uniform_padding(if settings_active {
            0.0
        } else {
            WORKSPACE_PADDING
        })
        .with_background_color(shell_ring)
        .finish();

        // The always-visible bottom tray, under everything: the panels
        // above keep their straight right borders down to its top edge,
        // and the tray's curved corner continues the rail's edge.
        let root_column: Box<dyn Element> = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_main_axis_size(MainAxisSize::Max)
            .with_child(Shrinkable::new(1.0, workspace_fill).finish())
            .with_child(status_tray)
            .finish();

        // Theme background image (Warp themes): opaque base + image behind the
        // whole window body AND the bottom tray, so the tray sits on the same
        // backdrop as everything else (never on the bare desktop).
        let root_inner: Box<dyn Element> = match crate::theme::Theme::bg_image_for(theme.id) {
            Some(bg) => {
                let opaque_base = Container::new(Empty::new().finish())
                    .with_background_color(warpui::color::ColorU::new(
                        self.theme.background.r,
                        self.theme.background.g,
                        self.theme.background.b,
                        255,
                    ))
                    .finish();
                // `Original` (GPU scales the texture to cover) instead of `BySize`
                // — the latter resizes the multi-MB source image on the UI thread
                // the first time, which froze the app until it finished.
                let image = warpui::elements::Image::new(
                    bg.asset_source(),
                    warpui::elements::CacheOption::Original,
                )
                .cover()
                // Use the theme's DESIGNED opacity. Warp tunes this per image so
                // its foreground text stays readable — e.g. `winter` ships 47 and
                // `snowy` 20 precisely so the bright snow doesn't wash out their
                // dark/gray text. A previous `.max(0.7)` floor overrode that and
                // forced every image to ≥70%, which crushed contrast (bright
                // images swallowed the text). The opaque base + this opacity give
                // a uniform, readable background; the workspace fill above adds a
                // further tint toward the theme colour for extra contrast.
                .with_opacity((bg.opacity as f32 / 100.0).clamp(0.0, 1.0))
                .finish();
                Box::new(
                    Stack::new()
                        .with_child(opaque_base)
                        .with_child(image)
                        .with_child(root_column),
                )
            }
            None => root_column,
        };

        let root_inner = self.render_ports_sheet_overlay(app, &theme, ui, root_inner);

        self.wrap_workspace_events(
            app,
            ui,
            root_inner,
            new_tab_menu_open,
            environment_float_right_inset,
        )
    }
}

/// Position tag of the main panes' area.
pub(crate) const PANE_AREA_TAG: &str = "workspace_pane_area";

impl WorkspaceView {
    /// Automation results nobody has opened yet, for the bell's badge.
    fn unread_automation_results(&self, app: &AppContext) -> usize {
        #[cfg(not(target_family = "wasm"))]
        {
            use warpui::SingletonEntity;
            crate::automations::AutomationRuntime::handle(app)
                .read(app, |runtime, _| runtime.unread_results())
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = app;
            0
        }
    }

    /// The header pill for the active workspace: the issue it was started
    /// from (none on the web viewer).
    fn header_pills(
        &self,
        app: &AppContext,
        theme: &Theme,
        hidden: bool,
    ) -> Option<Box<dyn Element>> {
        if hidden {
            return None;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let _ = app;
            return self.render_linked_issue_pill(theme);
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (app, theme);
            None
        }
    }
}

/// A one-point sidebar edge in the border colour; dividers wrap it to drag.
fn dock_divider_line(theme: &Theme) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(theme.border())
            .finish(),
    )
    .with_width(1.0)
    .finish()
}
