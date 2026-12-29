//! Pane and split management methods for workspace tabs.
//!
//! Responsible for: active pane sync, split mutations, pane titles/colors,
//! editor pane management, left panel sync.
//! Blocks here are impl WorkspaceView: same type, same behavior.
use crate::workspace::ErrorNotice;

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
use super::view::PaneTab;
use super::view::WorkspaceView;

mod tabs_panes_refresh;
pub(crate) use tabs_panes_refresh::*;

/// How long bursts of pane events are gathered into one sidebar sync or
/// session save: about one frame, so the result looks immediate.
const PANE_EVENT_COALESCE: Duration = Duration::from_millis(16);

impl WorkspaceView {
    /// The folder of the active workspace (top-level workspace tab). Grouped
    /// workspace records in `self.workspaces` carry its root.
    pub(crate) fn active_workspace_root(&self) -> Option<PathBuf> {
        self.workspaces
            .iter()
            .find(|workspace| workspace.tab_ids.contains(&self.active_workspace_tab_id))
            .map(|workspace| workspace.root.clone())
    }

    /// Project panes retain their root; standalone terminals follow the shell's CWD.
    pub(crate) fn sidebar_context_root(&self, ctx: &ViewContext<Self>) -> Option<PathBuf> {
        if self.project_start_visible {
            return self.selected_project_root().filter(|root| root.is_dir());
        }
        // The right sidebar belongs to the workspace, not to the active tab:
        // pin its context to the workspace's own folder so selecting another
        // tab (or `cd` inside one) never re-roots Files, Search or Source
        // Control.
        if let Some(root) = self
            .active_workspace_root()
            .filter(|root| crate::remote_fs::is_remote(root) || root.is_dir())
        {
            return Some(root);
        }
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == self.active_tab_id) {
            return match &tab.pane {
                WorkspacePane::Terminal(_) => tab
                    .project_root
                    .clone()
                    .or_else(|| Some(tab.pane.cwd(ctx)))
                    .filter(|root| root.is_dir()),
                // These stay scoped to the project they were opened in.
                WorkspacePane::Browser(_) | WorkspacePane::Chat(_) => {
                    tab.project_root.clone().filter(|root| root.is_dir())
                }
                WorkspacePane::Settings(_) => None,
            };
        }
        self.selected_project_root().filter(|root| root.is_dir())
    }

    /// Warm the background git cache for every visible tab's checkout, so
    /// `refresh_all_tab_titles` (cache-only, never git on the UI thread)
    /// rarely renders a tab without its branch suffix. Fire-and-forget:
    /// `refresh_worktree_git_status` dedups inflight roots, and completions
    /// re-sync titles via `on_branch_changed` / `sync_left_panel`.
    pub(crate) fn ensure_tab_branch_cache(&self, ctx: &mut ViewContext<Self>) {
        let mut missing: Vec<std::path::PathBuf> = Vec::new();
        for tab in &self.tabs {
            let Some(root) = tab.project_root.as_ref() else {
                continue;
            };
            let known = |key: &std::path::PathBuf| {
                self.worktree_git_cache.contains_key(key)
                    && !self.worktree_git_remembered.contains(key)
            };
            if known(root) {
                continue;
            }
            let canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
            if known(&canonical)
                || self.worktree_git_inflight.borrow().contains(&canonical)
                || missing.contains(&canonical)
            {
                continue;
            }
            missing.push(canonical);
        }
        for root in missing {
            self.refresh_worktree_git_status(root, ctx);
        }
    }

    pub(crate) fn update_active_pane(&mut self, ctx: &mut ViewContext<Self>) {
        self.update_active_pane_with_focus(true, ctx);
    }

    /// A browser pane's split button follows the same rule as a terminal
    /// pane's header: the opposite of the split it sits in (stacked inside a
    /// side-by-side split and vice versa), side by side when alone.
    pub(crate) fn sync_browser_split_icons(&self, ctx: &mut ViewContext<Self>) {
        let browsers: Vec<(ViewHandle<crate::browser::BrowserView>, bool)> = self
            .tabs
            .iter()
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) => {
                    let vertical = self
                        .split_tree
                        .as_ref()
                        .and_then(|layout| layout.parent_direction(tab.id))
                        == Some(SplitDirection::Horizontal);
                    Some((browser.clone(), vertical))
                }
                _ => None,
            })
            .collect();
        for (browser, vertical) in browsers {
            ctx.update_view(&browser, |view, view_ctx| {
                view.set_split_vertical(vertical, view_ctx)
            });
        }
    }

    /// A native focus event updates context without queuing another focus
    /// request, which could keep two panes redirecting each other forever.
    pub(crate) fn update_active_pane_with_focus(
        &mut self,
        take_focus: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        // Warm branch data for the tab being switched to (and its strip
        // neighbours) before titles render, so a brand-new checkout still
        // gets its suffix as soon as the background query lands.
        self.ensure_tab_branch_cache(ctx);
        if let Some(color) = self.workspace_accent() {
            let theme = self.workspace_theme();
            for tab in &mut self.tabs {
                if tab.color != Some(color) {
                    tab.color = Some(color);
                    tab.pane.set_theme(theme, ctx);
                }
            }
        }
        self.sync_browser_split_icons(ctx);
        // Focusing a terminal pane always releases editor focus with it.
        self.editor_pane_focused = false;
        let active = self.tabs.iter().find(|t| t.id == self.active_tab_id);
        let Some(tab) = active else {
            return;
        };
        let pane_id = tab.pane.id();
        let workspace_context_root = self.sidebar_context_root(ctx);
        let git_owner = self.git_terminal_for(tab).and_then(|(owner_id, handle)| {
            let owner = self.tabs.iter().find(|other| other.id == owner_id)?;
            Some((owner.project_root.clone(), handle))
        });
        let (terminal_view_id, git_model, git_cwd) = match git_owner {
            Some((project_root, handle)) => {
                let status_model = handle.read(ctx, |view, _| view.git_repo_status());
                let cwd = project_root
                    .unwrap_or_else(|| status_model.read(ctx, |model, _| model.cwd.clone()));
                let root = super::project_sidebar::find_git_root(&cwd).unwrap_or(cwd);
                (Some(handle.id()), Some(status_model), Some(root))
            }
            None => (None, None, None),
        };
        // A workspace of several repositories shows the picked one, never
        // the terminal's folder.
        let (terminal_view_id, git_model, git_cwd) = match self.member_panel() {
            Some((model, root)) => (None, model, Some(root)),
            None => (terminal_view_id, git_model, git_cwd),
        };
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
        self.active_pane_id = Some(pane_id);
        if take_focus {
            tab.pane.focus(ctx);
        }
        self.sync_pane_activity(ctx);
        // Viewing a pane marks its agent completion seen, clearing a review
        // dot on the next sync. Only re-sync when something was actually
        // marked, so focus moves stay cheap.
        let seen_marked = self.mark_pane_seen(tab.pane.pane_uuid(ctx));
        if seen_marked {
            self.sync_left_panel(ctx);
        }

        refresh_sidebar_projects(self, ctx);
        apply_sidebar_visibility(self, ctx);
        let psv = self.project_sidebar_view.clone();
        ctx.update_view(&psv, |sidebar, sidebar_ctx| {
            sidebar.refresh_workspace_context(workspace_context_root, sidebar_ctx);
            sidebar_ctx.notify();
        });
        self.sync_window_title(ctx);
        ctx.notify();
    }

    /// Keep expensive visual work attached only to panes that are on screen.
    /// A split group is fully visible; otherwise only the selected tab is.
    pub(crate) fn sync_pane_activity(&self, ctx: &mut ViewContext<Self>) {
        let visible_split = self
            .split_tree
            .as_ref()
            .filter(|group| group.contains(self.active_tab_id));
        for tab in &self.tabs {
            let visible = !self.project_start_visible
                && visible_split
                    .map(|group| group.contains(tab.id))
                    .unwrap_or(tab.id == self.active_tab_id);
            tab.pane.set_workspace_active(visible, ctx);
        }
        for surface in &self.parked_workspace_tabs {
            if surface.id != self.active_workspace_tab_id {
                for tab in &surface.panes {
                    tab.pane.set_workspace_active(false, ctx);
                }
            }
        }
        for tab in &self.document_terminals {
            let visible = !self.project_start_visible
                && self.document_terminal_visible
                && (self.document_terminal_active_id == Some(tab.id)
                    || self.document_terminal_split_id == Some(tab.id));
            tab.pane.set_workspace_active(visible, ctx);
        }
    }

    /// Set the native window title so this window has a meaningful, live entry in
    /// the macOS Dock's open-windows list (and the Window menu).
    pub(crate) fn sync_window_title(&self, ctx: &mut ViewContext<Self>) {
        let title = self
            .tabs
            .iter()
            .find(|t| t.id == self.active_tab_id)
            .map(|tab| self.window_title_for_tab(tab, ctx))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_SESSION_TITLE.to_string());
        // Dev windows carry the edition name so the Dock and Window menu
        // distinguish them from the installed app; Release is unchanged.
        let title = super::title::window_title(&title);
        let window_id = ctx.window_id();
        ctx.windows().set_window_title(window_id, &title);
    }

    /// Project windows identify the main project and its worktree. Tabs keep
    /// their own task labels; non-project windows retain the terminal title.
    pub(crate) fn window_title_for_tab(&self, tab: &PaneTab, app: &AppContext) -> String {
        if tab.pane.is_settings() {
            return crate::i18n::translate("workspace.panel_tabs.settings", "Settings").to_string();
        }
        if let Some(root) = tab.project_root.as_ref() {
            let main =
                super::project_naming::worktree_main_checkout(root).unwrap_or_else(|| root.clone());
            let project = super::project_naming::worktree_project_name(&main);
            if main != *root {
                let worktree = super::project_naming::linked_worktree_branch(root)
                    .or_else(|| {
                        root.file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| crate::i18n::translate("workspace.tabs_panes.worktree", "Worktree").to_string());
                return format!("{project} · {worktree}");
            }
            return project;
        }
        if let Some(label) = tab.custom_label.as_deref() {
            if !label.trim().is_empty() {
                return label.to_string();
            }
        }
        // Just the current folder's name (e.g. "dragent"), not the full path;
        // "~" when sitting in the home directory.
        let cwd = tab.pane.cwd(app);
        let dir = if dirs::home_dir().is_some_and(|home| home == cwd) {
            "~".to_string()
        } else {
            cwd.file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "~".to_string())
        };
        // First token of the running command (e.g. "cargo" from "cargo build").
        let running_cmd = tab
            .pane
            .last_command(app)
            .filter(|_| tab.pane.is_running(app))
            .and_then(|c| c.split_whitespace().next().map(str::to_string))
            .filter(|c| !c.is_empty());
        match running_cmd {
            Some(cmd) => format!("{dir} — {cmd}"),
            None => dir,
        }
    }

    pub(crate) fn run_on_active_terminal(
        &self,
        ctx: &mut ViewContext<Self>,
        f: impl FnOnce(&ViewHandle<TerminalView>, &mut ViewContext<Self>),
    ) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == self.active_tab_id) else {
            return;
        };
        let WorkspacePane::Terminal(pane) = &tab.pane else {
            return;
        };
        f(pane, ctx);
    }

    /// Like [`Self::run_on_active_terminal`], for Source Control actions:
    /// while a browser is active they act on the terminal whose repository
    /// the panel shows (see `git_terminal_for`).
    pub(crate) fn run_on_git_terminal(
        &self,
        ctx: &mut ViewContext<Self>,
        f: impl FnOnce(&ViewHandle<TerminalView>, &mut ViewContext<Self>),
    ) {
        let Some(tab) = self.tabs.iter().find(|t| t.id == self.active_tab_id) else {
            return;
        };
        if let Some((_, pane)) = self.git_terminal_for(tab) {
            f(&pane, ctx);
        }
    }

    pub(crate) fn split_mouse_state(
        states: &RefCell<HashMap<usize, MouseStateHandle>>,
        tab_id: usize,
    ) -> MouseStateHandle {
        states
            .borrow_mut()
            .entry(tab_id)
            .or_insert_with(MouseStateHandle::default)
            .clone()
    }

    pub(crate) fn dissolve_split_if_needed(&mut self) {
        if let Some(layout) = &self.split_tree {
            if layout.pane_count() <= 1 {
                // The survivor returns to the sidebar: a dissolved split
                // must never strand its last tab invisible.
                let survivor = layout.panes().into_iter().next();
                self.split_tree = None;
                self.prune_split_handles();
                if let Some(id) = survivor {
                    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
                        tab.hidden_from_sidebar = false;
                    }
                }
            }
        }
        // The editor docks in the Environment column, outside the split
        // tree: a split dissolving leaves it open.
    }

    pub(crate) fn remove_tab_from_split(&mut self, tab_id: usize) {
        if let Some(layout) = &mut self.split_tree {
            layout.close_pane(tab_id);
        }
        self.dissolve_split_if_needed();
    }

    /// Drop divider drag state for splits that no longer exist. Weights
    /// live in the tree; handles are transient interaction state.
    pub(crate) fn prune_split_handles(&mut self) {
        let live: std::collections::HashSet<(SplitId, usize)> = self
            .split_tree
            .as_ref()
            .map(|layout| {
                let mut out = std::collections::HashSet::new();
                fn walk(node: &LayoutNode, out: &mut std::collections::HashSet<(SplitId, usize)>) {
                    if let LayoutNode::Split { id, children, .. } = node {
                        for idx in 0..children.len().saturating_sub(1) {
                            out.insert((*id, idx));
                        }
                        for child in children {
                            walk(child, out);
                        }
                    }
                }
                walk(layout.root(), &mut out);
                out
            })
            .unwrap_or_default();
        self.split_drag_handles
            .borrow_mut()
            .retain(|key, _| live.contains(key));
    }

    /// The layout tree stripped for persistence: the editor pane is a
    /// runtime overlay (rebuilt from restored documents), so it never
    /// reaches storage. `None` when nothing splittable remains.
    pub(crate) fn layout_for_save(&self) -> Option<PaneLayout> {
        Self::layout_for_save_of(self.split_tree.as_ref())
    }

    pub(crate) fn layout_for_save_of(layout: Option<&PaneLayout>) -> Option<PaneLayout> {
        let layout = layout?;
        if !layout.contains(EDITOR_PANE_ID) {
            return Some(layout.clone());
        }
        if layout.pane_count() <= 2 {
            return None;
        }
        let mut stripped = layout.clone();
        stripped.close_pane(EDITOR_PANE_ID);
        if stripped.pane_count() <= 1 {
            None
        } else {
            Some(stripped)
        }
    }

    pub(crate) fn editor_pane_in_layout(&self) -> bool {
        self.split_tree
            .as_ref()
            .is_some_and(|layout| layout.contains(EDITOR_PANE_ID))
    }

    /// Ensure the editor has its own pane beside the active terminal
    /// instead of replacing it. Idempotent; no-ops when the active tab is
    /// missing from the tab list.
    pub(crate) fn ensure_editor_pane(&mut self) {
        // The editor docks to the right of the explorer in the Environment
        // column; it never takes a pane in the split tree. A layout from
        // before that (or a restored one) gives its editor pane back.
        if !self.editor_pane_in_layout() {
            return;
        }
        if let Some(layout) = &mut self.split_tree {
            if layout.pane_count() <= 1 {
                self.split_tree = None;
            } else {
                layout.close_pane(EDITOR_PANE_ID);
            }
        }
        self.dissolve_split_if_needed();
        self.prune_split_handles();
    }

    /// Show the document surface: flag it visible and ensure it owns a
    /// pane beside the active terminal instead of replacing it. Focus
    /// follows the editor (the file open was an explicit request to see
    /// it). All `document_center_open = true` sites route through here.
    pub(crate) fn show_document_center(&mut self, ctx: &mut ViewContext<Self>) {
        if std::mem::take(&mut self.project_start_visible) {
            // The panes behind the start screen are on screen again.
            self.sync_pane_activity(ctx);
        }
        self.document_center_open = true;
        // The editor shows with its explorer: a file opened from anywhere
        // else (an agent's link, a diff card) brings the column to Files.
        if self.environment_page == super::environment_panel::EnvironmentPage::Home {
            self.overlay_before_sidebar = self.right_panel_visible;
            let tab = self
                .project_sidebar_view
                .read(ctx, |view, _| view.sidebar_tab);
            self.environment_page = super::environment_panel::EnvironmentPage::for_tab(tab);
        }
        // An editor never sits beside the empty card grid: it comes with the
        // Files explorer when no sidebar tab is open.
        if self.sidebar_open_tabs.is_empty() {
            self.sidebar_open_tabs
                .open_tab(super::project_sidebar::SidebarTab::Files);
            self.sync_sidebar_open_tabs(ctx);
        }
        self.right_panel_visible = true;
        self.right_panel_user_closed = false;
        self.ensure_editor_pane();
        self.editor_pane_focused = true;
    }

    /// Close the editor pane without touching any terminal. The layout
    /// dissolves when nothing splittable remains.
    pub(crate) fn remove_editor_pane(&mut self) {
        if let Some(layout) = &mut self.split_tree {
            layout.close_pane(EDITOR_PANE_ID);
        }
        self.editor_pane_focused = false;
        self.dissolve_split_if_needed();
        self.document_center_open = false;
    }

    /// split-tab split: create a new tab and show it beside or below the active tab.
    /// Split a specific tab (not necessarily the active one): point the
    /// active tab at it, then divide its pane. Deliberately NOT the full
    /// card-click selection path — splitting must not swap workspace work
    /// state, open work surfaces, or save sessions on the way through;
    /// `split_tab` performs its own switch for the new tab.
    pub(crate) fn split_specific_tab(
        &mut self,
        tab_id: usize,
        direction: SplitDirection,
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.tabs.iter().any(|tab| tab.id == tab_id) {
            return;
        }
        self.active_tab_id = tab_id;
        // A pane-specific header action must always divide that terminal,
        // even if the editor was the previously focused pane.
        self.editor_pane_focused = false;
        self.split_tab(direction, ctx);
    }

    /// The main panes' width as last drawn.
    pub(crate) fn pane_area_width(&self, ctx: &ViewContext<Self>) -> Option<f32> {
        ctx.element_position_by_id(super::view_render::PANE_AREA_TAG)
            .map(|area| area.width())
            .filter(|width| *width > 0.0)
    }

    /// Whether `layout` (the split as it would be) keeps every side-by-side
    /// pane at least [`MIN_PANE_WIDTH`] wide in the panes' area.
    pub(crate) fn layout_fits(&self, layout: &PaneLayout, ctx: &ViewContext<Self>) -> bool {
        let Some(width) = self.pane_area_width(ctx) else {
            return true;
        };
        let layout = layout.without_editor();
        layout.is_none_or(|layout| layout.min_width(MIN_PANE_WIDTH) <= width + 0.5)
    }

    /// Whether splitting `target` with a new pane on `side` still fits.
    pub(crate) fn split_fits(
        &self,
        target: usize,
        side: SplitSide,
        ctx: &ViewContext<Self>,
    ) -> bool {
        if side.direction() == SplitDirection::Vertical {
            return true;
        }
        let mut layout = match &self.split_tree {
            Some(layout) if layout.contains(target) => layout.clone(),
            _ => PaneLayout::new(target),
        };
        layout.split_pane(target, usize::MAX - 1, side);
        self.layout_fits(&layout, ctx)
    }

    /// Tell the person a side-by-side split has no room.
    pub(crate) fn refuse_split(&mut self, ctx: &mut ViewContext<Self>) {
        self.show_error_notice(
            ErrorNotice::SplitPane,
            crate::i18n::translate_fmt("workspace.tabs_panes.not-enough-room", "Not enough room to split side by side: each pane needs at least {width} pt. Widen the window, close a pane or split below instead.", &[("width", &(MIN_PANE_WIDTH as u32).to_string())]),
            ctx,
        );
    }

    pub(crate) fn split_tab(&mut self, direction: SplitDirection, ctx: &mut ViewContext<Self>) {
        let current_tab_id = self.active_tab_id;
        let has_active_terminal = self.tabs.iter().any(|tab| tab.id == current_tab_id);
        let split_target_id = if self.editor_pane_focused && self.editor_pane_in_layout() {
            EDITOR_PANE_ID
        } else if has_active_terminal {
            current_tab_id
        } else if self.editor_pane_in_layout() {
            EDITOR_PANE_ID
        } else {
            return;
        };
        // Side by side, every pane must keep the minimum pane width: a
        // pane squeezed narrower used to collapse and abort the app.
        let new_side = match direction {
            SplitDirection::Horizontal => SplitSide::Right,
            SplitDirection::Vertical => SplitSide::Down,
        };
        if !self.split_fits(split_target_id, new_side, ctx) {
            self.refuse_split(ctx);
            return;
        }
        // A split is another view of the same workspace, so it must inherit the
        // active terminal's live directory rather than starting at the home/root
        // directory. This also works after `cd` because pane.cwd() reflects the
        // shell hook state, not the directory from when the tab was created.
        let split_cwd = self
            .tabs
            .iter()
            .find(|tab| tab.id == current_tab_id)
            .map(|tab| tab.pane.cwd(ctx))
            .filter(|cwd| cwd.is_dir())
            .or_else(|| self.document_owner_root.clone())
            .or_else(|| self.selected_project_root())
            .unwrap_or_else(default_pane_cwd);
        // A tab outside any project splits into another one outside it.
        let split_project_root = match self.tabs.iter().find(|tab| tab.id == current_tab_id) {
            Some(tab) => tab.project_root.clone(),
            None => self
                .document_owner_root
                .clone()
                .or_else(|| self.selected_project_root()),
        };
        let mut new_tab = self.create_tab_with_cwd(ctx, None, None, split_cwd, split_project_root);
        // Split panes live in the mosaic, not the sidebar: a card per split
        // would duplicate every division.
        new_tab.hidden_from_sidebar = true;
        let new_tab_id = new_tab.id;
        self.tabs.push(new_tab);

        // The new pane opens after the target in the requested orientation:
        // Horizontal splits read left-to-right, vertical top-to-bottom.
        let side = match direction {
            SplitDirection::Horizontal => SplitSide::Right,
            SplitDirection::Vertical => SplitSide::Down,
        };
        match &mut self.split_tree {
            None => {
                let mut layout = PaneLayout::new(split_target_id);
                layout.split_pane(split_target_id, new_tab_id, side);
                layout.focus(new_tab_id);
                self.split_tree = Some(layout);
            }
            Some(layout) => {
                // Divide the target pane in place: the rest of the tree
                // keeps its arrangement while the new pane takes half of
                // the target pane's share.
                layout.split_pane(split_target_id, new_tab_id, side);
            }
        }
        self.prune_split_handles();

        self.active_tab_id = new_tab_id;
        self.switch_workspace_work_for_tab(new_tab_id, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            lp.sidebar_menu_tab_id = None;
            lp_ctx.notify();
        });
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    /// Place an EXISTING tab's session into a split at `target`'s `side` edge — a
    /// reparent, not a fresh shell. `src` keeps its tab id, so its persistence /
    /// focus subscription stays valid; we only change which tabs the split group
    /// shows together. Drops join same-orientation splits or wrap the target
    /// in a nested split (never flattened).
    pub(crate) fn move_tab_into_split(
        &mut self,
        src: usize,
        target: usize,
        side: DropSide,
        ctx: &mut ViewContext<Self>,
    ) {
        self.drag_in_progress = false;
        let both_exist =
            self.tabs.iter().any(|t| t.id == src) && self.tabs.iter().any(|t| t.id == target);
        if src == target || !both_exist {
            ctx.notify();
            return;
        }

        // Drop edges map to orientations directly now: Left/Right split
        // horizontally (side-by-side), Top/Bottom vertically (stacked).
        let side = match side {
            DropSide::Left => SplitSide::Left,
            DropSide::Right => SplitSide::Right,
            DropSide::Top => SplitSide::Up,
            DropSide::Bottom => SplitSide::Down,
        };

        // Dropped beside another pane, every pane must keep its minimum width.
        let mut trial = self
            .split_tree
            .clone()
            .unwrap_or_else(|| PaneLayout::new(target));
        if self.split_tree.is_none() {
            trial = PaneLayout::new(target);
            trial.split_pane(target, src, side);
        } else {
            trial.move_pane_oriented(src, target, side);
        }
        if !self.layout_fits(&trial, ctx) {
            self.refuse_split(ctx);
            ctx.notify();
            return;
        }
        if self.split_tree.is_none() {
            let (first, second) = if side.before() {
                (src, target)
            } else {
                (target, src)
            };
            let mut layout = PaneLayout::new(first);
            layout.split_pane(first, second, side);
            self.split_tree = Some(layout);
        } else if let Some(layout) = &mut self.split_tree {
            // Same-orientation drops join the target's split; cross-axis
            // drops wrap the target pane in a nested split. Never flattened.
            layout.move_pane_oriented(src, target, side);
        }
        self.prune_split_handles();
        self.dissolve_split_if_needed();

        self.active_tab_id = src;
        self.switch_workspace_work_for_tab(src, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    /// Pop `tab_id` out of the split WITHOUT closing it (its session stays alive
    /// and it remains a normal sidebar tab). Focus shifts to a remaining split
    /// member so the split (or, for a 2-pane split, its partner) keeps showing.
    pub(crate) fn pop_tab_out_of_split(&mut self, tab_id: usize, ctx: &mut ViewContext<Self>) {
        // The other members of the split, captured before we mutate the group.
        // The editor pane is not a tab and can never own the active tab id.
        let others: Vec<usize> = self
            .split_tree
            .as_ref()
            .map(|layout| {
                layout
                    .panes()
                    .into_iter()
                    .filter(|id| *id != tab_id && *id != EDITOR_PANE_ID)
                    .collect()
            })
            .unwrap_or_default();
        if others.is_empty() {
            return; // not in a split — nothing to pop out
        }

        self.remove_tab_from_split(tab_id); // removes from group, dissolves if ≤1 remains
                                            // Popped tabs return to the sidebar instead of stranding invisible.
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) {
            tab.hidden_from_sidebar = false;
        }
        self.active_tab_id = others[0];
        self.switch_workspace_work_for_tab(self.active_tab_id, ctx);
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    pub(crate) fn exit_split_unless_contains(&mut self, tab_id: usize) {
        if let Some(tree) = &self.split_tree {
            if !tree.contains(tab_id) {
                self.split_tree = None;
            }
        }
    }

    pub(crate) fn title_pane_for_tab(&self, tab: &PaneTab) -> WorkspacePane {
        tab.pane.clone()
    }

    pub(crate) fn apply_pane_title(&mut self, pane_id: EntityId, title: String) {
        let title = if title.is_empty() {
            DEFAULT_SESSION_TITLE.to_string()
        } else {
            title
        };

        for tab in &mut self.tabs {
            if tab.pane.id() == pane_id {
                tab.title = title;
                break;
            }
        }
    }

    pub(crate) fn refresh_all_tab_titles(&mut self, ctx: &mut ViewContext<Self>) {
        // Branch suffixes resolve from the background worktree git cache —
        // never git on the UI thread (main-thread hang reports sat in exactly
        // this path: sync `local_branch_name` → blocking host RPC → 5s stall,
        // freezing scroll/input). Missing entries trigger one off-thread
        // refresh and render without suffix until it lands; completion
        // re-syncs titles via `on_branch_changed` / `sync_left_panel`.
        // Output format is unchanged: `{title} · {branch}` or plain `title`.
        let mut missing: Vec<std::path::PathBuf> = Vec::new();
        let updates: Vec<(EntityId, String)> = self
            .tabs
            .iter()
            .map(|tab| {
                let pane = self.title_pane_for_tab(tab);
                let title = pane.display_title(ctx);
                // Each tab under a project is a worktree: suffix the cached
                // branch so the tab reads as its checkout. Titles are
                // recomputed from the pane every refresh, so the suffix never
                // accumulates; user-set custom labels render instead of the
                // title and are untouched.
                let branch = tab.project_root.as_ref().and_then(|root| {
                    let canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
                    let cached = self
                        .worktree_git_cache
                        .get(&canonical)
                        .or_else(|| self.worktree_git_cache.get(root))
                        .and_then(|status| status.branch.clone());
                    if cached.is_none()
                        && !missing.contains(&canonical)
                        && !self.worktree_git_inflight.borrow().contains(&canonical)
                    {
                        missing.push(canonical);
                    }
                    cached
                });
                let title = match branch {
                    Some(branch) => format!("{title} · {branch}"),
                    None => title,
                };
                (pane.id(), title)
            })
            .collect();

        for (pane_id, title) in updates {
            self.apply_pane_title(pane_id, title);
        }
        for root in missing {
            self.refresh_worktree_git_status(root, ctx);
        }
    }

    /// The current workspace owns its accent across all of its tab layouts.
    pub(crate) fn workspace_accent(&self) -> Option<warpui::color::ColorU> {
        self.tabs.iter().find_map(|tab| tab.color).or_else(|| {
            let workspace = self
                .workspaces
                .iter()
                .find(|w| w.tab_ids.contains(&self.active_workspace_tab_id))?;
            self.parked_workspace_tabs
                .iter()
                .filter(|t| workspace.tab_ids.contains(&t.id))
                .flat_map(|t| &t.panes)
                .find_map(|pane| pane.color)
        })
    }

    pub(crate) fn document_workspace_theme(&self, root: &Path) -> Theme {
        let color = self
            .workspaces
            .iter()
            .filter(|w| root.starts_with(&w.root))
            .max_by_key(|w| w.root.components().count())
            .and_then(|workspace| {
                workspace.tab_ids.iter().find_map(|id| {
                    if *id == self.active_workspace_tab_id {
                        self.tabs.iter().find_map(|tab| tab.color)
                    } else {
                        self.parked_workspace_tabs
                            .iter()
                            .find(|tab| tab.id == *id)
                            .and_then(|tab| tab.panes.iter().find_map(|pane| pane.color))
                    }
                })
            });
        Self::theme_with_workspace_color(self.theme, color)
    }

    pub(crate) fn workspace_theme(&self) -> Theme {
        Self::theme_with_workspace_color(self.theme, self.workspace_accent())
    }

    fn theme_with_workspace_color(mut theme: Theme, color: Option<warpui::color::ColorU>) -> Theme {
        if let Some(color) = color {
            theme.accent = color;
            let bg = theme.background;
            theme.background = warpui::color::ColorU::new(
                bg.r.saturating_add((color.r as f32 * 0.06) as u8),
                bg.g.saturating_add((color.g as f32 * 0.06) as u8),
                bg.b.saturating_add((color.b as f32 * 0.06) as u8),
                bg.a,
            );
        }
        theme
    }

    pub(crate) fn sync_pane_colors_for_tab(&mut self, tab_idx: usize, ctx: &mut ViewContext<Self>) {
        let tab = &self.tabs[tab_idx];
        tab.pane
            .set_theme(Self::theme_with_workspace_color(self.theme, tab.color), ctx);
    }

    /// Sidebar colors belong to workspaces, including their parked tab layouts.
    pub(crate) fn set_workspace_color(
        &mut self,
        pane_id: usize,
        color: Option<warpui::color::ColorU>,
        ctx: &mut ViewContext<Self>,
    ) {
        let surface = if self.tabs.iter().any(|t| t.id == pane_id) {
            Some(self.active_workspace_tab_id)
        } else {
            self.parked_workspace_tabs
                .iter()
                .find(|t| t.panes.iter().any(|p| p.id == pane_id))
                .map(|t| t.id)
        };
        let Some(surface) = surface else {
            return;
        };
        let surfaces = self
            .workspaces
            .iter()
            .find(|w| w.tab_ids.contains(&surface))
            .map(|w| w.tab_ids.clone())
            .unwrap_or_else(|| vec![surface]);
        let theme = Self::theme_with_workspace_color(self.theme, color);
        if surfaces.contains(&self.active_workspace_tab_id) {
            for tab in &mut self.tabs {
                tab.color = color;
                tab.pane.set_theme(theme, ctx);
            }
        }
        for tab in self
            .parked_workspace_tabs
            .iter_mut()
            .filter(|t| surfaces.contains(&t.id))
        {
            for pane in &mut tab.panes {
                pane.color = color;
                pane.pane.set_theme(theme, ctx);
            }
        }
        for tab in &self.document_terminals {
            let owner = self
                .workspaces
                .iter()
                .filter(|w| tab.owner_root.starts_with(&w.root))
                .max_by_key(|w| w.root.components().count());
            if owner.is_some_and(|w| w.tab_ids.iter().any(|id| surfaces.contains(id))) {
                tab.pane.set_theme(theme, ctx);
            }
        }
    }

    /// Restore each workspace's own colors without changing the app theme.
    pub(crate) fn sync_all_pane_colors(&mut self, ctx: &mut ViewContext<Self>) {
        for i in 0..self.tabs.len() {
            self.sync_pane_colors_for_tab(i, ctx);
        }
        for surface in &self.parked_workspace_tabs {
            for tab in &surface.panes {
                tab.pane
                    .set_theme(Self::theme_with_workspace_color(self.theme, tab.color), ctx);
            }
        }
        for tab in &self.document_terminals {
            tab.pane
                .set_theme(self.document_workspace_theme(&tab.owner_root), ctx);
        }
    }
}

/// The known checkout holding `folder` whose recorded branch isn't
/// `branch` any more. The deepest one counts: a worktree inside the project
/// folder must not be compared with the project's own branch. A detached
/// HEAD (no recorded branch) never counts.
fn stale_checkout<'a>(
    known: impl Iterator<Item = (&'a std::path::Path, Option<&'a str>)>,
    folder: &std::path::Path,
    branch: &str,
) -> Option<std::path::PathBuf> {
    let canonical =
        |path: &std::path::Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let folder = canonical(folder);
    let (root, recorded) = known
        .filter(|(root, _)| folder.starts_with(canonical(root)))
        .max_by_key(|(root, _)| canonical(root).components().count())?;
    recorded
        .is_some_and(|recorded| recorded != branch)
        .then(|| root.to_path_buf())
}

#[cfg(test)]
mod branch_tests {
    use super::stale_checkout;
    use std::path::Path;

    #[test]
    fn a_switched_branch_is_noticed_in_the_deepest_checkout() {
        let known = [
            (Path::new("/work/app"), Some("main")),
            (Path::new("/work/app/.worktrees/feature"), Some("feature")),
            (Path::new("/work/other"), None),
        ];
        let stale = |folder: &str, branch: &str| {
            stale_checkout(known.iter().copied(), Path::new(folder), branch)
        };
        // The project checked out another branch, from a subfolder.
        assert_eq!(
            stale("/work/app/src", "release").as_deref(),
            Some(Path::new("/work/app"))
        );
        // Unchanged.
        assert_eq!(stale("/work/app", "main"), None);
        // The worktree inside it is compared with its own branch only.
        assert_eq!(stale("/work/app/.worktrees/feature", "feature"), None);
        assert_eq!(
            stale("/work/app/.worktrees/feature/lib", "feature-2").as_deref(),
            Some(Path::new("/work/app/.worktrees/feature"))
        );
        // A detached HEAD, and folders nobody knows, never count.
        assert_eq!(stale("/work/other", "HEAD"), None);
        assert_eq!(stale("/elsewhere", "main"), None);
    }
}
