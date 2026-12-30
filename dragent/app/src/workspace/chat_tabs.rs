//! Agent chat tabs in the workspace: opening, one tab per chat, their state
//! in the sidebar and notifications, and asking before one closes at work.
//! The tab itself is [`crate::chat::tab`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use dragent_host::chat::ChatState;
use dragent_workspace_model::{
    Project, SurfaceBinding, SurfaceDescriptor, SurfaceId, SurfaceKey, SurfaceKind, SurfaceScope,
};
use uuid::Uuid;
use warpui::elements::{Element, ParentElement, Stack};
use warpui::{
    AppContext, EntityId, ReadView, TypedActionView, UpdateView, ViewContext, ViewHandle, WindowId,
};
use warpui_core::elements::{EventDispatchMode, MouseStateHandle};

use super::pane::WorkspacePane;
use super::view::{PaneTab, WorkspaceView};
use super::workspace_tab_strip::{SurfaceChip, SurfaceChipIcon};
use super::worktree_status::{AgentStopState, WorktreeAgentStatus};
use super::{AgentImage, WorkspaceAction};
use crate::chat::tab::link::{host_of, CloseHandle};
use crate::chat::tab::state::Happened;
use crate::chat::tab::view::Opening;
use crate::chat::tab::{close_prompt, Address, ChatTabEvent, ChatTabView};
use crate::icons::AppIcon;
use crate::notifications::Kind;
use crate::theme::Theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatTabAction {
    New,
    /// A shared chat was opened from its link.
    OpenShared,
    /// The answer to "still working": stop and close, or keep it open.
    AnswerClose {
        stop: bool,
    },
    /// The alert about a snoozed chat that is back was clicked.
    Back(Uuid),
    /// Show or hide the chat's agents, to choose who goes on in a terminal.
    ChooseAgent,
    /// A copy of the chat in front goes on in a terminal, with this agent.
    ContinueInTerminal(super::action::PromptAgent),
    /// The terminal agent in front goes on in a chat.
    ContinueInChat,
}

/// Open the shared chat whose link was just followed, in the window in front.
/// With no window up yet the link waits, and the next one opens it.
pub(crate) fn open_shared_chat(ctx: &mut AppContext) {
    let windows: Vec<WindowId> = ctx
        .windows()
        .active_window()
        .into_iter()
        .chain(ctx.window_ids())
        .collect();
    let workspace = windows.into_iter().find_map(|window| {
        ctx.views_of_type::<WorkspaceView>(window)?
            .into_iter()
            .next()
    });
    if let Some(workspace) = workspace {
        ctx.update_view(&workspace, |workspace, ctx| {
            workspace.handle_chat_action(ChatTabAction::OpenShared, ctx)
        });
    }
}

/// Closing that waits for the person's answer.
struct Asked {
    action: WorkspaceAction,
    panes: Vec<Uuid>,
    names: Vec<String>,
}

#[derive(Default)]
pub(crate) struct ChatTabs {
    asked: Option<Asked>,
    /// Chats that may close although their agent works.
    let_go: HashSet<Uuid>,
    /// The chat's agents are shown, to go on in a terminal.
    pub(super) choosing: bool,
    /// Terminals that went on from a chat, by pane.
    pub(super) copies: HashMap<Uuid, Uuid>,
    /// A conversation is on its way to a terminal or a chat.
    pub(super) moving: bool,
    /// Home's folder is being made ready for a new chat.
    pub(super) home_coming: bool,
    /// A new tab strip's first, still empty tab, and what it is for.
    pub(super) place: Option<super::open_in_owner::Place>,
    /// Opens once the person trusts its project.
    pub(super) after_trust: Option<super::open_in_owner::AfterTrust>,
    /// The saved chat that was asked for last: it ends up in front.
    pub(super) asked_last: Option<Uuid>,
    buttons: [MouseStateHandle; 2],
}

impl ChatTabs {
    /// With the terminals that went on from a chat, as they were saved.
    pub(super) fn restored(copies: &std::collections::BTreeMap<Uuid, Uuid>) -> Self {
        let copies = copies.iter().map(|(pane, chat)| (*pane, *chat)).collect();
        Self { copies, ..Self::default() }
    }

