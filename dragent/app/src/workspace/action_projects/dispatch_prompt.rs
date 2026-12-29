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
use super::PromptStartFailure;

impl WorkspaceView {
    pub(super) fn handle_prompt_action(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            WorkspaceAction::ClosePromptMenus => {
                self.prompt_menu = None;
                self.prompt_link_generation = self.prompt_link_generation.wrapping_add(1);
                self.prompt_device_remote_open = false;
                ctx.notify();
            }
            WorkspaceAction::ClearPromptAgentSearch => {
                self.prompt_agent_search.clear();
                ctx.update_view(&self.prompt_agent_search_editor, |editor, editor_ctx| {
                    editor.set_text("", editor_ctx);
                });
                ctx.notify();
            }
            WorkspaceAction::SelectPromptAgent { agent } => {
                // One that is switched off stays unselectable even if a stale
                // menu row dispatches the action.
                if !crate::agent_offer::is_on(agent.command_key()) {
                    ctx.notify();
                    return;
                }
                if self.prompt_agent != *agent {
                    self.prompt_agent_account = dragent_host::agent_accounts::Selection::Inherit;
                    self.prompt_access = None;
                    self.prompt_mode_chat = false;
                }
                self.turn_prompt_to(*agent);
                // The menu stays until a click outside it.
                ctx.notify();
            }
            WorkspaceAction::BrowsePromptModelTab { tab } => {
                self.prompt_model_tab = *tab;
                self.prompt_agent_search.clear();
                self.prompt_menu_scroll = ClippedScrollStateHandle::new();
                self.prompt_menu_strip_scroll = ClippedScrollStateHandle::new();
                ctx.update_view(&self.prompt_agent_search_editor, |editor, ctx| {
                    editor.set_text("", ctx);
                    ctx.focus_self();
                });
                ctx.notify();
            }
            WorkspaceAction::PickPromptAgentModel { agent, model } => {
                self.turn_prompt_to(*agent);
                self.prompt_lead_model = model.clone();
                self.prompt_model = model.clone();
                self.keep_prompt_picks();
                ctx.notify();
            }
            WorkspaceAction::TogglePromptModelFavorite { favorite } => {
                crate::teams::models::toggle_favorite(favorite.clone());
                ctx.update_view(&self.prompt_agent_search_editor, |_, ctx| ctx.focus_self());
                ctx.notify();
            }
            WorkspaceAction::SetPromptLeadModel { model } => {
                self.prompt_lead_model = model.clone();
                self.prompt_model = model.clone();
                self.keep_prompt_picks();
                ctx.notify();
            }
            WorkspaceAction::SetPromptAccess { access } => {
                self.prompt_access = *access;
                self.prompt_menu = None;
                ctx.notify();
            }
            WorkspaceAction::SetPromptModeChat { chat } => {
                self.prompt_mode_chat = *chat;
                ctx.notify();
            }
            WorkspaceAction::SetPromptAgentAccount { account } => {
                self.prompt_agent_account = account.clone();
                ctx.notify();
            }
            WorkspaceAction::SetPromptModel { model } => {
                self.prompt_model = model.clone();
                self.prompt_lead_model = model.clone();
                self.keep_prompt_picks();
                ctx.notify();
            }
            WorkspaceAction::PromptEffortPointer { x } => {
                let stops = self.prompt_effort_levels();
                if let Some(track) = ctx.element_position_by_id("prompt-effort-track") {
                    if let Some(level) =
                        super::super::agent_launch_picker::picker_effort_at(&stops, *x, track)
                    {
                        self.prompt_effort = Some(level);
                        self.keep_prompt_picks();
                        ctx.notify();
                    }
                }
            }
            WorkspaceAction::TogglePromptTeam => {
                self.prompt_team = !self.prompt_team;
                self.project_start_error = None;
                ctx.notify();
            }
            WorkspaceAction::SetPromptTeamCost { cost } => {
                self.prompt_team_cost = *cost;
                self.prompt_team = true;
                ctx.notify();
            }
            WorkspaceAction::TogglePromptTeamAgent { agent } => {
                match self
                    .prompt_team_agents
                    .iter()
                    .position(|chosen| chosen == agent)
                {
                    Some(index) => {
                        self.prompt_team_agents.remove(index);
                    }
                    None => {
                        self.prompt_team_agents.push(*agent);
                        // Choosing who's on the team means working as one.
                        self.prompt_team = true;
                    }
                }
                ctx.notify();
            }
            WorkspaceAction::OpenPromptAgentInstall { agent } => {
                // A remote project installs the agent on its machine.
                match self.machine_agents(self.prompt_context_root().as_deref(), ctx) {
                    Some(machine) => {
                        self.prompt_menu = None;
                        self.install_agent_on_machine(&machine, *agent, ctx);
                    }
                    None => self.open_prompt_agent_install(*agent, ctx),
                }
            }
            WorkspaceAction::OpenCustomAgentInstall { agent_id } => {
                self.open_custom_agent_install(agent_id.clone(), ctx);
            }
            WorkspaceAction::FocusPopupTerminal => {
                if let Some(terminal) = self.prompt_install_terminal.clone() {
                    // Inside it already (an editor of its own, say): leave it.
                    if !terminal.read(ctx, |view, app| view.pane_has_focus(app)) {
                        ctx.focus(&terminal);
                    }
                }
            }
            WorkspaceAction::ClosePromptAgentInstall => {
                self.close_prompt_agent_install(ctx);
            }
            WorkspaceAction::RetryRemoteToolElevated => {
                self.retry_install_elevated(ctx);
            }
            WorkspaceAction::CheckPromptAgentInstall => {
                self.check_prompt_agent_install(ctx);
            }
            WorkspaceAction::OpenPromptAttachmentPicker => {
                self.prompt_menu = None;
                self.prompt_link_generation = self.prompt_link_generation.wrapping_add(1);
                self.prompt_notice = None;
                let (tx, rx) = async_channel::bounded::<Vec<PathBuf>>(1);
                ctx.spawn_stream_local(
                    rx,
                    |view, paths, ctx| view.receive_prompt_context_files(paths, ctx),
                    |_, _| {},
                );
                crate::agent::attachments::pick_files_async(tx);
            }
            WorkspaceAction::AttachPromptFiles { paths } => {
                self.receive_prompt_context_files(paths.clone(), ctx);
            }
            WorkspaceAction::OpenPromptLinkKind { kind } => {
                self.prompt_menu = Some(super::super::action::PromptMenu::Links(*kind));
                // Opens on each service's own default list (open items). A
                // prefilled query would be searched as literal words.
                let initial = String::new();
                self.prompt_link_query = initial.clone();
                self.prompt_link_results.clear();
                self.prompt_link_error = None;
                // Nothing to search until the tracker is connected (the menu
                // links to Settings → Integrations instead).
                let focus_search = *kind == super::super::project_links::LinkKind::PullRequest
                    || crate::integrations::is_connected(kind.provider());
                ctx.update_view(&self.prompt_link_search_editor, |editor, editor_ctx| {
                    editor.set_text(&initial, editor_ctx);
                    if focus_search {
                        editor_ctx.focus_self();
                    }
                });
                self.refresh_prompt_links(ctx);
                ctx.notify();
            }
            WorkspaceAction::SelectPromptLink { index } => {
                if let Some(link) = self.prompt_link_results.get(*index).cloned() {
                    if link.kind == super::super::project_links::LinkKind::PullRequest {
                        self.prompt_links.retain(|item| item.kind != link.kind);
                    }
                    if !self.prompt_links.iter().any(|item| item.url == link.url) {
                        // Searches bring a summary: fetch the whole item
                        // for the agent, its comments included (a Notion
                        // page's blocks, a Slack thread, a stack trace).
                        if let Some(item) = link.item().filter(|item| {
                            crate::integrations::items::abilities(item.provider).read
                        }) {
                            let url = link.url.clone();
                            let root = self.selected_project_root().unwrap_or_default();
                            ctx.spawn(
                                async move {
                                    tokio::task::spawn_blocking(move || {
                                        crate::integrations::items::get(
                                            item.provider,
                                            &root,
                                            item.id(),
                                        )
                                        .map(|full| Some(full.body))
                                        .or_else(|error| {
                                            crate::integrations::items::details(&item)
                                                .map_err(|_| error)
                                        })
                                    })
                                    .await
                                    .unwrap_or_else(|error| Err(error.to_string()))
                                },
                                move |view, result, ctx| match result {
                                    Ok(Some(body)) if !body.is_empty() => {
                                        if let Some(link) = view
                                            .prompt_links
                                            .iter_mut()
                                            .find(|link| link.url == url)
                                        {
                                            link.body = body;
                                            view.save_session(ctx);
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(error) => {
                                        log::warn!("[workspace] fetching a linked item: {error}")
                                    }
                                },
                            );
                        }
                        self.prompt_links.push(link);
                    }
                    self.prompt_menu = None;
                    self.prompt_link_generation = self.prompt_link_generation.wrapping_add(1);
                    self.save_session(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::RemovePromptLink { index } => {
                if *index < self.prompt_links.len() {
                    self.prompt_links.remove(*index);
                    self.save_session(ctx);
                }
                ctx.notify();
            }
            WorkspaceAction::ClearPromptTask => {
                // Leaving out the task leaves out the ones queued after it.
                self.prompt_task = None;
                self.task_start_queue.clear();
                ctx.notify();
            }
            WorkspaceAction::RemovePromptAttachment { index } => {
                if *index < self.prompt_attachments.len() {
                    self.prompt_attachments.remove(*index);
                }
                ctx.notify();
            }
            WorkspaceAction::TogglePromptVoiceInput => {
                self.toggle_prompt_voice_input(ctx);
            }
            WorkspaceAction::TogglePromptRemote => {
                self.prompt_device_remote_open = !self.prompt_device_remote_open;
                ctx.notify();
            }
            WorkspaceAction::ConnectPromptSsh => {
                self.prompt_menu = None;
                self.prompt_device_remote_open = false;
                ctx.dispatch_typed_action_deferred(WorkspaceAction::ShowProjectSsh);
            }
            WorkspaceAction::OpenNewWorktreeFromPrompt => {
                if self.worktree_busy || !self.prompt_worktree_available() {
                    return;
                }
                self.worktree_rename_branch = false;
                self.prompt_menu = None;
                self.worktree_start_branch = None;
                self.prompt_selected_worktree = None;
                ctx.notify();
            }
            WorkspaceAction::SelectPromptCurrentCheckout => {
                self.prompt_menu = None;
                self.prompt_selected_worktree = self.selected_project_root();
                self.prompt_branch = self
                    .prompt_selected_worktree
                    .as_ref()
                    .and_then(|root| local_branch_name(root));
                self.worktree_start_branch = None;
                self.refresh_creation_changes(ctx);
                ctx.notify();
            }
            WorkspaceAction::CancelReviewSetup => {
                #[cfg(not(target_family = "wasm"))]
                self.cancel_review_setup(ctx);
            }
            WorkspaceAction::SubmitPrompt => {
                #[cfg(not(target_family = "wasm"))]
                if self.review_setup.is_some() {
                    self.start_review_setup(ctx);
                    return;
                }
                if self.project_start_busy {
                    return;
                }
                let prompt_root = self
                    .prompt_selected_worktree
                    .clone()
                    .or_else(|| self.selected_project_root());
                let machine = self.machine_agents(prompt_root.as_deref(), ctx);
                if self.prompt_agent != super::super::action::PromptAgent::Dragent {
                    // A project on a machine starts the agent installed there.
                    if let Some(machine) = &machine {
                        let cli = self.prompt_agent.cli().unwrap_or_default();
                        let label = self.prompt_agent.label();
                        if let Some(problem) = self.machine_agent_problem(machine, cli, label, ctx)
                        {
                            self.project_start_error = Some(problem);
                            ctx.notify();
                            return;
                        }
                    }
                }
                let check_local_agent = machine.is_none()
                    && self.prompt_agent != super::super::action::PromptAgent::Dragent;
                let prompt_text = self.prompt_text.trim().to_string();
                if prompt_text.is_empty()
                    && self.prompt_attachments.is_empty()
                    && self.prompt_links.is_empty()
                {
                    // Nothing to work on, whichever agent is picked.
                    return;
                }
                // A team: the picked agent leads; its kind and the chosen
                // helpers do the work.
                let team_roster: Option<Vec<String>> = if self.prompt_team {
                    if let Some(problem) = super::super::team_prompt::team_problem(
                        self.prompt_agent,
                        &prompt_text,
                        machine.is_some(),
                    ) {
                        self.project_start_error = Some(problem);
                        ctx.notify();
                        return;
                    }
                    #[cfg(not(target_family = "wasm"))]
                    if self.team_needs_account(ctx) {
                        return;
                    }
                    Some(super::super::team_prompt::roster(
                        self.prompt_agent,
                        &self.prompt_team_agents,
                    ))
                } else {
                    None
                };
                let team_project = self.selected_project_root();
                let team_cost = self.prompt_team_cost;
                let workspace_name = self
                    .prompt_links
                    .iter()
                    .find(|link| link.kind == super::super::project_links::LinkKind::PullRequest)
                    .and_then(|link| {
                        super::super::project_naming::workspace_title_from_prompt(&format!(
                            "{}: {}",
                            link.identifier, link.title
                        ))
                    })
                    .or_else(|| {
                        super::super::project_naming::workspace_title_from_prompt(&prompt_text)
                    })
                    .or_else(|| {
                        self.prompt_links.first().and_then(|link| {
                            super::super::project_naming::workspace_title_from_prompt(&format!(
                                "{}: {}",
                                link.identifier, link.title
                            ))
                        })
                    });
                let prompt = super::super::project_links::prompt_with_links(
                    &prompt_text,
                    &self.prompt_links,
                );
                let naming_prompt = self
                    .prompt_links
                    .first()
                    .map(|link| link.title.trim().to_string())
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| prompt_text.clone());
                let naming_agent = self.prompt_agent;
                // An issue names the work itself: its tracker's branch, and
                // its key and title.
                let issue_names = self.prompt_links.iter().find_map(|link| {
                    let branch = link.branch.clone()?;
                    let title = super::super::project_naming::workspace_title_from_prompt(
                        &format!("{}: {}", link.identifier, link.title),
                    )?;
                    Some(super::super::project_workspace_creation::WorkspaceNames { title, branch })
                });
                // A task being started names it the same way: its key and
                // title, on the task's branch.
                let started_task = self.prompt_task.clone();
                let issue_names = issue_names.or_else(|| {
                    let task = started_task.as_ref()?;
                    let title = super::super::project_naming::workspace_title_from_prompt(
                        &format!("{}: {}", task.key, task.title),
                    )?;
                    Some(super::super::project_workspace_creation::WorkspaceNames {
                        title,
                        branch: dragent_tasks::branch_name(&task.key, &task.title),
                    })
                });
                let linked_issues: Vec<_> = self
                    .prompt_links
                    .iter()
                    .filter_map(super::super::project_links::PromptLink::linked_issue)
                    .collect();
                // Without a commit to branch from there is no worktree to
                // create: the work starts in the project's own folder.
                let selected_checkout =
                    self.prompt_selected_worktree.is_some() || !self.prompt_worktree_available();
                // Only a new worktree is the issue's own workspace.
                let record_issues = !selected_checkout && !linked_issues.is_empty();
                let base_branch = self.worktree_start_branch.clone();
                // Chosen for this workspace only: the next one starts from the defaults.
                let member_bases = std::mem::take(&mut self.creation_member_bases);
                let Some(project_root) = self
                    .prompt_selected_worktree
                    .clone()
                    .or_else(|| self.selected_project_root())
                    .filter(|root| root.is_dir())
                else {
                    self.project_start_error = Some(crate::i18n::translate("workspace.action_projects.choose-a-project-before-sending", "Choose a project before sending.").into());
                    ctx.notify();
                    return;
                };
                // A multi-repo project materializes a task folder (one
                // worktree per git member on the workspace branch, links
                // for the rest) instead of a single worktree. A plain
                // anchor has no worktree of its own, so it counts as
                // task-folder creation here even though no single
                // worktree could be offered for it. The selected
                // worktree never suppresses this: the composer sets one
                // to the anchor on open, and letting it win opened the
                // agent in the anchor itself, editing member originals.
                // Only an already-materialized task folder (selected as
                // the checkout to work in) stays a selected checkout.
                // If materialization fails below, creation fails closed
                // with the surfaced error — never the anchor/originals.
                let all_task_members = super::super::task_folder::project_members(&project_root);
                let creation_plan = super::super::task_folder::composer_creation_plan(
                    &project_root,
                    &all_task_members,
                    self.prompt_selected_worktree.as_deref(),
                    self.prompt_worktree_available(),
                    super::super::task_folder::manifest_for(&project_root).is_some(),
                );
                let task_folder_project = creation_plan.task_folder_project;
                let selected_checkout = creation_plan.selected_checkout;
                let record_issues = record_issues || task_folder_project;
                let task_members = if selected_checkout {
                    Vec::new()
                } else {
                    all_task_members
                };
                self.project_start_busy = true;
                self.project_start_error = None;
                self.prompt_menu = None;
                ctx.notify();
                let team_title = prompt_text.clone();
                let agent_names_it = issue_names.is_none() && !selected_checkout;
                let naming_prompt_for_start = naming_prompt.clone();
                ctx.spawn(
                    async move {
                        // Executable discovery probes the login shell and npm.
                        // Run it after marking busy, off the UI thread, so the
                        // send button can repaint immediately.
                        if check_local_agent
                            && !tokio::task::spawn_blocking(move || {
                                prompt_agent_interactive_command(naming_agent).is_some()
                            })
                            .await
                            .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_prompt.couldnt-check-agent", "Couldn't check the agent: {error}", &[("error", &error.to_string())]))?
                        {
                            return Err(PromptStartFailure::AgentUnavailable);
                        }
                        // The team first: without the background service
                        // there's no team to lead, and nothing is created.
                        let team = match team_roster {
                            Some(roster) => {
                                let project = team_project.unwrap_or_else(|| project_root.clone());
                                let team = tokio::task::spawn_blocking(move || {
                                    crate::cli::team::create_for_app(&team_title, &project, &roster, team_cost)
                                })
                                .await
                                .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_prompt.couldnt-start-team", "Couldn't start the team: {error}", &[("error", &error.to_string())]))?
                                .map_err(|error| crate::i18n::translate_fmt("workspace.action_projects.dispatch_prompt.couldnt-start-team", "Couldn't start the team: {error}", &[("error", &error.to_string())]))?;
                                Some(team)
                            }
                            None => None,
                        };
                        if selected_checkout {
                            let branch = local_branch_name(&project_root)
                                .unwrap_or_else(|| "local branch".into());
                            Ok((project_root, branch, None, team))
                        } else {
                            // The agent starts now, under a readable name; it
                            // names the work properly once it has started.
                            let names = async {
                                issue_names.unwrap_or_else(|| {
                                    super::super::project_workspace_creation::provisional_names(
                                        &naming_prompt_for_start,
                                    )
                                })
                            };
                            if task_folder_project {
                                let names = names.await;
                                let root = project_root.clone();
                                let branch_name = names.branch.clone();
                                // Bases chosen per repository on this screen
                                // win over the project's defaults.
                                let mut members = task_members.clone();
                                for member in members.iter_mut() {
                                    if let Some(base) = member_bases.get(&member.source_path) {
                                        member.base_branch = Some(base.clone());
                                    }
                                }
                                let selected = base_branch.clone();
                                let manifest = tokio::task::spawn_blocking(move || {
                                    super::super::task_folder::materialize_for_project(
                                        &root,
                                        &members,
                                        &branch_name,
                                        selected.as_deref(),
                                    )
                                })
                                .await
                                .map_err(|error| crate::i18n::translate_fmt("workspace.task_folder.could-not-create-task-folder", "Could not create task folder: {error}", &[("error", &error.to_string())]))??;
                                let path = std::path::PathBuf::from(&manifest.task_root);
                                let branch = manifest.branch.clone();
                                // wait_for_setup: the creation flow awaits
                                // init here, before the agent opens.
                                let init_path = path.clone();
                                tokio::task::spawn_blocking(move || {
                                    super::super::workspace_setup::init_at_creation(&init_path, true)
                                })
                                .await
                                .ok();
                                return Ok((path, branch, Some(names.title), team));
                            }
                            let base = project_root.clone();
                            let start = tokio::task::spawn_blocking(move || {
                                super::super::project_workspace_creation::latest_start_point(
                                    &base,
                                    base_branch.as_deref(),
                                )
                            });
                            let (names, start) = tokio::join!(names, start);
                            let start = start.map_err(|error| {
                                crate::i18n::translate_fmt("workspace.action_projects.dispatch_prompt.could-not-prepare-worktree", "Could not prepare worktree: {error}", &[("error", &error.to_string())])
                            })??;
                            let root = project_root.clone();
                            let branch_name = names.branch.clone();
                            let (path, branch) = tokio::task::spawn_blocking(move || {
                                super::super::project_workspace_creation::create_worktree(
                                    &root,
                                    &branch_name,
                                    &start,
                                )
                            })
                            .await
                            .map_err(|error| crate::i18n::translate_fmt("workspace.workspace_move.could-not-create-worktree", "Could not create the worktree: {error}", &[("error", &error.to_string())]))??;
                            // wait_for_setup: awaited here so the first
                            // agent starts only after setup completes.
                            let init_path = path.clone();
                            tokio::task::spawn_blocking(move || {
                                super::super::workspace_setup::init_at_creation(&init_path, false)
                            })
                            .await
                            .ok();
                            Ok((path, branch, Some(names.title), team))
                        }
                    },
                    move |view,
                          result: Result<
                        (PathBuf, String, Option<String>, Option<dragent_host::team::Team>),
                        PromptStartFailure,
                    >,
                          ctx| {
                        view.project_start_busy = false;
                        match result {
                            Ok((root, branch, generated_title, team)) => {
                                // A new worktree remembers the issues it was
                                // started from (its header shows them).
                                if record_issues {
                                    if let Err(error) =
                                        crate::integrations::links::record(&root, linked_issues)
                                    {
                                        log::warn!("[workspace] {error}");
                                    }
                                }
                                // A coding agent that leads gets the request with
                                // its team and how to lead it; Dragent's own agent
                                // just the request (it's told the rest in its
                                // instructions while it leads).
                                let (prompt, lead_of) = match team {
                                    Some(team) if view.prompt_agent == super::super::action::PromptAgent::Dragent => {
                                        (prompt, Some(team.id))
                                    }
                                    Some(team) => (crate::cli::team::lead_prompt(&crate::team_source::native_team(&team), &prompt), Some(team.id)),
                                    None => (prompt, None),
                                };
                                #[cfg(not(target_family = "wasm"))]
                                if let Some(task) = started_task {
                                    view.prompt_task = None;
                                    view.link_started_task(task, &root, &branch, ctx);
                                }
                                let title = generated_title.or(workspace_name);
                                let naming = agent_names_it.then(|| {
                                    (root.clone(), branch.clone(), title.clone(), lead_of.clone())
                                });
                                // A team just started: show its Board, where
                                // the lead's planning shows, not its terminal.
                                let board = lead_of.clone();
                                let lifecycle_root = root.clone();
                                view.finish_project_prompt_workspace(
                                    root,
                                    branch,
                                    prompt,
                                    title,
                                    lead_of,
                                    ctx,
                                );
                                // Ask-policy creation prompt + default tabs
                                // on first activation of the new workspace.
                                view.note_creation_setup_prompt(&lifecycle_root, ctx);
                                view.maybe_create_default_tabs_at(&lifecycle_root, ctx);
                                view.maybe_run_create_action_at(&lifecycle_root, ctx);
                                if let Some((root, branch, title, team)) = naming {
                                    view.name_workspace_with_agent(
                                        root,
                                        branch,
                                        title,
                                        naming_prompt,
                                        naming_agent,
                                        team,
                                        ctx,
                                    );
                                }
                                #[cfg(not(target_family = "wasm"))]
                                if let Some(team) = board {
                                    view.open_team_board(team, ctx);
                                }
                                #[cfg(not(target_family = "wasm"))]
                                view.start_next_queued_task(ctx);
                            }
                            Err(error) => {
                                view.project_start_error = Some(match error {
                                    PromptStartFailure::AgentUnavailable => {
                                        view.prompt_installed_agents.remove(&naming_agent);
                                        crate::i18n::translate_fmt("workspace.action_projects.dispatch_prompt.agent-not-installed-select-again", "{agent} is not installed. Select it again to open the installer.", &[("agent", naming_agent.label())])
                                    }
                                    PromptStartFailure::Other(message) => message,
                                });
                                ctx.notify();
                            }
                        }
                    },
                );
            }
            _ => {}
        }
    }
}
