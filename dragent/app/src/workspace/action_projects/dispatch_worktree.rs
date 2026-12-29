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
use super::agent_commands::*;

impl WorkspaceView {
    pub(super) fn handle_worktree_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::RefreshWorktreeDetails { root } => {
                self.refresh_worktree_git_status(root.clone(), ctx);
                self.spawn_worktree_pr_refresh(root.clone(), ctx);
            }
            WorkspaceAction::RenameWorktreeBranch { root, branch } => {
                if self.worktree_busy {
                    return;
                }
                self.worktree_base_root = Some(root.clone());
                self.worktree_start_branch = Some(branch.clone());
                self.worktree_rename_branch = true;
                self.worktree_prompt_open = true;
                self.worktree_error = None;
                ctx.update_view(&self.worktree_branch_editor, |editor, editor_ctx| {
                    editor.set_text(branch, editor_ctx);
                    editor.select_all(editor_ctx);
                    editor_ctx.focus_self();
                });
                ctx.notify();
            }
            WorkspaceAction::ShowNewWorktreeForm => {
                if self.worktree_busy {
                    return;
                }
                self.worktree_rename_branch = false;
                let Some(base) = self.selected_project_root().filter(|root| root.is_dir()) else {
                    return;
                };
                let naming_source = self
                    .prompt_links
                    .first()
                    .map(|link| link.title.trim())
                    .filter(|title| !title.is_empty())
                    .or_else(|| {
                        let prompt = self.prompt_text.trim();
                        (!prompt.is_empty()).then_some(prompt)
                    });
                let issue_branch = self
                    .prompt_links
                    .iter()
                    .find_map(|link| link.branch.clone());
                let prefill = if let Some(branch) = issue_branch {
                    branch
                } else if let Some(source) = naming_source {
                    let suffix = uuid::Uuid::new_v4().simple().to_string();
                    super::super::project_naming::workspace_branch_from_prompt(source, &suffix[..8])
                } else {
                    let source = self
                        .worktree_start_branch
                        .clone()
                        .or_else(|| local_branch_name(&base));
                    source
                        .map(|branch| format!("{branch}-worktree"))
                        .unwrap_or_else(|| "new-worktree".to_string())
                };
                self.worktree_base_root = Some(base);
                self.worktree_prompt_open = true;
                self.worktree_busy = false;
                self.worktree_error = None;
                let editor = self.worktree_branch_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text(&prefill, editor_ctx);
                    editor_ctx.focus_self();
                });
                ctx.notify();
            }
            WorkspaceAction::CloseNewWorktree => {
                if self.worktree_busy {
                    return;
                }
                self.worktree_rename_branch = false;
                self.worktree_prompt_open = false;
                self.worktree_start_branch = None;
                self.worktree_error = None;
                ctx.notify();
            }
            WorkspaceAction::ConfirmGitInit => {
                let Some(root) = self.pending_git_init_root.take() else {
                    return;
                };
                ctx.spawn(
                    async move {
                        crate::git_cmd::GitCommand::new()
                            .arg("init")
                            .current_dir(&root)
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-start-git-init", "Could not start git init: {error}", &[("error", &error.to_string())]))?;
                        Ok::<_, String>(root)
                    },
                    |view, result: Result<PathBuf, String>, ctx| match result {
                        Ok(root) => {
                            view.receive_project_folder(root, ProjectFolderIntent::OpenFolder, ctx);
                        }
                        Err(error) => {
                            log::warn!("[workspace-folder] git init failed: {error}");
                            ctx.notify();
                        }
                    },
                );
                ctx.notify();
            }
            WorkspaceAction::DismissGitInit => {
                self.pending_git_init_root = None;
                ctx.notify();
            }
            WorkspaceAction::InitCreationRepository { root } => {
                // Only a pressed button reaches here: the creation screen
                // never initialises git on its own, and an anchor folder
                // (one holding repositories) never offers it at all.
                let root = root.clone();
                ctx.spawn(
                    async move {
                        crate::git_cmd::GitCommand::new()
                            .arg("init")
                            .current_dir(&root)
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-start-git-init", "Could not start git init: {error}", &[("error", &error.to_string())]))?;
                        Ok::<_, String>(root)
                    },
                    |view, result: Result<PathBuf, String>, ctx| match result {
                        Ok(_) => {
                            view.refresh_prompt_branches(ctx);
                            view.refresh_document_tree(ctx);
                            ctx.notify();
                        }
                        Err(error) => {
                            log::warn!("[workspace-folder] git init failed: {error}");
                            ctx.notify();
                        }
                    },
                );
                ctx.notify();
            }
            WorkspaceAction::OpenPromptMenu { menu }
            | WorkspaceAction::OpenEnvironmentPromptMenu { menu } => {
                // Same menu and same selection state; only where it opens
                // from differs (the input's chip or the Environment card).
                self.prompt_menu_from_environment =
                    matches!(action, WorkspaceAction::OpenEnvironmentPromptMenu { .. });
                self.prompt_menu = Some(*menu);
                if *menu == super::super::action::PromptMenu::LeadModel {
                    self.prompt_model_tab =
                        crate::teams::models::ModelTab::Agent(self.prompt_agent);
                }
                self.prompt_menu_scroll = ClippedScrollStateHandle::new();
                self.prompt_menu_strip_scroll = ClippedScrollStateHandle::new();
                self.prompt_device_remote_open = false;
                match menu {
                    super::super::action::PromptMenu::Branch => {
                        self.prompt_branch_search.clear();
                        ctx.update_view(&self.prompt_branch_search_editor, |editor, editor_ctx| {
                            editor.set_text("", editor_ctx);
                            editor_ctx.focus_self();
                        });
                        self.refresh_prompt_branches(ctx);
                    }
                    super::super::action::PromptMenu::Links(_) => self.refresh_prompt_links(ctx),
                    super::super::action::PromptMenu::Agent
                    | super::super::action::PromptMenu::Team
                    | super::super::action::PromptMenu::LeadModel => {
                        if *menu == super::super::action::PromptMenu::Agent {
                            if let Some(machine) =
                                self.machine_agents(self.active_project_root().as_deref(), ctx)
                            {
                                self.refresh_machine_accounts(
                                    machine.machine_id.clone(),
                                    machine.machine.clone(),
                                    ctx,
                                );
                            }
                        }
                        self.prompt_agent_search.clear();
                        ctx.update_view(&self.prompt_agent_search_editor, |editor, editor_ctx| {
                            editor.set_placeholder(
                                if *menu == super::super::action::PromptMenu::LeadModel {
                                    crate::i18n::intern_label(crate::i18n::translate("workspace.action_projects.dispatch_worktree.search-models", "Search models"))
                                } else {
                                    crate::i18n::intern_label(crate::i18n::translate("automations.agent.search-placeholder", &crate::i18n::translate("workspace.view_build.search-agents", "Search agents…")))
                                },
                                editor_ctx,
                            );
                            editor.set_text("", editor_ctx);
                            editor_ctx.focus_self();
                        });
                        self.refresh_prompt_agents(ctx);
                    }
                    _ => {}
                }
                ctx.notify();
            }
            WorkspaceAction::OpenPromptWorktree { path } => {
                self.prompt_menu = None;
                self.prompt_selected_worktree = path.join(".git").exists().then(|| path.clone());
                self.prompt_branch = local_branch_name(path);
                self.refresh_creation_changes(ctx);
                ctx.notify();
            }
            WorkspaceAction::CreatePromptWorktreeFromBranch { branch } => {
                self.prompt_menu = None;
                if !self.prompt_worktree_available() {
                    ctx.notify();
                    return;
                }
                self.worktree_start_branch = Some(branch.clone());
                self.prompt_selected_worktree = None;
                self.prompt_branch = Some(branch.clone());
                self.refresh_creation_changes(ctx);
                ctx.notify();
            }
            WorkspaceAction::OpenDragentRepo => {
                self.open_link("https://github.com/Dragent-Term/Dragent", ctx);
            }
            WorkspaceAction::SubmitNewWorktree => {
                if self.worktree_busy {
                    return;
                }
                let branch = ctx.update_view(&self.worktree_branch_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                if branch.is_empty() {
                    self.worktree_error = Some(crate::i18n::translate("workspace.action_projects.enter-a-branch-name", "Enter a branch name.").to_string());
                    ctx.notify();
                    return;
                }
                if let Err(error) =
                    crate::terminal::view::terminal_helpers::validate_branch_name(&branch)
                {
                    self.worktree_error = Some(error);
                    ctx.notify();
                    return;
                }
                if self.worktree_rename_branch {
                    let Some(root) = self.worktree_base_root.clone() else {
                        return;
                    };
                    let expected = self.worktree_start_branch.clone();
                    self.worktree_busy = true;
                    self.worktree_error = None;
                    ctx.notify();
                    ctx.spawn(async move {
                        let result = (|| -> Result<(), String> {
                            let current = local_branch_name(&root).ok_or_else(|| crate::i18n::translate("workspace.action_projects.dispatch_worktree.checkout-has-no-branch-to-rename", "This checkout has no branch to rename."))?;
                            if Some(&current) != expected.as_ref() {
                                return Err(crate::i18n::translate("workspace.action_projects.the-checkout-s-branch-changed-close-this-dialog", "The checkout's branch changed. Close this dialog and try again.").into());
                            }
                            let output = crate::git_cmd::GitCommand::new()
                                .args(["branch", "-m", "--", &branch])
                                .current_dir(&root).output().map_err(|error| error.to_string())?;
                            if !output.status.success() {
                                return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
                            }
                            Ok(())
                        })();
                        (root, expected, branch, result)
                    }, |view, (root, previous, branch, result), ctx| {
                        view.worktree_busy = false;
                        match result {
                            Ok(()) => {
                                view.worktree_prompt_open = false;
                                view.worktree_rename_branch = false;
                                // Recorded now, so the status refresh below
                                // doesn't announce the same change again.
                                let canonical = root.canonicalize().unwrap_or_else(|_| root.clone());
                                for key in [&root, &canonical] {
                                    if let Some(known) = view.worktree_git_cache.get_mut(key) {
                                        known.branch = Some(branch.clone());
                                    }
                                }
                                view.on_branch_changed(&root, previous.as_deref(), Some(&branch), ctx);
                                view.refresh_worktree_git_status(root.clone(), ctx);
                                view.refresh_document_tree(ctx);
                            }
                            Err(error) => view.worktree_error = Some(error),
                        }
                        ctx.notify();
                    });
                    return;
                }
                let Some(base) = self.worktree_base_root.clone().filter(|root| root.is_dir())
                else {
                    self.worktree_error =
                        Some(crate::i18n::translate("workspace.action_projects.the-project-folder-is-no-longer-available", "The project folder is no longer available.").to_string());
                    ctx.notify();
                    return;
                };
                let target = worktree_dir(&base, &branch);
                if target.exists() {
                    self.worktree_error = Some(crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.branch-already-exists-choose-another", "{path} already exists. Choose another branch name.", &[("path", &target.display().to_string())]));
                    ctx.notify();
                    return;
                }
                self.worktree_busy = true;
                self.worktree_error = None;
                let start_branch = self.worktree_start_branch.clone();
                ctx.notify();
                ctx.spawn(
                    async move {
                        if let Some(parent) = target.parent() {
                            std::fs::create_dir_all(parent).map_err(|error| {
                                crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-create-worktree-root", "Could not create worktree root: {error}", &[("error", &error.to_string())])
                            })?;
                        }
                        let start = super::super::project_workspace_creation::latest_start_point(
                            &base,
                            start_branch.as_deref(),
                        )?;
                        let mut command = crate::git_cmd::GitCommand::new();
                        command
                            .args(["worktree", "add", "--no-track", "-b", &branch, "--"])
                            .arg(&target);
                        command.arg(&start);
                        let output = command
                            .current_dir(&base)
                            .env("GIT_TERMINAL_PROMPT", "0")
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-start-git-worktree", "Could not start git worktree: {error}", &[("error", &error.to_string())]))?;
                        if output.status.success() {
                            Ok(target)
                        } else {
                            let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                            Err(if detail.is_empty() {
                                format!("git worktree exited with {}", output.status)
                            } else {
                                detail
                            })
                        }
                    },
                    |view, result: Result<PathBuf, String>, ctx| {
                        view.worktree_busy = false;
                        match result {
                            Ok(root) => {
                                view.worktree_prompt_open = false;
                                view.worktree_start_branch = None;
                                view.worktree_error = None;
                                view.prompt_branch = local_branch_name(&root);
                                view.prompt_selected_worktree = Some(root);
                                ctx.notify();
                            }
                            Err(error) => {
                                view.worktree_error = Some(error);
                                ctx.notify();
                            }
                        }
                    },
                );
            }
            WorkspaceAction::CloneRepositoryFromUrl { url } => {
                if self.begin_clone_from_url(url.clone(), ctx).is_err() {
                    return;
                }
                ctx.notify();
            }
            WorkspaceAction::CloneDestinationSelected { parent } => {
                if self.clone_busy {
                    return;
                }
                let Some(repository) = self.pending_clone_repository.take() else {
                    return;
                };
                let Some(name) = clone_target_name(&repository) else {
                    return;
                };
                let target = parent.join(name);
                let parent = parent.clone();
                self.clone_busy = true;
                self.clone_url_error = None;
                ctx.focus_self();
                ctx.spawn(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            std::fs::create_dir_all(&parent)
                                .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-create-project-directory", "Could not create project directory: {error}", &[("error", &error.to_string())]))?;
                            // Reserve the destination atomically; never overwrite an existing folder.
                            std::fs::create_dir(&target).map_err(|error| {
                                crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-create-choose-another-directory", "Could not create {path}: {error}. Choose another directory.", &[("path", &target.display().to_string()), ("error", &error.to_string())])
                            })?;
                            let result = crate::git_cmd::GitCommand::new()
                                .current_dir(&parent)
                                .env("GIT_TERMINAL_PROMPT", "0")
                                .arg("clone").arg("--").arg(&repository).arg(&target).output()
                                .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.could-not-start-git-clone", "Could not start git clone: {error}", &[("error", &error.to_string())]))
                                .and_then(|output| {
                                    if output.status.success() { Ok(()) } else {
                                        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
                                        Err(if detail.is_empty() { format!("git clone exited with {}", output.status) } else { detail })
                                    }
                                });
                            if let Err(error) = result {
                                // This directory was created by this operation, so a retry starts cleanly.
                                if let Err(cleanup) = std::fs::remove_dir_all(&target) {
                                    if target.exists() {
                                        return Err(crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.clone-cleanup-failed", "{error}\nCould not remove the incomplete clone: {cleanup}", &[("error", error.as_str()), ("cleanup", &cleanup.to_string())]));
                                    }
                                }
                                return Err(error);
                            }
                            Ok(target)
                        }).await.map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_worktree.cloning-failed", "Cloning failed: {error}", &[("error", &error.to_string())]))?
                    },
                    |view, result, ctx| {
                        view.clone_busy = false;
                        match result {
                            Ok(root) => {
                                view.add_project_menu = AddProjectMenu::Closed;
                                view.add_project = None;
                                view.receive_project_folder(root, ProjectFolderIntent::OpenFolder, ctx);
                            }
                            Err(error) => view.clone_url_error = Some(error),
                        }
                        ctx.notify();
                    },
                );
                ctx.notify();
            }
            WorkspaceAction::ProjectFolderSelected { root, intent } => {
                self.receive_project_folder(root.clone(), *intent, ctx);
            }
            WorkspaceAction::LaunchProjectWork => {
                self.launch_project_work(ctx);
            }
            WorkspaceAction::LaunchProjectDragent => {
                self.handle_action(&WorkspaceAction::NewAgentTab, ctx);
            }
            WorkspaceAction::LaunchProjectCodex => {
                self.launch_project_cli("Codex", Some("codex"), ctx);
            }
            WorkspaceAction::LaunchProjectClaude => {
                self.launch_project_cli("Claude", Some("claude"), ctx);
            }
            WorkspaceAction::LaunchProjectOpenCode => {
                self.launch_project_cli("OpenCode", Some("opencode"), ctx);
            }
            WorkspaceAction::LaunchProjectTerminal => {
                self.launch_project_cli("Terminal", None, ctx);
            }
            WorkspaceAction::BrowseProjectFiles => {
                self.project_start_visible = false;
                self.project_start_mode = None;
                self.project_start_error = None;
                self.right_panel_visible = true;
                self.right_panel_user_closed = false;
                // Browsing files is an "open Files" flow like any other:
                // Files joins the workspace's open sidebar tabs.
                self.sidebar_open_tabs
                    .open_tab(super::super::project_sidebar::SidebarTab::Files);
                self.sync_sidebar_open_tabs(ctx);
                self.environment_page = super::super::environment_panel::EnvironmentPage::Files;
                self.overlay_before_sidebar = false;
                self.environment_overlay_floating = false;
                refresh_sidebar_projects(self, ctx);
                self.sync_left_panel(ctx);
                self.save_session(ctx);
                ctx.notify();
            }
            _ => {}
        }
    }
}