    /// Pane `pane` may close although its agent works.
    pub(super) fn let_go(&mut self, pane: Uuid) {
        self.let_go.insert(pane);
    }
}

/// An open chat tab, in any window.
struct Open {
    window: WindowId,
    pane: Uuid,
    handle: CloseHandle,
}

/// By workspace view and tab.
fn open_tabs() -> MutexGuard<'static, HashMap<(EntityId, usize), Open>> {
    static OPEN: OnceLock<Mutex<HashMap<(EntityId, usize), Open>>> = OnceLock::new();
    OPEN.get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The chat tab the person was in last: its workspace view and tab.
fn last_used() -> MutexGuard<'static, Option<(EntityId, usize)>> {
    static LAST: Mutex<Option<(EntityId, usize)>> = Mutex::new(None);
    LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Bring the chat the person was in last to the front: its view and tab.
/// `None` when no chat is open.
#[cfg(not(target_family = "wasm"))]
pub(super) fn show_last_chat(ctx: &mut AppContext) -> Option<ViewHandle<ChatTabView>> {
    let last = *last_used();
    let windows: Vec<WindowId> = ctx.window_ids().collect();
    let (view, window, pane) = {
        let open = open_tabs();
        let here = |key: &(EntityId, usize)| open.get(key).filter(|open| windows.contains(&open.window)).is_some();
        let key = last.filter(here).or_else(|| open.keys().copied().find(here))?;
        let found = open.get(&key)?;
        (key.0, found.window, found.pane)
    };
    let workspace = ctx.views_of_type::<WorkspaceView>(window)?.into_iter().find(|other| other.id() == view)?;
    let action = WorkspaceAction::OpenAgentPane { pane: pane.to_string() };
    ctx.update_view(&workspace, |workspace, ctx| workspace.handle_action(&action, ctx));
    ctx.windows().show_window_and_focus_app(window);
    workspace.read(ctx, |workspace, ctx| {
        let mut panes = workspace.surfaces().flat_map(|(_, panes)| panes.iter());
        panes.find_map(|tab| match &tab.pane {
            WorkspacePane::Chat(chat) if tab.pane.pane_uuid(ctx) == pane => Some(chat.clone()),
            _ => None,
        })
    })
}

/// Chats open in a tab now, in any window.
#[cfg(not(target_family = "wasm"))]
pub(super) fn open_chats() -> HashSet<Uuid> {
    open_tabs()
        .values()
        .filter_map(|open| open.handle.chat())
        .collect()
}

/// Where `chat` is open: the workspace view, its window and the pane.
pub(super) fn place_of(
    chat: Uuid,
    ctx: &AppContext,
) -> Option<(EntityId, WindowId, Uuid)> {
    let windows: Vec<WindowId> = ctx.window_ids().collect();
    open_tabs()
        .iter()
        .find(|(_, open)| open.handle.chat() == Some(chat) && windows.contains(&open.window))
        .map(|((view, _), open)| (*view, open.window, open.pane))
}

/// The pane showing chat `id`, or `id` itself, which is then a pane's. Teams
/// know a chat by its own id.
pub(super) fn pane_of(id: Uuid) -> Uuid {
    open_tabs()
        .values()
        .find(|open| open.handle.chat() == Some(id))
        .map_or(id, |open| open.pane)
}

/// Tab `tab` is closed for good: its agent stops, the chat stays saved.
pub(super) fn close(view: EntityId, tab: usize) {
    if let Some(open) = open_tabs().remove(&(view, tab)) {
        // A chat that was never started can't be opened again.
        if open.handle.chat().is_none() {
            crate::bg::detach(move || crate::chat::tab::drafts::forget(open.pane));
        }
        open.handle.close();
    }
}

pub(super) fn surface_descriptor(chat: &ChatTabView) -> SurfaceDescriptor {
    let pane_id = chat.pane_uuid();
    let root = chat
        .project_root()
        .unwrap_or_else(|| chat.folder().to_path_buf());
    let project_id = Project::new_for_organisation(&dragent_persistence::current_org(), root, 0).id;
    SurfaceDescriptor::with_id(
        SurfaceId(pane_id),
        SurfaceKey::new(
            SurfaceKind::Custom,
            SurfaceScope::Project { project_id },
            SurfaceBinding::TerminalPane { pane_id },
        ),
        0,
    )
}

