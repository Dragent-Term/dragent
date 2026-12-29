//! Moved verbatim from `action_projects.rs` (pure-move split for the
//! 1500-line limit; private items raised to `pub(super)`, `super::`
//! paths repointed one level up). No behaviour change.

use super::super::share_sheet;
use super::super::installs::What;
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
    pub(crate) fn refresh_prompt_agents(&mut self, ctx: &mut ViewContext<Self>) {
        // A pass can outlast the gap between refresh triggers (tab switches,
        // opening the rail) on a slow machine. Restarting it would discard
        // every result and leave the rail "checking…" indefinitely, so a
        // request made meanwhile runs once after the current pass instead.
        if self.prompt_agent_refresh_in_flight {
            self.prompt_agent_refresh_pending = true;
            return;
        }
        self.start_prompt_agent_refresh(true, ctx);
    }

    fn start_prompt_agent_refresh(&mut self, show_checking: bool, ctx: &mut ViewContext<Self>) {
        self.prompt_agent_refresh_in_flight = true;
        self.prompt_agent_check_generation = self.prompt_agent_check_generation.wrapping_add(1);
        let generation = self.prompt_agent_check_generation;
        if show_checking {
            self.prompt_agent_checking = true;
        }
        ctx.spawn(
            async {
                let settings = crate::setup::UiSettings::load();
                (
                    detect_prompt_agents(),
                    super::super::agent_definition::detect_custom_agents(&settings),
                    settings.custom_agents,
                )
            },
            move |view, (installed, custom_installed, customs), ctx| {
                view.prompt_agent_refresh_in_flight = false;
                // An install check started meanwhile owns the newer result.
                if view.prompt_agent_check_generation == generation {
                    // Reflect binaries that can actually launch; a placeholder on PATH
                    // must not keep an unavailable agent selectable.
                    #[cfg(not(target_family = "wasm"))]
                    super::super::cli_workers::remember_installed_agents(&installed);
                    view.prompt_installed_agents = installed;
                    view.custom_installed_agents = custom_installed;
                    view.cached_custom_agents = customs;
                    view.prompt_agent_checking = false;
                    #[cfg(not(target_family = "wasm"))]
                    {
                        view.sync_automation_agents(ctx);
                        view.look_who_is_signed_in(false, ctx);
                    }
                    view.sync_left_panel(ctx);
                    ctx.notify();
                }
                // The follow-up keeps showing these results while it runs.
                if std::mem::take(&mut view.prompt_agent_refresh_pending) {
                    view.start_prompt_agent_refresh(false, ctx);
                }
            },
        );
    }

    pub(in crate::workspace) fn open_prompt_agent_install(
        &mut self,
        agent: super::super::action::PromptAgent,
        ctx: &mut ViewContext<Self>,
    ) {
        let settings = crate::setup::UiSettings::load();
        if settings
            .agent_command_configs
            .contains_key(agent.command_key())
            && agent_command_config(agent, &settings).validate().is_ok()
        {
            self.turn_prompt_to(agent);
            self.prompt_menu = None;
            ctx.notify();
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        if crate::agent_setup::alone(agent) {
            return self.set_up_agent(Some(agent), ctx);
        }
        let Some(command) = agent.install_command() else {
            self.close_prompt_agent_install(ctx);
            self.prompt_install_error = Some(crate::i18n::translate_fmt("workspace.action_projects.prompt_agents.no-automatic-installer-cli", "{agent} does not publish an automatic installer. Install its CLI, then choose Check again.", &[("agent", agent.label())]));
            self.prompt_install_agent = Some(agent);
            self.prompt_menu = None;
            ctx.notify();
            return;
        };
        // Checked for npm and a folder it may write to, where that is known.
        let checked = agent.cli().filter(|_| cfg!(unix)).and_then(|cli| {
            use crate::settings::tool_catalog::{recommended, Os};
            recommended(cli, Os::of(std::env::consts::OS)).map(|method| method.install)
        });
        // Rovo's signs in as well.
        let asks = agent == super::super::action::PromptAgent::Rovo;
        let command = checked.unwrap_or_else(|| command.to_string());
        self.begin_install(What::Agent(agent), command, None, asks, ctx);
    }

    /// Install a user-provided custom agent in the background, like a
    /// built-in one.
    pub(super) fn open_custom_agent_install(
        &mut self,
        agent_id: String,
        ctx: &mut ViewContext<Self>,
    ) {
        use super::super::agent_definition::custom_id;
        let settings = crate::setup::UiSettings::load();
        let Some(custom) = settings
            .custom_agents
            .iter()
            .find(|custom| custom_id(&custom.id) == agent_id)
            .cloned()
        else {
            return;
        };
        let command = custom
            .install_command
            .clone()
            .filter(|command| !command.trim().is_empty());
        let Some(command) = command else {
            self.close_prompt_agent_install(ctx);
            self.custom_install_agent = Some(custom.clone());
            self.prompt_install_error = Some(crate::i18n::translate_fmt("workspace.action_projects.prompt_agents.no-automatic-installer-command", "{agent} does not publish an automatic installer. Install its command, then choose Check again.", &[("agent", custom.name.as_str())]));
            self.prompt_menu = None;
            ctx.notify();
            return;
        };
        self.begin_install(What::Custom(custom), command, None, false, ctx);
    }

    /// The terminal over the page, running `command` in `cwd` (home by
    /// default). Closes the one shown before.
    pub(in crate::workspace) fn create_installer_terminal(
        &mut self,
        cwd: Option<PathBuf>,
        command: &str,
        ctx: &mut ViewContext<Self>,
    ) -> (ViewHandle<TerminalView>, u64) {
        self.close_prompt_agent_install(ctx);
        self.prompt_menu = None;
        self.prompt_install_error = None;
        self.prompt_install_generation = self.prompt_install_generation.wrapping_add(1);
        let terminal = self.new_installer_terminal(cwd, command, true, ctx);
        self.prompt_install_terminal = Some(terminal.clone());
        (terminal, self.prompt_install_generation)
    }

    /// A terminal of no tab, running `command` in `cwd` (home by default). A
    /// remote stand-in folder puts it on that machine. Out of sight, it takes
    /// neither the keyboard nor a place in the person's command history.
    pub(in crate::workspace) fn new_installer_terminal(
        &mut self,
        cwd: Option<PathBuf>,
        command: &str,
        in_sight: bool,
        ctx: &mut ViewContext<Self>,
    ) -> ViewHandle<TerminalView> {
        let cwd = cwd.unwrap_or_else(|| {
            dirs::home_dir()
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(std::env::temp_dir)
        });
        let remote = crate::remote_fs::resolve(&cwd).is_some();
        #[cfg(not(test))]
        let terminal = match self.create_host_auxiliary_pane(cwd, ctx) {
            super::super::pane::WorkspacePane::Terminal(terminal) => terminal,
            super::super::pane::WorkspacePane::Settings(_)
            | super::super::pane::WorkspacePane::Browser(_)
            | super::super::pane::WorkspacePane::Chat(_) => {
                unreachable!("installer terminal")
            }
        };
        #[cfg(test)]
        let terminal =
            ctx.add_typed_action_view(|terminal_ctx| TerminalView::new(cwd, None, terminal_ctx));
        #[cfg(test)]
        terminal.read(ctx, |view, _| view.terminal_model()).read(ctx, |model, _| model.starting_for_test());
        let theme = self.theme;
        ctx.update_view(&terminal, |view, terminal_ctx| {
            view.set_theme(theme, terminal_ctx);
            // Whatever this terminal opens goes to the system browser.
            let shell = view
                .launch_shell
                .clone()
                .unwrap_or_else(|| dragent_pty::resolve_shell(None));
            view.use_system_browser(popup_shell_setup(&shell, remote));
            match in_sight {
                true => view.submit_shell_command(command, terminal_ctx),
                false => {
                    let (width, height) = super::super::project_prompt::POPUP_TERMINAL;
                    view.size_for(width, height, terminal_ctx);
                    view.submit_shell_command_preserving_focus_no_history(command, terminal_ctx)
                }
            }
        });
        terminal
    }

    /// Run a page's interactive command without changing the active workspace,
    /// saving a tab, or navigating away from the page. Remote aliases preserve
    /// the owning machine through the existing auxiliary terminal runtime.
    pub(crate) fn prompt_context_root(&self) -> Option<PathBuf> {
        #[cfg(not(target_family = "wasm"))]
        if let Some(review) = &self.review_setup {
            return Some(review.target.root.clone());
        }
        self.active_project_root()
    }

    pub(crate) fn open_page_command_terminal(
        &mut self,
        title: &str,
        cwd: Option<PathBuf>,
        command: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        let location = cwd
            .as_deref()
            .and_then(crate::remote_fs::resolve)
            .map(|remote| format!("SSH machine {}", remote.machine_id))
            .unwrap_or_else(|| crate::i18n::translate("workspace.provider_sign_in.this-computer-lower", "this computer"));
        if let Some(root) = &cwd {
            crate::remote_fs::ensure_stand_in(root);
        }
        let (terminal, generation) = self.create_installer_terminal(cwd, command, ctx);
        self.page_command = Some((title.into(), crate::i18n::translate_fmt("workspace.action_projects.prompt_agents.running-on-location", "Running on {location}. Answer prompts here, then close this window to return to the page.", &[("location", location.as_str())])));
        let model = terminal.read(ctx, |view, _| view.terminal_model());
        ctx.subscribe_to_model(&model, move |view, _, event, ctx| {
            if view.prompt_install_generation != generation || view.page_command.is_none() {
                return;
            }
            if let TerminalEvent::BlockCompleted { context } = event {
                #[cfg(not(target_family = "wasm"))]
                view.chat_looks_again(ctx);
                #[cfg(not(target_family = "wasm"))]
                if context.success() && view.pull_requests_open {
                    ctx.update_view(&view.pull_requests_view, |page, c| {
                        page.handle_action(&crate::pull_requests::Action::Refresh, c)
                    });
                }
            }
        });
        ctx.focus(&terminal);
        ctx.notify();
    }

    pub(super) fn check_prompt_agent_install(&mut self, ctx: &mut ViewContext<Self>) {
        use super::super::agent_definition::{custom_id, detect_custom_agents};
        if let Some(id) = self.installs.shown {
            self.check_install(id, ctx);
            return;
        }
        // Customs resolve through their own subject first; builtins keep
        // the established path. Either may be absent (stale button).
        if let Some(custom) = self.custom_install_agent.clone() {
            self.prompt_agent_check_generation = self.prompt_agent_check_generation.wrapping_add(1);
            let generation = self.prompt_agent_check_generation;
            let install_generation = self.prompt_install_generation;
            self.prompt_agent_checking = true;
            ctx.spawn(
                async {
                    let settings = crate::setup::UiSettings::load();
                    (
                        detect_custom_agents(&settings),
                        settings.custom_agents,
                    )
                },
                move |view, (installed, customs), ctx| {
                    if view.prompt_agent_check_generation != generation
                        || view.prompt_install_generation != install_generation
                    {
                        return;
                    }
                    view.custom_installed_agents = installed;
                    view.cached_custom_agents = customs;
                    view.prompt_agent_checking = false;
                    if view
                        .custom_installed_agents
                        .contains(&custom_id(&custom.id))
                    {
                        view.close_prompt_agent_install(ctx);
                    } else {
                        view.prompt_install_error = Some(crate::i18n::translate_fmt("workspace.action_projects.prompt_agents.still-not-on-path", "{agent} is still not available on PATH. Finish installation in the terminal, then choose Check again.", &[("agent", custom.name.as_str())]));
                        ctx.notify();
                    }
                },
            );
            return;
        }
        let Some(agent) = self.prompt_install_agent else {
            self.refresh_prompt_agents(ctx);
            return;
        };
        self.prompt_agent_check_generation = self.prompt_agent_check_generation.wrapping_add(1);
        let generation = self.prompt_agent_check_generation;
        let install_generation = self.prompt_install_generation;
        self.prompt_agent_checking = true;
        ctx.spawn(
            async { detect_prompt_agents() },
            move |view, installed, ctx| {
                if view.prompt_agent_check_generation != generation
                    || view.prompt_install_generation != install_generation
                {
                    return;
                }
                #[cfg(not(target_family = "wasm"))]
                super::super::cli_workers::remember_installed_agents(&installed);
                view.prompt_installed_agents = installed;
                view.prompt_agent_checking = false;
                #[cfg(not(target_family = "wasm"))]
                view.sync_automation_agents(ctx);
                if view.prompt_installed_agents.contains(&agent) {
                    view.close_prompt_agent_install(ctx);
                } else {
                    view.prompt_install_error = Some(not_on_path_message(
                        agent.cli().unwrap_or(agent.command_key()),
                    ));
                    ctx.notify();
                }
            },
        );
    }

    pub(in crate::workspace) fn close_prompt_agent_install(&mut self, ctx: &mut ViewContext<Self>) {
        self.prompt_install_generation = self.prompt_install_generation.wrapping_add(1);
        let was_install = self.hide_install(ctx);
        if let Some(terminal) = self.prompt_install_terminal.take() {
            self.close_host_pane_session(terminal.id());
            ctx.update_view(&terminal, |view, _| view.shutdown());
        }
        let was_page_command = self.page_command.take().is_some() || was_install;
        let signing_in =
            self.account_sign_in.take().is_some() | self.provider_sign_in.take().is_some();
        self.prompt_install_agent = None;
        self.custom_install_agent = None;
        self.prompt_install_error = None;
        self.prompt_agent_checking = false;
        if was_page_command {
            if self.settings_open {
                ctx.focus(&self.settings_view);
            } else {
                ctx.focus_self();
            }
            #[cfg(not(target_family = "wasm"))]
            if self.pull_requests_open {
                ctx.update_view(&self.pull_requests_view, |page, c| {
                    page.handle_action(&crate::pull_requests::Action::Refresh, c)
                });
                ctx.focus(&self.pull_requests_view);
            }
        }
        if signing_in {
            ctx.update_view(&self.settings_view, |page, c| {
                page.handle_agent_account(&crate::settings::AccountAction::SignInFinished, c)
            });
        }
        ctx.notify();
    }
}

