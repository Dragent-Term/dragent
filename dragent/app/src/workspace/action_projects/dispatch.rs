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
    pub(crate) fn handle_projects_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::OpenProjectWorkspacePrompt { root } => {
                if !root.is_dir() {
                    return;
                }
                self.prompt_menu = None;
                self.new_tab_picker_open = false;
                self.project_start_error = None;
                self.prompt_text.clear();
                self.prompt_attachments.clear();
                self.prompt_links.clear();
                self.prompt_task = None;
                let editor = self.prompt_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx)
                });
                self.receive_project_folder(root.clone(), ProjectFolderIntent::OpenFolder, ctx);
                // The Environment card's Changes row reads the branch's diff.
                self.refresh_creation_changes(ctx);
            }
            WorkspaceAction::OpenFolder => {
                self.prompt_menu = None;
                self.choose_project_folder(ProjectFolderIntent::OpenFolder, ctx);
            }
            WorkspaceAction::ShowProjectClone => {
                let _ = self.begin_clone_from_url(String::new(), ctx);
            }
            WorkspaceAction::ShowProjectSsh => self.add_remote_project(None, ctx),
            WorkspaceAction::ShowMachines => self.show_machines(None, ctx),
            WorkspaceAction::CloseProjectStartForm => {
                self.project_start_busy = false;
                self.project_start_mode = None;
                self.project_start_text.clear();
                self.project_start_error = None;
                let editor = self.project_start_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx)
                });
                ctx.notify();
            }
            WorkspaceAction::SubmitProjectStartForm => {
                let value = self.project_start_text.trim().to_string();
                match self.project_start_mode {
                    Some(super::super::project_start::ProjectStartMode::Clone) => {
                        let _ = self.begin_clone_from_url(value, ctx);
                    }
                    Some(super::super::project_start::ProjectStartMode::Ssh) => {
                        match super::super::ssh::SshDestination::parse(&value) {
                            Ok(destination) => self.connect_ssh_destination(destination, ctx),
                            Err(error) => {
                                self.project_start_error = Some(error);
                                ctx.notify();
                            }
                        }
                    }
                    None => {}
                }
            }
            WorkspaceAction::ConnectSshDestination { destination } => {
                let target = destination.display();
                if !crate::settings::settings_tasks_hosts::routing_enabled_for(&target)
                    || !crate::settings::settings_tasks_hosts::probe_allowed_for(&target)
                {
                    self.open_new_workspace_tab(
                        Some(&format!("SSH: {target}")),
                        Some(&destination.shell_command()),
                        ctx,
                    );
                } else {
                    self.add_remote_project(Some(destination.clone()), ctx);
                }
            }
            WorkspaceAction::ConnectGitHub => {
                self.open_explicit_terminal(
                    Some("GitHub".into()),
                    Some("gh auth login".into()),
                    ctx,
                );
            }
            WorkspaceAction::OpenRecentProject { root } => {
                self.prompt_menu = None;
                self.receive_project_folder(root.clone(), ProjectFolderIntent::OpenFolder, ctx);
            }
            WorkspaceAction::CreateNewProject => {
                ctx.open_file_picker(
                    move |result, ctx| match result {
                        Ok(paths) => {
                            if let Some(path) = paths.into_iter().next() {
                                let parent = PathBuf::from(path);
                                let mut counter = 0;
                                let dir = loop {
                                    let name = if counter == 0 {
                                        crate::i18n::translate("workspace.action_projects.untitled-project", "Untitled project").to_string()
                                    } else {
                                        format!("Untitled project {}", counter + 1)
                                    };
                                    let candidate = parent.join(&name);
                                    if !candidate.exists() {
                                        break candidate;
                                    }
                                    counter += 1;
                                };
                                match std::fs::create_dir_all(&dir) {
                                    Ok(()) => {
                                        ctx.dispatch_typed_action_deferred(
                                            WorkspaceAction::ProjectFolderSelected {
                                                root: dir,
                                                intent: ProjectFolderIntent::OpenFolder,
                                            },
                                        );
                                    }
                                    Err(error) => {
                                        log::warn!(
                                            "[workspace-create] could not create {}: {error:#}",
                                            dir.display()
                                        );
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            log::warn!("[workspace-create] destination picker: {error}");
                        }
                    },
                    FilePickerConfiguration::new().folders_only(),
                );
                ctx.notify();
            }
            WorkspaceAction::ShowAddProjectCloneForm => {
                let _ = self.begin_clone_from_url(String::new(), ctx);
            }
            WorkspaceAction::BrowseCloneLocation => {
                if self.clone_busy {
                    return;
                }
                ctx.open_file_picker(
                    move |result, ctx| {
                        if let Ok(paths) = result {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(
                                    WorkspaceAction::CloneLocationSelected {
                                        parent: PathBuf::from(path),
                                    },
                                );
                            }
                        }
                    },
                    FilePickerConfiguration::new().folders_only(),
                );
            }
            WorkspaceAction::CloneLocationSelected { parent } => {
                if self.clone_busy {
                    return;
                }
                let value = parent.to_string_lossy().into_owned();
                self.clone_location_text = value.clone();
                ctx.update_view(&self.clone_location_editor, |editor, editor_ctx| {
                    editor.set_text(&value, editor_ctx);
                });
                ctx.notify();
            }
            WorkspaceAction::SubmitAddProjectClone => {
                if self.clone_busy {
                    return;
                }
                let url = ctx.update_view(&self.clone_url_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                let location = ctx.update_view(&self.clone_location_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                if clone_target_name(&url).is_none() {
                    self.clone_url_error =
                        Some(crate::i18n::translate("workspace.action_projects.enter-a-valid-https-or-git-ssh-repository-url", &crate::i18n::translate("workspace.add_project.enter-valid-url", &crate::i18n::translate("workspace.action_projects.enter-a-valid-https-or-git-ssh-repository-url", "Enter a valid HTTPS or Git SSH repository URL."))).into());
                } else if location.is_empty() {
                    self.clone_url_error = Some(crate::i18n::translate("workspace.action_projects.choose-a-project-directory", &crate::i18n::translate("workspace.add_project.choose-project-directory", &crate::i18n::translate("workspace.action_projects.choose-a-project-directory", "Choose a project directory."))).into());
                } else {
                    let parent = if location == "~" {
                        dragent_paths::home()
                    } else if let Some(relative) = location.strip_prefix("~/") {
                        dragent_paths::home().join(relative)
                    } else {
                        PathBuf::from(location)
                    };
                    if !parent.is_absolute() {
                        self.clone_url_error =
                            Some(crate::i18n::translate("workspace.action_projects.use-an-absolute-project-directory-path", "Use an absolute project directory path.").into());
                    } else {
                        self.pending_clone_repository = Some(url);
                        self.handle_projects_action(
                            &WorkspaceAction::CloneDestinationSelected { parent },
                            ctx,
                        );
                    }
                }
                ctx.notify();
            }
            WorkspaceAction::OpenCreateProject => {
                self.prompt_menu = None;
                self.add_project_menu = AddProjectMenu::Closed;
                self.create_project_open = true;
                self.create_project_location = default_projects_dir();
                self.create_project_error = None;
                let location_text = self.create_project_location.to_string_lossy().into_owned();
                let name_editor = self.create_project_name_editor.clone();
                let location_editor = self.create_project_location_editor.clone();
                ctx.update_view(&name_editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                    editor_ctx.focus_self();
                });
                ctx.update_view(&location_editor, |editor, editor_ctx| {
                    editor.set_text(&location_text, editor_ctx);
                });
                ctx.notify();
            }
            WorkspaceAction::CloseCreateProject => {
                self.create_project_open = false;
                self.create_project_error = None;
                ctx.notify();
            }
            WorkspaceAction::BrowseCreateProjectLocation => {
                ctx.open_file_picker(
                    move |result, ctx| match result {
                        Ok(paths) => {
                            if let Some(path) = paths.into_iter().next() {
                                ctx.dispatch_typed_action_deferred(
                                    WorkspaceAction::CreateProjectLocationSelected {
                                        location: PathBuf::from(path),
                                    },
                                );
                            }
                        }
                        Err(error) => {
                            log::warn!("[workspace-create] location picker: {error}");
                        }
                    },
                    FilePickerConfiguration::new().folders_only(),
                );
                ctx.notify();
            }
            WorkspaceAction::CreateProjectLocationSelected { location } => {
                self.create_project_location = location.clone();
                let text = location.to_string_lossy().into_owned();
                let editor = self.create_project_location_editor.clone();
                ctx.update_view(&editor, |editor, editor_ctx| {
                    editor.set_text(&text, editor_ctx);
                });
                ctx.notify();
            }
            WorkspaceAction::SubmitCreateProject => {
                let name = ctx.update_view(&self.create_project_name_editor, |editor, _| {
                    editor.get_text().trim().to_string()
                });
                let location_text = ctx
                    .update_view(&self.create_project_location_editor, |editor, _| {
                        editor.get_text().trim().to_string()
                    });
                if !valid_project_name(&name) {
                    self.create_project_error =
                        Some(crate::i18n::translate("workspace.action_projects.enter-a-project-name-without-path-separators", "Enter a project name without path separators.").to_string());
                    ctx.notify();
                    return;
                }
                let location = if location_text.is_empty() {
                    default_projects_dir()
                } else {
                    PathBuf::from(location_text)
                };
                let dir = location.join(&name);
                if dir.exists() {
                    self.create_project_error = Some(crate::i18n::translate_fmt("workspace.add_project.already-exists", "{path} already exists.", &[("path", &dir.display().to_string())]));
                    ctx.notify();
                    return;
                }
                if let Err(error) = std::fs::create_dir_all(&dir) {
                    self.create_project_error =
                        Some(crate::i18n::translate_fmt("workspace.add_project.could-not-create", "Could not create {path}: {error}", &[("path", &dir.display().to_string()), ("error", &error.to_string())]));
                    ctx.notify();
                    return;
                }
                self.create_project_location = location;
                self.create_project_open = false;
                self.create_project_error = None;
                // Initialize the repository in the background: the project
                // opens immediately, git finishes a moment later.
                let init_dir = dir.clone();
                ctx.spawn(
                    async move {
                        crate::git_cmd::GitCommand::new()
                            .arg("init")
                            .current_dir(&init_dir)
                            .no_window()
                            .output()
                            .map_err(|error| crate::i18n::translate_fmt("workspace.add_project.could-not-start-git-init", "Could not start git init: {error}", &[("error", &error.to_string())]))
                    },
                    |_, _, _| {},
                );
                self.receive_project_folder(dir, ProjectFolderIntent::OpenFolder, ctx);
                ctx.notify();
            }
            _ => {
                self.handle_prompt_action(action, ctx);
                self.handle_worktree_action(action, ctx);
            }
        }
    }
}