pub(super) fn chip<C: ReadView>(
    chat: &ViewHandle<ChatTabView>,
    ctx: &C,
    is_dark: bool,
) -> SurfaceChip {
    chat.read(ctx, |chat, _| SurfaceChip {
        label: chat.title(),
        icon: match super::builtin_image_for_cli(chat.agent(), is_dark) {
            Some(AgentImage::Bundled(path)) => SurfaceChipIcon::Asset(path),
            Some(AgentImage::File(path)) => SurfaceChipIcon::File(path),
            None => SurfaceChipIcon::App(AppIcon::Agent),
        },
    })
}

/// The same marks a terminal agent has.
pub(super) fn status<C: ReadView>(
    chat: &ViewHandle<ChatTabView>,
    stop: Option<&AgentStopState>,
    ctx: &C,
) -> WorktreeAgentStatus {
    chat.read(ctx, |chat, _| {
        status_of(chat.state(), chat.working(), chat.agent_name(), stop)
    })
}

fn status_of(
    state: ChatState,
    working: bool,
    agent: String,
    stop: Option<&AgentStopState>,
) -> WorktreeAgentStatus {
    match stop {
        _ if state == ChatState::NeedsYou => WorktreeAgentStatus::Permission,
        _ if working => WorktreeAgentStatus::Working { label: agent },
        Some(stop) if stop.stopped_at_ms > stop.seen_at_ms && stop.failed => {
            WorktreeAgentStatus::Failed
        }
        Some(stop) if stop.stopped_at_ms > stop.seen_at_ms => WorktreeAgentStatus::Review,
        _ => WorktreeAgentStatus::Idle,
    }
}