/// The shell statement giving the pop-up terminal over a page the system
/// browser as `BROWSER`, for a terminal running `shell`. A terminal on a
/// remote machine keeps that machine's own: its system browser isn't the
/// person's (links it shows still open in theirs).
fn popup_shell_setup(shell: &str, remote: bool) -> Option<String> {
    if remote {
        return None;
    }
    #[cfg(not(target_family = "wasm"))]
    {
        dragent_host::terminals::system_browser_entry(
            dragent_shell_hooks::ShellKind::from_program(shell),
            std::env::consts::OS,
        )
    }
    #[cfg(target_family = "wasm")]
    {
        let _ = shell;
        None
    }
}

#[cfg(test)]
mod popup_terminal_tests {
    use super::popup_shell_setup;

    #[test]
    fn the_popup_terminal_opens_pages_in_the_system_browser() {
        let setup = popup_shell_setup("/bin/zsh", false).expect("zsh gets a statement");
        assert!(!setup.contains("dragent"), "{setup}");
        if cfg!(target_os = "macos") {
            assert_eq!(setup, "export BROWSER=open; ");
        } else if cfg!(windows) {
            assert_eq!(setup, "unset BROWSER; ");
        } else {
            assert_eq!(setup, "export BROWSER=xdg-open; ");
        }
        assert!(popup_shell_setup("pwsh", false).is_some());
        // A remote machine keeps its own BROWSER.
        assert_eq!(popup_shell_setup("/bin/zsh", true), None);
    }
}