pub(super) fn subscribe_chat_pane(
    tab_id: usize,
    chat: &ViewHandle<ChatTabView>,
    ctx: &mut ViewContext<WorkspaceView>,
) {
    let (pane, handle) = chat.read(ctx, |chat, _| (chat.pane_uuid(), chat.close_handle()));
    let window = ctx.window_id();
    open_tabs().insert(
        (ctx.view_id(), tab_id),
        Open {
            window,
            pane,
            handle,
        },
    );
    ctx.subscribe_to_view(chat, move |view, chat, event, ctx| match event {
        ChatTabEvent::Changed => {
            view.refresh_all_tab_titles(ctx);
            view.schedule_left_panel_sync(ctx);
            view.schedule_session_save(ctx);
            ctx.notify();
        }
        ChatTabEvent::Stepped => view.schedule_left_panel_sync(ctx),
        ChatTabEvent::Moved => view.schedule_session_save(ctx),
        // Only while it still has the keyboard, or two panes would take it
        // from each other forever.
        ChatTabEvent::Focused => {
            last_used().replace((ctx.view_id(), tab_id));
            let has_focus = ctx.check_view_or_child_focused(window, &chat.id());
            if has_focus && view.active_tab_id != tab_id && view.terminal_focus_can_activate(tab_id)
            {
                view.select_tab_with_focus(tab_id, false, ctx);
            }
        }
        ChatTabEvent::Happened(happened) => view.chat_happened(tab_id, pane, &chat, happened, ctx),
        ChatTabEvent::Snoozed { until_ms } => view.snooze_tab(tab_id, &chat, Some(*until_ms), ctx),
        ChatTabEvent::OpenFile { path, line, column } => {
            view.open_terminal_detected_path(path.clone(), *line, *column, ctx)
        }
        ChatTabEvent::OpenDiff { path } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            let (repo, rel_path) = repository_and_path(path, &folder);
            view.handle_action(
                &WorkspaceAction::OpenGitDiff {
                    repo,
                    rel_path,
                    staged: false,
                },
                ctx,
            );
        }
        ChatTabEvent::OpenLink(url) => view.open_link(url, ctx),
        ChatTabEvent::DragentSignIn => view.handle_action(&WorkspaceAction::SignInFromHeader, ctx),
        ChatTabEvent::RunInTerminal { title, command } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            view.open_page_command_terminal(title, Some(folder), command, ctx);
        }
        ChatTabEvent::Install { agent } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            view.install_for_chat(agent, folder, ctx);
        }
        ChatTabEvent::SignIn { agent, account, command, before } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            let machine_id = crate::remote_fs::resolve(&folder).map(|there| there.machine_id);
            #[cfg(not(target_family = "wasm"))]
            if machine_id.is_none() && account.is_none() && view.set_up_for_chat(agent, ctx) {
                return;
            }
            let request = super::SignInRequest {
                machine_id,
                provider: agent.clone(),
                target: *account,
                label: String::new(),
                command: command.clone(),
                baseline: before.clone(),
                close_when_connected: true,
                chat: Some(pane),
            };
            view.start_provider_sign_in(request, ctx);
        }
        ChatTabEvent::OpenChat(address, folder) => {
            if let Some(folder) = folder {
                return view.open_chat_in_its_place(address.clone(), folder.clone(), ctx);
            }
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            view.open_chat(address.clone(), Some(folder), ctx);
        }
        ChatTabEvent::NewChatAbout { agent, words } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            let address = Address { chat: None, agent: agent.clone(), reading: None, seen: 0 };
            if let Some(new) = view.open_new_chat(address, Some(folder), ctx) {
                new.update(ctx, |chat, ctx| chat.quote(words, ctx));
            }
        }
        ChatTabEvent::NewChatSaying { agent, text, files } => {
            let folder = chat.read(ctx, |chat, _| chat.folder().to_path_buf());
            let address = Address { chat: None, agent: agent.clone(), reading: None, seen: 0 };
            if let Some(new) = view.open_new_chat(address, Some(folder), ctx) {
                new.update(ctx, |chat, ctx| chat.went_back(text, files.clone(), ctx));
            }
        }
        ChatTabEvent::AskOthers(chats) => view.ask_others(&chat, (window, pane), chats.clone(), ctx),
        #[cfg(not(target_family = "wasm"))]
        ChatTabEvent::PageWanted => view.picture_page_for_message(tab_id, &chat, ctx),
        #[cfg(target_family = "wasm")]
        ChatTabEvent::PageWanted => chat.update(ctx, |chat, ctx| chat.page_came(None, ctx)),
        #[cfg(not(target_family = "wasm"))]
        ChatTabEvent::OpenWorker(session, folder) => view.open_worker(session, folder.clone(), None, ctx),
        #[cfg(target_family = "wasm")]
        ChatTabEvent::OpenWorker(..) => {}
        ChatTabEvent::OpenTeam(team) => {
            view.show_team_board(team.clone(), ctx)
        }
        ChatTabEvent::ProjectsWanted => {
            let projects = view.projects_for_chats(ctx);
            chat.update(ctx, |chat, ctx| chat.projects_came(projects, ctx));
        }
        ChatTabEvent::MoveTo(project) => view.move_new_chat(pane, project.clone(), ctx),
        ChatTabEvent::QuoteInMain(_) => {}
        ChatTabEvent::ViewerChanged => ctx.notify(),
    });
}

/// Diffs are named from the repository's folder.
/// The repository a file named by a chat is in, and its path there. The
/// chat's folder can hold several repositories.
fn repository_and_path(path: &str, folder: &Path) -> (Option<PathBuf>, String) {
    use super::project_sidebar::detect::{find_git_root, normalize_path};
    let full = folder.join(path);
    let parent = full.parent().unwrap_or(folder);
    if let (Some(repo), Some(name)) = (find_git_root(parent), full.file_name()) {
        let place = normalize_path(parent);
        let inside = place.strip_prefix(&repo).or_else(|_| parent.strip_prefix(&repo));
        if let Ok(inside) = inside {
            let path = inside.join(name).to_string_lossy().into_owned();
            return (Some(repo), path);
        }
    }
    let path = full.strip_prefix(folder).unwrap_or(&full);
    (None, path.to_string_lossy().into_owned())
}

impl WorkspaceView {
    /// The chat in pane `pane`, wherever its tab is.
    pub(super) fn chat_in_pane(
        &self,
        pane: Uuid,
        app: &impl warpui::ViewAsRef,
    ) -> Option<ViewHandle<ChatTabView>> {
        self.tabs.iter().find_map(|tab| match &tab.pane {
            WorkspacePane::Chat(chat) if chat.as_ref(app).pane_uuid() == pane => Some(chat.clone()),
            _ => None,
        })
    }

    /// The chat in front may have been waiting for what just ran.
    #[cfg(not(target_family = "wasm"))]
    pub(super) fn chat_looks_again(&mut self, ctx: &mut ViewContext<Self>) {
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id);
        if let Some(WorkspacePane::Chat(chat)) = front.map(|tab| &tab.pane) {
            chat.clone().update(ctx, |chat, ctx| chat.look_again(ctx));
        }
    }

    pub(crate) fn spawn_chat_pane(
        address: Address,
        pane_uuid: Uuid,
        folder: PathBuf,
        project_root: Option<PathBuf>,
        theme: Theme,
        font: warpui::fonts::FamilyId,
        ctx: &mut ViewContext<Self>,
    ) -> WorkspacePane {
        let opening = Opening {
            pane_uuid,
            folder,
            project_root,
            address,
        };
        let chat = ctx.add_typed_action_view(move |ctx| {
            let host = host_of(&opening.folder);
            ChatTabView::new(
                opening,
                host,
                theme,
                crate::fonts::ui_role(font),
                crate::fonts::terminal_role(font),
                ctx,
            )
        });
        WorkspacePane::Chat(chat)
    }

    pub(super) fn handle_chat_action(
        &mut self,
        action: ChatTabAction,
        ctx: &mut ViewContext<Self>,
    ) {
        match action {
            ChatTabAction::New => self.open_chat(
                Address {
                    chat: None,
                    agent: dragent_acp::agents::AGENTS[0].id.to_string(),
                    reading: None,
                    seen: 0,
                },
                None,
                ctx,
            ),
            ChatTabAction::OpenShared => {
                #[cfg(all(feature = "e2ee", not(target_family = "wasm")))]
                self.open_chat(
                    Address {
                        chat: None,
                        agent: crate::chat::tab::share::SHARED_AGENT.to_string(),
                        reading: None,
                        seen: 0,
                    },
                    None,
                    ctx,
                );
            }
            #[cfg(not(target_family = "wasm"))]
            ChatTabAction::Back(chat) => self.open_chat_that_is_back(chat, ctx),
            #[cfg(target_family = "wasm")]
            ChatTabAction::Back(_) => {}
            ChatTabAction::ChooseAgent => {
                self.chat_tabs.choosing = !self.chat_tabs.choosing;
                ctx.notify();
            }
            #[cfg(not(target_family = "wasm"))]
            ChatTabAction::ContinueInTerminal(agent) => self.continue_in_terminal(agent, ctx),
            #[cfg(not(target_family = "wasm"))]
            ChatTabAction::ContinueInChat => self.continue_in_chat(ctx),
            #[cfg(target_family = "wasm")]
            ChatTabAction::ContinueInTerminal(_) | ChatTabAction::ContinueInChat => {}
            ChatTabAction::AnswerClose { stop } => {
                let Some(asked) = self.chat_tabs.asked.take() else {
                    return;
                };
                ctx.notify();
                if stop {
                    self.chat_tabs.let_go.extend(asked.panes);
                    self.handle_action(&asked.action, ctx);
                }
            }
        }
    }

    /// Open a chat in a new workspace tab, or go to the tab it is open in.
    /// A new chat with `path`'s lines `line` to `end_line` in its message box.
    pub(super) fn ask_new_chat_about(
        &mut self,
        path: &std::path::Path,
        line: u32,
        end_line: u32,
        ctx: &mut ViewContext<Self>,
    ) {
        let agent = super::action_projects::default_prompt_agent().command_key();
        let agent = match dragent_acp::agents::is_chat_agent(agent) {
            true => agent,
            false => dragent_acp::agents::AGENTS[0].id,
        };
        let address = Address { chat: None, agent: agent.to_string(), reading: None, seen: 0 };
        let Some(chat) = self.open_new_chat(address, None, ctx) else {
            return;
        };
        let lines = match line.max(1) {
            from if end_line > from => format!("{from}-{end_line}"),
            from => from.to_string(),
        };
        let reference = format!("{}:{lines} ", path.display());
        ctx.update_view(&chat, |chat, ctx| chat.write(&reference, ctx));
    }

    pub(super) fn open_chat(
        &mut self,
        address: Address,
        folder: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.new_tab_picker_open = false;
        if address.chat.is_some_and(|chat| self.go_to_chat(chat, ctx)) {
            return;
        }
        self.open_new_chat(address, folder, ctx);
    }

    /// Open `address` in a new workspace tab, in front.
    pub(super) fn open_new_chat(
        &mut self,
        address: Address,
        folder: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ViewHandle<ChatTabView>> {
        let project_root = self.active_project_root();
        let folder = folder
            .or_else(|| self.active_workspace_root())
            .or_else(|| project_root.clone());
        self.open_new_chat_in(address, folder, project_root, ctx)
    }

    /// The same, belonging to `project_root` whatever was in front.
    pub(super) fn open_new_chat_in(
        &mut self,
        address: Address,
        folder: Option<PathBuf>,
        project_root: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ViewHandle<ChatTabView>> {
        let cwd = self.begin_fresh_surface(ctx)?;
        let folder = folder.unwrap_or(cwd);
        let tab = self.chat_tab(address, Uuid::new_v4(), folder, project_root, ctx);
        tab.pane.focus(ctx);
        self.active_pane_id = Some(tab.pane.id());
        self.active_tab_id = tab.id;
        let chat = match &tab.pane {
            WorkspacePane::Chat(chat) => Some(chat.clone()),
            _ => None,
        };
        self.tabs.push(tab);
        self.after_agent_surface_created(ctx);
        chat
    }

    /// A tab with a chat in it, for the caller to place.
    pub(super) fn chat_tab(
        &mut self,
        address: Address,
        pane_uuid: Uuid,
        folder: PathBuf,
        project_root: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) -> PaneTab {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let pane = Self::spawn_chat_pane(
            address,
            pane_uuid,
            folder,
            project_root.clone(),
            self.workspace_theme(),
            self.ui_font,
            ctx,
        );
        super::tabs_panes::subscribe_workspace_pane(
            tab_id,
            &pane,
            self.persistence_writer.sender(),
            ctx,
        );
        let surface_id = self.register_surface(&pane, ctx);
        PaneTab {
            id: tab_id,
            surface_id,
            title: pane.display_title(ctx),
            custom_label: None,
            color: None,
            work_item_id: None,
            project_root,
            hidden_from_sidebar: false,
            pane,
        }
    }

    /// `true` when `chat` is open somewhere, now in front.
    pub(super) fn go_to_chat(&mut self, chat: Uuid, ctx: &mut ViewContext<Self>) -> bool {
        place_of(chat, ctx).is_some_and(|place| self.go_to_pane(place, ctx))
    }

    /// Bring a chat's or an agent's pane to the front, in its own window.
    pub(super) fn go_to_pane(
        &mut self,
        (view, window, pane): (EntityId, WindowId, Uuid),
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let action = WorkspaceAction::OpenAgentPane {
            pane: pane.to_string(),
        };
        if view == ctx.view_id() {
            self.handle_action(&action, ctx);
            return true;
        }
        let other = ctx
            .views_of_type::<WorkspaceView>(window)
            .unwrap_or_default()
            .into_iter()
            .find(|other| other.id() == view);
        let Some(other) = other else {
            return false;
        };
        ctx.update_view(&other, |other, ctx| other.handle_action(&action, ctx));
        ctx.windows().show_window_and_focus_app(window);
        true
    }

    /// Put the chat in tab `chat` away from its tab's menu, or bring it back.
    pub(super) fn snooze_chat(&mut self, chat_id: Uuid, until_ms: Option<i64>, ctx: &mut ViewContext<Self>) {
        let found = self.tabs.iter().find_map(|tab| match &tab.pane {
            WorkspacePane::Chat(handle) => handle
                .read(ctx, |chat, _| chat.chat_id() == Some(chat_id))
                .then(|| (tab.id, handle.clone())),
            _ => None,
        });
        if let Some((tab_id, chat)) = found {
            self.snooze_tab(tab_id, &chat, until_ms, ctx);
        }
    }

    /// Once the chat is put away its tab closes, unless its agent works.
    #[cfg(not(target_family = "wasm"))]
    fn snooze_tab(
        &mut self,
        tab_id: usize,
        chat: &ViewHandle<ChatTabView>,
        until_ms: Option<i64>,
        ctx: &mut ViewContext<Self>,
    ) {
        let away = chat.read(ctx, |chat, _| {
            Some(super::snoozed::Away {
                chat: chat.chat_id()?,
                folder: chat.folder().to_path_buf(),
                agent: chat.agent().to_string(),
                title: chat.title(),
                until_ms: until_ms.unwrap_or_default(),
            })
        });
        let Some(away) = away else { return };
        let chat = chat.clone();
        ctx.spawn(
            async move { super::snoozed::snooze(away, until_ms) },
            move |view, done, ctx| match done {
                Ok(()) => {
                    if until_ms.is_some() && !chat.read(ctx, |chat, _| chat.working()) {
                        view.handle_action(&WorkspaceAction::CloseTabConfirmed { tab_id }, ctx);
                    }
                }
                Err(error) => chat.update(ctx, |chat, ctx| chat.say(error, ctx)),
            },
        );
    }

    #[cfg(target_family = "wasm")]
    fn snooze_tab(&mut self, _: usize, _: &ViewHandle<ChatTabView>, _: Option<i64>, _: &mut ViewContext<Self>) {}

    fn chat_happened(
        &mut self,
        tab_id: usize,
        pane: Uuid,
        chat: &ViewHandle<ChatTabView>,
        happened: &Happened,
        ctx: &mut ViewContext<Self>,
    ) {
        let (kind, reply) = match happened {
            Happened::Finished { reply } => (Kind::AgentFinished, reply.as_deref()),
            Happened::Failed => (Kind::AgentError, None),
            Happened::NeedsYou => (Kind::AgentNeedsYou, None),
            Happened::SnoozedBack | Happened::SnoozedBackBefore => (Kind::SnoozedBack, None),
            Happened::Seen => {
                if self.mark_pane_seen(pane) {
                    self.schedule_left_panel_sync(ctx);
                }
                return;
            }
            // Marked, but the moment to ring has passed.
            Happened::EndedBefore { failed } => {
                if self.active_tab_id != tab_id {
                    self.agent_stop_state.insert(
                        pane,
                        AgentStopState {
                            stopped_at_ms: super::worktree_status::now_ms(),
                            seen_at_ms: 0,
                            failed: *failed,
                        },
                    );
                    self.schedule_left_panel_sync(ctx);
                }
                return;
            }
        };
        if kind != Kind::AgentNeedsYou {
            self.record_agent_stop(pane, kind == Kind::AgentError, ctx);
        }
        self.sync_left_panel(ctx);
        #[cfg(not(target_family = "wasm"))]
        {
            // A worker's turns are its lead's news (and a lead at rest while
            // they work isn't finished), and so are its prompts
            // until the lead leaves one.
            let session = chat.read(ctx, |chat, _| chat.chat_id()).unwrap_or(pane).to_string();
            let quiet = match kind {
                Kind::AgentFinished => crate::teams::ends_quietly(&session),
                Kind::AgentNeedsYou => crate::teams::prompts::lead_has(&session),
                _ => false,
            };
            if quiet {
                return;
            }
        }
        let agent = chat.read(ctx, |chat, _| chat.agent_name());
        let (title, body) = crate::notifications::agent_alert(
            &agent,
            &self.workspace_title_of(tab_id),
            kind,
            reply,
        );
        // A finish watched in the focused window still rings, without the
        // desktop alert.
        let watched = matches!(kind, Kind::AgentFinished | Kind::SnoozedBack)
            && ctx.windows().app_is_active()
            && ctx.windows().active_window() == Some(ctx.window_id());
        crate::notifications::notify_for_pane(
            ctx,
            kind,
            &title,
            &body,
            Some(crate::notifications::pane_alert_data(pane)),
            Some(pane),
            watched,
        );
    }

    fn workspace_title_of(&self, tab_id: usize) -> String {
        let surface = if self.tabs.iter().any(|tab| tab.id == tab_id) {
            Some(self.active_workspace_tab_id)
        } else {
            self.parked_workspace_tabs
                .iter()
                .find(|surface| surface.panes.iter().any(|tab| tab.id == tab_id))
                .map(|surface| surface.id)
        };
        surface
            .and_then(|surface| {
                self.workspaces
                    .iter()
                    .find(|workspace| workspace.tab_ids.contains(&surface))
            })
            .map(|workspace| workspace.title.clone())
            .unwrap_or_default()
    }

    // ── Closing ──

    /// `true` when closing waits for an answer: an agent is at work in it.
    pub(super) fn ask_before_closing_chats(
        &mut self,
        action: &WorkspaceAction,
        ctx: &mut ViewContext<Self>,
    ) -> bool {
        let closing: Vec<&PaneTab> = match action {
            WorkspaceAction::CloseTab { tab_id }
            | WorkspaceAction::CloseTabConfirmed { tab_id } => {
                self.tabs.iter().filter(|tab| tab.id == *tab_id).collect()
            }
            WorkspaceAction::CloseWorkspaceTab { workspace_tab_id }
            | WorkspaceAction::CloseWorkspaceTabConfirmed { workspace_tab_id } => {
                self.panes_of(*workspace_tab_id)
            }
            WorkspaceAction::CloseProjectWorkspace { workspace_id } => self
                .workspaces
                .iter()
                .filter(|workspace| workspace.id == *workspace_id)
                .flat_map(|workspace| &workspace.tab_ids)
                .flat_map(|surface| self.panes_of(*surface))
                .collect(),
            WorkspaceAction::CancelCloseTab | WorkspaceAction::CancelCloseWorkspaceTab => {
                self.chat_tabs.let_go.clear();
                return false;
            }
            _ => return false,
        };
        let (panes, names): (Vec<Uuid>, Vec<String>) = closing
            .into_iter()
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Chat(chat) => chat.read(ctx, |chat, _| {
                    chat.working()
                        .then(|| (chat.pane_uuid(), chat.agent_name()))
                }),
                _ => None,
            })
            .filter(|(pane, _)| !self.chat_tabs.let_go.contains(pane))
            .unzip();
        if panes.is_empty() {
            return false;
        }
        self.chat_tabs.asked = Some(Asked {
            action: action.clone(),
            panes,
            names,
        });
        ctx.notify();
        true
    }

    pub(super) fn panes_of(&self, surface: usize) -> Vec<&PaneTab> {
        if surface == self.active_workspace_tab_id {
            return self.tabs.iter().collect();
        }
        self.parked_workspace_tabs
            .iter()
            .filter(|parked| parked.id == surface)
            .flat_map(|parked| parked.panes.iter())
            .collect()
    }

    /// The question before closing, and the open picture, over the window.
    pub(super) fn with_chat_overlays(
        &self,
        mut root: Box<dyn Element>,
        theme: &Theme,
        app: &AppContext,
    ) -> Box<dyn Element> {
        let docked = self.document_terminals.iter().map(|tab| &tab.pane);
        let viewer = self.tabs.iter().map(|tab| &tab.pane).chain(docked).find_map(|pane| {
            let window = match pane {
                WorkspacePane::Chat(chat) => chat.window_id(app),
                WorkspacePane::Terminal(terminal) => terminal.window_id(app),
                _ => return None,
            };
            let window = app.window_bounds(&window);
            let size = window.map_or((1200.0, 800.0), |bounds| (bounds.width(), bounds.height()));
            match pane {
                WorkspacePane::Chat(chat) => chat.read(app, |chat, app| chat.render_viewer(size, app)),
                WorkspacePane::Terminal(terminal) => terminal.read(app, |terminal, _| terminal.render_pictures(size)),
                _ => None,
            }
        });
        let question = self.chat_tabs.asked.as_ref().map(|asked| {
            let view = self.workspace_view_id;
            close_prompt::render(
                &asked.names,
                theme,
                self.ui_font,
                self.chat_tabs.buttons.clone(),
                std::rc::Rc::new(move |event, stop| {
                    event.dispatch_typed_action_for(
                        view,
                        WorkspaceAction::AgentChat(ChatTabAction::AnswerClose { stop }),
                    )
                }),
            )
        });
        let delete = self.chat_delete_question(theme);
        for overlay in viewer.into_iter().chain(question).chain(delete) {
            // On top, so it hears keys and the pointer first.
            let mut stack = Stack::new()
                .with_event_dispatch_mode(EventDispatchMode::Waterfall)
                .with_child(root);
            stack.add_overlay_child(overlay);
            root = Box::new(stack);
        }
        root
    }
}

#[cfg(test)]
#[path = "chat_tabs_tests.rs"]
mod tests;
