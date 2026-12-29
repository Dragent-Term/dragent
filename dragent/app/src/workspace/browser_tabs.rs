//! Browser panes in the workspace. They open like terminals — as a new
//! workspace tab, a sidebar tab, or a split beside the current pane — and stay
//! scoped to the organisation and project they were opened in.

use std::path::{Path, PathBuf};

use dragent_workspace_model::{BrowserOwner, BrowserPaneSession, BrowserUrl, Project};
use uuid::Uuid;
use warpui::fonts::FamilyId;
use warpui::{TypedActionView, UpdateView, ViewContext, ViewHandle};

use super::pane::WorkspacePane;
use super::pane_layout::{PaneLayout, SplitDirection, SplitSide};
use super::project_naming::default_pane_cwd;
use super::view::{PaneTab, WorkspaceView};
use super::WorkspaceAction;
use crate::browser::agent::{AgentCommand, AgentReply};
use crate::browser::{BrowserEvent, BrowserView};
use crate::cli::inbox::CliInbox;
use crate::cli::requests::Response;
use crate::theme::Theme;

impl WorkspaceView {
    /// Organisation, project, and workspace a new browser belongs to.
    fn browser_owner(&self, project_root: Option<&Path>) -> BrowserOwner {
        browser_owner(&self.organisation_id, project_root)
    }

    pub(crate) fn spawn_browser_pane(
        session: BrowserPaneSession,
        project_root: Option<PathBuf>,
        theme: Theme,
        font: FamilyId,
        ctx: &mut ViewContext<Self>,
    ) -> WorkspacePane {
        let browser: ViewHandle<BrowserView> = ctx.add_typed_action_view(move |browser_ctx| {
            BrowserView::new(session, project_root, theme, font, browser_ctx)
        });
        WorkspacePane::Browser(browser)
    }

    /// A browser pane-tab in the active project. Blank browsers open on the
    /// start page with the address bar focused.
    pub(crate) fn create_browser_tab(
        &mut self,
        url: Option<BrowserUrl>,
        project_root: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) -> PaneTab {
        self.create_browser_tab_focus(url, project_root, true, ctx)
    }

    /// [`Self::create_browser_tab`], leaving focus where it is when `focus`
    /// is false (a tab opened in the background).
    pub(crate) fn create_browser_tab_focus(
        &mut self,
        url: Option<BrowserUrl>,
        project_root: Option<PathBuf>,
        focus: bool,
        ctx: &mut ViewContext<Self>,
    ) -> PaneTab {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        let url = url.unwrap_or_else(|| BrowserUrl::parse("about:blank").expect("static URL"));
        let session = BrowserPaneSession::new(self.browser_owner(project_root.as_deref()), url);
        let pane = Self::spawn_browser_pane(
            session,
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
        if focus {
            pane.focus(ctx);
            self.active_pane_id = Some(pane.id());
        }
        let surface_id = self.register_surface(&pane, ctx);
        PaneTab {
            id: tab_id,
            surface_id,
            title: crate::i18n::translate("workspace.browser_tabs.browser", "Browser").to_string(),
            custom_label: None,
            color: None,
            // Like Settings, a browser is not a unit of agent work.
            work_item_id: None,
            project_root,
            hidden_from_sidebar: false,
            pane,
        }
    }

    /// Header `+` → Browser: a new browser tab in the right sidebar.
    pub(crate) fn open_browser_workspace_tab(&mut self, ctx: &mut ViewContext<Self>) {
        self.open_dock_browser(None, None, true, ctx);
    }

    /// A new workspace tab holding one browser at `url`. The current one
    /// keeps its panes and layout, ready to switch back to.
    fn open_browser_in_new_surface(
        &mut self,
        url: Option<BrowserUrl>,
        ctx: &mut ViewContext<Self>,
    ) {
        // Browsers live in the right sidebar now, never as main tabs.
        self.open_dock_browser(url, None, true, ctx);
    }

    /// Open a link the way the app opens every link: a web page in
    /// Dragent's browser beside where it was clicked (its bar can still hand
    /// the page to the system browser); anything else (`mailto:`, other
    /// apps' links), and every link while Settings → General → Open links
    /// in Dragent is off, in the system's handler. Sign-in pages that refuse
    /// embedded browsers go to the system browser too.
    pub(crate) fn open_link(&mut self, url: &str, ctx: &mut ViewContext<Self>) {
        let web = url.starts_with("http://") || url.starts_with("https://");
        // A link clicked outside a workspace (Settings, Automations, Tasks,
        // code reviews …) opens in the system browser, never in the in-app
        // one: there is no workspace beside which to show it.
        let in_workspace = !self.full_window_screen();
        let in_app = (in_workspace
            && web
            && !refuses_embedded_browsers(url)
            && crate::settings::git_consumers::open_links_in_app())
        .then(|| BrowserUrl::parse(url).ok())
        .flatten();
        match in_app {
            Some(url) => self.open_link_beside(url, ctx),
            None => ctx.open_url(url),
        }
    }

    /// Open what other apps sent here as the default browser: beside the
    /// workspace on screen. With no project open there is nowhere to show a
    /// page, so another browser gets it (never Dragent again: see
    /// `open_url` in the window backend).
    pub(crate) fn open_incoming_links(&mut self, ctx: &mut ViewContext<Self>) {
        let active = ctx.windows().active_window();
        if active.is_some_and(|window| window != ctx.window_id()) {
            return;
        }
        for text in crate::chat::prompt_links::take() {
            self.open_prompt_link(&text, ctx);
        }
        for link in crate::browser::incoming::take() {
            match BrowserUrl::parse(&link) {
                Ok(url) if !self.project_start_visible && !refuses_embedded_browsers(&link) => {
                    self.open_link_beside(url, ctx)
                }
                _ => ctx.open_url(&link),
            }
        }
    }

    /// A web page in a new browser split to the right of the pane it was
    /// clicked in. It never replaces a pane, a browser's page or the layout.
    /// Dragent doesn't move the keyboard (a page that focuses itself as it
    /// loads takes it, as a click on it would). A full page (Settings, Code
    /// reviews…) gives way to the workspace first; an open document, whose
    /// layout can't be split, gets a workspace tab of its own.
    fn open_link_beside(&mut self, url: BrowserUrl, ctx: &mut ViewContext<Self>) {
        self.close_settings(ctx);
        #[cfg(not(target_family = "wasm"))]
        {
            self.close_automations(ctx);
            self.close_teams(ctx);
            self.close_tasks(ctx);
            self.close_pull_requests(ctx);
        }
        // A new tab in the right sidebar's browser; the keyboard stays put.
        let project_root = self
            .tabs
            .iter()
            .find(|tab| tab.id == self.active_tab_id)
            .and_then(|tab| tab.project_root.clone());
        self.open_dock_browser(Some(url), project_root, false, ctx);
    }

    /// Sidebar new-tab menu → Browser, or a page asking for a new window:
    /// a browser pane-tab in the current workspace tab.
    pub(crate) fn open_browser_pane_tab(
        &mut self,
        url: Option<BrowserUrl>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.open_dock_browser(url, None, true, ctx);
    }

    fn show_new_browser_tab(&mut self, new_tab: PaneTab, ctx: &mut ViewContext<Self>) {
        self.active_tab_id = new_tab.id;
        self.tabs.push(new_tab);
        self.project_start_visible = false;
        self.update_active_pane(ctx);
        self.refresh_all_tab_titles(ctx);
        self.sync_window_title(ctx);
        ctx.update_view(&self.left_panel_view, |lp, lp_ctx| {
            lp.sidebar_menu_tab_id = None;
            lp_ctx.notify();
        });
        self.sync_left_panel(ctx);
        self.save_session(ctx);
        ctx.notify();
    }

    /// Split-with-browser requests (shortcuts, agents): a new tab in the
    /// right sidebar's browser, which sits beside the panes.
    pub(crate) fn split_with_browser(&mut self, ctx: &mut ViewContext<Self>) {
        self.split_with_browser_on(SplitSide::Right, ctx);
    }

    /// Split the active pane with a browser on `side` of it.
    pub(crate) fn split_with_browser_on(&mut self, side: SplitSide, ctx: &mut ViewContext<Self>) {
        self.split_browser(side, None, true, ctx);
    }

    /// Split the active pane with a browser on `side` of it, open at `url`.
    /// Returns the new pane's id when it is a split.
    pub(crate) fn split_browser(
        &mut self,
        side: SplitSide,
        url: Option<BrowserUrl>,
        focus: bool,
        ctx: &mut ViewContext<Self>,
    ) -> Option<usize> {
        self.split_browser_beside(self.active_tab_id, side, url, focus, ctx)
    }

    /// Split `target` with a browser on `side` of it, open at `url`; with no
    /// such pane, a workspace tab of its own, so the current layout is never
    /// replaced. `focus` gives the new browser the keyboard; without it the
    /// active pane keeps it and nothing has to be handed back (handing it
    /// back raced the page's own focus and froze the app). Returns the new
    /// pane's id when it is a split.
    fn split_browser_beside(
        &mut self,
        target: usize,
        _side: SplitSide,
        url: Option<BrowserUrl>,
        focus: bool,
        ctx: &mut ViewContext<Self>,
    ) -> Option<usize> {
        // Browsers are never split beside a pane any more: they open as a
        // tab in the right sidebar, in the target pane's project.
        let project_root = self
            .tabs
            .iter()
            .chain(&self.dock_browsers)
            .find(|tab| tab.id == target)
            .and_then(|tab| tab.project_root.clone());
        Some(self.open_dock_browser(url, project_root, focus, ctx))
    }
}

impl WorkspaceView {
    pub(crate) fn navigate_active_browser(&mut self, url: BrowserUrl, ctx: &mut ViewContext<Self>) {
        let browser = self
            .tabs
            .iter()
            .find_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) if tab.id == self.active_tab_id => {
                    Some(browser.clone())
                }
                _ => None,
            })
            .or_else(|| self.active_dock_browser().map(|(_, browser)| browser));
        if let Some(browser) = browser {
            browser.update(ctx, |browser, browser_ctx| {
                browser.navigate(url, browser_ctx)
            });
        }
    }

    pub(crate) fn dispatch_active_browser_action(
        &mut self,
        action: crate::browser::BrowserAction,
        ctx: &mut ViewContext<Self>,
    ) {
        // The active pane's browser, else one shown with it (an agent that
        // was just started beside the page takes focus).
        let browser = self
            .tabs
            .iter()
            .filter(|tab| tab.id == self.active_tab_id)
            .chain(&self.tabs)
            .find_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) => Some(browser.clone()),
                _ => None,
            })
            .or_else(|| self.active_dock_browser().map(|(_, browser)| browser));
        if let Some(browser) = browser {
            browser.update(ctx, |browser, browser_ctx| {
                browser.handle_action(&action, browser_ctx)
            });
        }
    }

    /// Every browser pane, live and parked, for the E2E automation bridge.
    pub(crate) fn browser_automation_snapshot(&self, ctx: &ViewContext<Self>) -> serde_json::Value {
        let parked = self
            .parked_workspace_tabs
            .iter()
            .flat_map(|surface| surface.panes.iter().map(|tab| (tab, false)));
        let live = self
            .tabs
            .iter()
            .chain(&self.dock_browsers)
            .map(|tab| (tab, true));
        serde_json::Value::Array(
            live.chain(parked)
                .filter_map(|(tab, live)| match &tab.pane {
                    WorkspacePane::Browser(browser) => {
                        let mut state = browser.read(ctx, |browser, _| {
                            browser.automation_state(ctx, ctx.window_id())
                        });
                        state["tab_id"] = tab.id.into();
                        state["active"] = (live && tab.id == self.active_tab_id).into();
                        state["beside"] = (live
                            && self.split_tree.as_ref().is_some_and(|layout| {
                                layout.contains(tab.id) && layout.contains(self.active_tab_id)
                            }))
                        .into();
                        Some(state)
                    }
                    _ => None,
                })
                .collect(),
        )
    }
}

impl WorkspaceView {
    /// The terminal whose git status drives the sidebar while `tab` is
    /// shown: the tab itself when it is a terminal. A browser has no
    /// repository of its own, so it lends a project terminal's — one of the
    /// same project shown beside it first — and the Source Control panel
    /// (commit, push) keeps working while the page has focus.
    pub(crate) fn git_terminal_for(
        &self,
        tab: &PaneTab,
    ) -> Option<(usize, ViewHandle<crate::terminal::TerminalView>)> {
        match &tab.pane {
            WorkspacePane::Terminal(handle) => Some((tab.id, handle.clone())),
            WorkspacePane::Settings(_) => None,
            WorkspacePane::Browser(_) | WorkspacePane::Chat(_) => {
                let terminals = self
                    .tabs
                    .iter()
                    .filter_map(|other| match &other.pane {
                        WorkspacePane::Terminal(handle) => Some((other, handle)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let candidates = terminals
                    .iter()
                    .map(|(other, _)| GitCandidate {
                        id: other.id,
                        project_root: other.project_root.as_deref(),
                        shown_beside: self.split_tree.as_ref().is_some_and(|layout| {
                            layout.contains(other.id) && layout.contains(tab.id)
                        }),
                    })
                    .collect::<Vec<_>>();
                let chosen = pick_git_terminal(tab.project_root.as_deref(), &candidates)?;
                terminals
                    .into_iter()
                    .find(|(other, _)| other.id == chosen)
                    .map(|(other, handle)| (other.id, handle.clone()))
            }
        }
    }
}

/// A terminal that could lend its repository to a browser pane.
struct GitCandidate<'a> {
    id: usize,
    project_root: Option<&'a Path>,
    shown_beside: bool,
}

/// The terminal whose repository a browser in `browser_root` shows: only
/// project terminals qualify; the same project wins, then one shown beside it.
fn pick_git_terminal(browser_root: Option<&Path>, candidates: &[GitCandidate]) -> Option<usize> {
    candidates
        .iter()
        .filter(|candidate| candidate.project_root.is_some())
        .max_by_key(|candidate| {
            let same_project = browser_root.is_none() || candidate.project_root == browser_root;
            (same_project, candidate.shown_beside)
        })
        .map(|candidate| candidate.id)
}

/// `dragent browser`: agents drive the browser beside their terminal.
impl WorkspaceView {
    /// Run a `dragent browser` command against the browser beside the
    /// calling terminal. `None`: answered once the page has done it.
    pub(crate) fn browser_tool_for_cli(
        &mut self,
        id: &str,
        pane: Option<&str>,
        terminal: Option<&str>,
        tool: &str,
        arguments: &serde_json::Value,
        ctx: &mut ViewContext<Self>,
    ) -> Option<Response> {
        let id = id.to_string();
        let reply: AgentReply = Box::new(move |result| {
            CliInbox::respond(
                &id,
                &match result {
                    Ok(output) => Response::with_data(serde_json::json!({ "output": output })),
                    Err(error) => match dragent_host::outcome::Failure::decode(&error) {
                        Some(failure) => Response::failure(failure),
                        None => Response::failed(error),
                    },
                },
            )
        });
        self.run_browser_tool(pane, terminal, tool, arguments, reply, ctx);
        None
    }

    /// Find (or, for `open`, make) the browser for a command and hand the
    /// command to it; `reply` gets the answer either way.
    pub(crate) fn run_browser_tool(
        &mut self,
        pane: Option<&str>,
        terminal: Option<&str>,
        tool: &str,
        arguments: &serde_json::Value,
        reply: AgentReply,
        ctx: &mut ViewContext<Self>,
    ) {
        let caller = self.cli_caller_tab(pane, terminal, ctx);
        let caller_tab = caller.map(|(_, tab)| tab);
        if tool == "list" {
            return reply(Ok(self.browser_list(caller, ctx).to_string()));
        }
        if let Some(tab) = caller_tab {
            self.note_agent_activity(tab, ctx);
        }
        // `close`: the named tab, or every tab this caller opened.
        if tool == "close" {
            let named = arguments["pane"].as_u64().map(|id| id as usize);
            return self.close_browser_for_agent(caller, named, reply, ctx);
        }
        let command = match AgentCommand::parse(tool, arguments) {
            Ok(command) => command,
            Err(error) => return reply(Err(error)),
        };
        // A browser the agent named (`--pane`, an id from `list`), else the
        // one nearest the caller; `open --new` always gets a fresh one.
        let named = match arguments["pane"].as_u64() {
            Some(id) => match self.browser_by_id(id as usize) {
                Some(found) => Some(found),
                None => {
                    return reply(Err(crate::browser::agent::failure(
                        dragent_host::outcome::Status::InvalidTarget,
                        "no_such_browser",
                        format!("There's no browser pane {id}."),
                        "`dragent browser list` shows the browser panes and their ids.",
                    )))
                }
            },
            None => None,
        };
        let fresh = matches!(command, AgentCommand::Open(_))
            && named.is_none()
            && arguments["new"].as_bool() == Some(true);
        // The tab this caller opened earlier: every command without a `--pane`
        // works in it, and `open` navigates it instead of making another.
        let own = match (fresh || named.is_some(), caller_tab) {
            (false, Some(tab)) => self
                .agent_browsers
                .reusable(tab, |id| self.is_dock_browser(id))
                .and_then(|id| {
                    self.dock_browser(id)
                        .map(|browser| (super::dock_browsers::DOCK_SURFACE_ID, id, browser))
                }),
            _ => None,
        };
        // An agent that has no tab of its own opens one for `open` rather
        // than navigating a page that is someone else's (the person's, or
        // another agent's); without a known caller the nearest one is used.
        let opens_own = matches!(command, AgentCommand::Open(_)) && caller_tab.is_some();
        let nearest = if fresh {
            None
        } else if let Some(own) = own {
            Some(own)
        } else if named.is_some() {
            named
        } else if opens_own {
            None
        } else {
            self.browser_near(caller, ctx)
        };
        let mut opened = false;
        let (surface, tab_id, browser) = match nearest {
            Some(found) => found,
            None if matches!(command, AgentCommand::Open(_)) => {
                match self.open_browser_for_agent(caller, ctx) {
                    Some(found) => {
                        opened = true;
                        found
                    }
                    None => return reply(Err(crate::i18n::translate("workspace.browser_tabs.dragent-couldn-t-open-a-browser-here", "Dragent couldn't open a browser here.").into())),
                }
            }
            None => {
                return reply(Err("No browser is open beside this terminal. Run \
                                  `dragent browser open URL` to open one."
                    .into()))
            }
        };
        // The tab belongs to the agent that opened it, until the person
        // takes it over.
        if let (true, Some(owner)) = (opened, caller_tab) {
            self.claim_agent_browser(tab_id, owner, ctx);
        }
        // The person watches what the agent does: bring the page into view
        // (its engine only runs while it is shown).
        self.reveal_browser(surface, tab_id, ctx);
        browser.update(ctx, |view, view_ctx| view.agent(command, reply, view_ctx));
    }

    /// The workspace tab and pane-tab of the terminal a command came from:
    /// an agent Dragent started (`pane`) or any host terminal (`terminal`).
    pub(crate) fn cli_caller_tab(
        &self,
        pane: Option<&str>,
        terminal: Option<&str>,
        ctx: &ViewContext<Self>,
    ) -> Option<(usize, usize)> {
        let pane = pane.and_then(|pane| Uuid::parse_str(pane).ok());
        let terminal_tab = terminal.and_then(|terminal| {
            self.host_owned_tabs
                .iter()
                .find(|(_, owned)| owned.persisted_session_id() == Some(terminal))
                .map(|(tab_id, _)| *tab_id)
        });
        let runs_in = |held: &WorkspacePane| match held {
            // An agent in a chat goes by the chat's id.
            WorkspacePane::Chat(chat) => {
                pane.is_some() && chat.read(ctx, |view, _| view.chat_id()) == pane
            }
            #[cfg(not(target_family = "wasm"))]
            // So does the one that helps in a terminal.
            WorkspacePane::Terminal(terminal)
                if pane.is_some() && terminal.read(ctx, |view, _| view.agent_chat_id()) == pane =>
            {
                true
            }
            held => pane.is_some_and(|pane| held.pane_uuid(ctx) == pane),
        };
        let is_caller = |tab: &PaneTab| terminal_tab == Some(tab.id) || runs_in(&tab.pane);
        #[cfg(not(target_family = "wasm"))]
        let below = self.document_terminals.iter().find(|tab| {
            let hosted = terminal_tab.and_then(|id| self.host_owned_tabs.get(&id));
            hosted.is_some_and(|owned| owned.pane.id() == tab.pane.id()) || runs_in(&tab.pane)
        });
        #[cfg(not(target_family = "wasm"))]
        if let Some(tab) = below {
            let id = dragent_host::open_now::DOCK_IDS + tab.id;
            return self.surface_of_dock(id).map(|surface| (surface, id));
        }
        self.surfaces().find_map(|(surface, panes)| {
            panes
                .iter()
                .find(|tab| is_caller(tab))
                .map(|tab| (surface, tab.id))
        })
    }

    /// Every workspace tab's pane-tabs, the shown one first.
    pub(crate) fn surfaces(&self) -> impl Iterator<Item = (usize, &[PaneTab])> {
        std::iter::once((self.active_workspace_tab_id, self.tabs.as_slice())).chain(
            self.parked_workspace_tabs
                .iter()
                .map(|surface| (surface.id, surface.panes.as_slice())),
        )
    }

    /// Every browser pane, for `dragent browser list`: its id (also its pane
    /// id in `dragent panes list`), page, whether it's on screen and whether
    /// it's in the caller's workspace tab.
    fn browser_list(
        &self,
        caller: Option<(usize, usize)>,
        ctx: &ViewContext<Self>,
    ) -> serde_json::Value {
        let shown = |surface: usize, tab: usize| {
            surface == self.active_workspace_tab_id
                && (tab == self.active_tab_id
                    || self
                        .split_tree
                        .as_ref()
                        .is_some_and(|layout| layout.contains(tab)))
        };
        let caller_tab = caller.map(|(_, tab)| tab);
        // What this caller's commands use when they name no browser: its own
        // tab, else the nearest one.
        let nearest = caller_tab
            .and_then(|tab| {
                self.agent_browsers
                    .reusable(tab, |id| self.is_dock_browser(id))
            })
            .or_else(|| self.browser_near(caller, ctx).map(|(_, id, _)| id));
        let dock_shown = self.right_panel_visible
            && self.environment_page == super::environment_panel::EnvironmentPage::Browser;
        let dock_active = self.active_dock_browser().map(|(id, _)| id);
        let shown = |surface: usize, tab: usize| {
            if surface == super::dock_browsers::DOCK_SURFACE_ID {
                dock_shown && dock_active == Some(tab)
            } else {
                shown(surface, tab)
            }
        };
        let dock = self
            .dock_browsers
            .iter()
            .map(|tab| (super::dock_browsers::DOCK_SURFACE_ID, tab));
        serde_json::Value::Array(
            dock.chain(
                self.surfaces()
                    .flat_map(|(surface, panes)| panes.iter().map(move |tab| (surface, tab))),
            )
            .filter_map(|(surface, tab)| match &tab.pane {
                WorkspacePane::Browser(browser) => {
                    let (url, title, loading) = browser.read(ctx, |browser, _| {
                        (
                            browser.address().to_string(),
                            browser.title(),
                            browser.is_loading(),
                        )
                    });
                    Some(serde_json::json!({
                        "id": tab.id,
                        "url": url,
                        "title": title,
                        "loading": loading,
                        "shown": shown(surface, tab.id),
                        "workspace_tab": surface,
                        "beside_you": surface == super::dock_browsers::DOCK_SURFACE_ID
                            || caller.is_some_and(|(caller_surface, _)| caller_surface == surface),
                        "default": nearest == Some(tab.id),
                        "yours": caller_tab.is_some()
                            && self.agent_browsers.owner_of(tab.id) == caller_tab,
                    }))
                }
                _ => None,
            })
            .collect(),
        )
    }

    /// The browser pane with id `id`, wherever it is.
    fn browser_by_id(&self, id: usize) -> Option<(usize, usize, ViewHandle<BrowserView>)> {
        if let Some(browser) = self.dock_browser(id) {
            return Some((super::dock_browsers::DOCK_SURFACE_ID, id, browser));
        }
        self.surfaces().find_map(|(surface, panes)| {
            panes.iter().find_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) if tab.id == id => {
                    Some((surface, tab.id, browser.clone()))
                }
                _ => None,
            })
        })
    }

    /// The browser an agent's command is for: one in the caller's workspace
    /// tab, else one in the same project; without a caller, the shown one.
    fn browser_near(
        &self,
        caller: Option<(usize, usize)>,
        ctx: &ViewContext<Self>,
    ) -> Option<(usize, usize, ViewHandle<BrowserView>)> {
        let browser_in = |surface: usize, panes: &[PaneTab], project: Option<&Path>| {
            panes.iter().find_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser)
                    if project.is_none_or(|root| tab.project_root.as_deref() == Some(root)) =>
                {
                    Some((surface, tab.id, browser.clone()))
                }
                _ => None,
            })
        };
        let _ = ctx;
        // The right sidebar's browsers: the one on show when it's in the
        // caller's project (or there's no caller), else one in that project.
        let caller_project = caller.and_then(|(_, tab_id)| {
            self.surfaces()
                .find_map(|(_, panes)| panes.iter().find(|tab| tab.id == tab_id))
                .and_then(|tab| tab.project_root.clone())
        });
        let in_project =
            |tab: &PaneTab| caller_project.is_none() || tab.project_root == caller_project;
        let dock = self
            .active_dock_browser()
            .filter(|(id, _)| {
                self.dock_browsers
                    .iter()
                    .any(|tab| tab.id == *id && in_project(tab))
            })
            .or_else(|| {
                self.dock_browsers
                    .iter()
                    .rev()
                    .find(|tab| in_project(tab))
                    .and_then(|tab| self.dock_browser(tab.id).map(|browser| (tab.id, browser)))
            });
        if let Some((id, browser)) = dock {
            return Some((super::dock_browsers::DOCK_SURFACE_ID, id, browser));
        }
        match caller {
            Some((surface, tab_id)) => {
                let project = self
                    .surfaces()
                    .find_map(|(_, panes)| panes.iter().find(|tab| tab.id == tab_id))
                    .and_then(|tab| tab.project_root.clone());
                self.surfaces()
                    .find(|(id, _)| *id == surface)
                    .and_then(|(id, panes)| browser_in(id, panes, None))
                    .or_else(|| {
                        let project = project.as_deref()?;
                        self.surfaces()
                            .find_map(|(id, panes)| browser_in(id, panes, Some(project)))
                    })
            }
            None => self
                .surfaces()
                .find_map(|(id, panes)| browser_in(id, panes, None)),
        }
    }

    /// Open a browser beside the calling terminal, leaving the keyboard with
    /// it, so the person sees the agent's page appear next to the agent.
    fn open_browser_for_agent(
        &mut self,
        caller: Option<(usize, usize)>,
        ctx: &mut ViewContext<Self>,
    ) -> Option<(usize, usize, ViewHandle<BrowserView>)> {
        // A new tab in the right sidebar's browser, in the caller's project;
        // the keyboard stays with the caller.
        let project_root = caller.and_then(|(_, tab_id)| {
            self.surfaces()
                .find_map(|(_, panes)| panes.iter().find(|tab| tab.id == tab_id))
                .and_then(|tab| tab.project_root.clone())
        });
        let id = self.open_dock_browser(None, project_root, caller.is_none(), ctx);
        let browser = self.dock_browser(id)?;
        Some((super::dock_browsers::DOCK_SURFACE_ID, id, browser))
    }

    /// Show a browser pane-tab without disturbing a split it is part of.
    pub(super) fn reveal_browser(
        &mut self,
        surface: usize,
        tab_id: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        if surface == super::dock_browsers::DOCK_SURFACE_ID {
            self.show_dock_browser(tab_id, false, ctx);
            return;
        }
        if surface != self.active_workspace_tab_id {
            self.handle_action(
                &WorkspaceAction::SelectWorkspaceTab {
                    workspace_tab_id: surface,
                },
                ctx,
            );
        }
        let in_shown_split = self
            .split_tree
            .as_ref()
            .is_some_and(|layout| layout.contains(tab_id) && layout.contains(self.active_tab_id));
        if self.active_tab_id != tab_id && !in_shown_split {
            self.handle_action(&WorkspaceAction::SelectTab { tab_id }, ctx);
        }
    }
}

/// Follow a browser pane's page events: titles, focus, and new windows.
pub(crate) fn subscribe_browser_pane(
    tab_id: usize,
    browser: &ViewHandle<BrowserView>,
    ctx: &mut ViewContext<WorkspaceView>,
) {
    ctx.subscribe_to_view(browser, move |view, browser, event, ctx| match event {
        // The person clicked in or navigated the page: it is theirs, not an
        // agent's to reuse or close.
        BrowserEvent::PersonActed => view.browser_taken_over(tab_id),
        // The right sidebar's tab strip under the address bar.
        BrowserEvent::DockSelect(id) => view.show_dock_browser(*id, true, ctx),
        BrowserEvent::DockClose(id) => view.close_dock_browser(*id, ctx),
        BrowserEvent::DockMove { source, target } => view.move_dock_browser(*source, *target, ctx),
        BrowserEvent::DockNew => {
            let project_root = view
                .dock_browsers
                .iter()
                .find(|tab| tab.id == tab_id)
                .and_then(|tab| tab.project_root.clone());
            view.open_dock_browser(None, project_root, true, ctx);
        }
        // In the sidebar a page's new window is another sidebar tab, and
        // the page's own close closes its tab; it is never split.
        BrowserEvent::OpenInNewTab(url) if view.is_dock_browser(tab_id) => {
            let project_root = view
                .dock_browsers
                .iter()
                .find(|tab| tab.id == tab_id)
                .and_then(|tab| tab.project_root.clone());
            view.open_dock_browser(Some(url.clone()), project_root, false, ctx);
        }
        BrowserEvent::ClosePane if view.is_dock_browser(tab_id) => {
            view.close_dock_browser(tab_id, ctx);
        }
        BrowserEvent::SplitPane if view.is_dock_browser(tab_id) => {}
        // Focus inside a sidebar page leaves the main panes' selection be.
        BrowserEvent::Focused if view.is_dock_browser(tab_id) => {}
        BrowserEvent::Changed if view.is_dock_browser(tab_id) => {
            view.sync_dock_browsers(ctx);
            view.schedule_session_save(ctx);
            ctx.notify();
        }
        BrowserEvent::DesignTargetsRequested => view.request_browser_design_targets(tab_id, ctx),
        BrowserEvent::SendDesign {
            target,
            prompt,
            files,
        } => view.send_browser_design(tab_id, target, prompt, files, ctx),
        BrowserEvent::Changed => {
            view.refresh_all_tab_titles(ctx);
            view.schedule_left_panel_sync(ctx);
            view.schedule_session_save(ctx);
            ctx.notify();
        }
        // Only while it still has the keyboard: a focus that was already
        // handed to another pane must not pull the selection back, or the
        // two panes take it from each other forever.
        BrowserEvent::Focused => {
            if view.active_tab_id != tab_id
                && view.terminal_focus_can_activate(tab_id)
                && browser.read(ctx, |browser, _| browser.has_focus())
            {
                view.select_tab_with_focus(tab_id, false, ctx);
            }
        }
        // A page asking for a new window: a browser beside this one, which
        // keeps its own page.
        BrowserEvent::OpenInNewTab(url) => {
            view.split_browser_beside(tab_id, SplitSide::Right, Some(url.clone()), false, ctx);
        }
        // Same behaviour as a terminal pane's header: split along the
        // opposite of the parent split, so nested layouts alternate.
        BrowserEvent::SplitPane => {
            let action = match view
                .split_tree
                .as_ref()
                .and_then(|layout| layout.parent_direction(tab_id))
            {
                Some(SplitDirection::Horizontal) => WorkspaceAction::SplitTabVertical { tab_id },
                _ => WorkspaceAction::SplitTabHorizontal { tab_id },
            };
            view.handle_action(&action, ctx);
        }
        BrowserEvent::ClosePane => {
            view.handle_action(&WorkspaceAction::CloseTab { tab_id }, ctx);
        }
    });
}

/// The owner identity for a browser opened in `project_root` (or outside any
/// project). Storage follows the organisation; agent access follows the
/// project and workspace.
pub(crate) fn browser_owner(organisation: &str, project_root: Option<&Path>) -> BrowserOwner {
    let root = project_root
        .map(Path::to_path_buf)
        .unwrap_or_else(default_pane_cwd);
    let project_id = Project::new_for_organisation(organisation, root.clone(), 0).id;
    let workspace_key = format!("{organisation}\u{0}{}", root.display());
    BrowserOwner {
        organisation: organisation.to_string(),
        project_id,
        workspace_id: Uuid::new_v5(&Uuid::NAMESPACE_OID, workspace_key.as_bytes()),
    }
}

/// Sign-in pages that block embedded browsers ("This browser or app may not
/// be secure"); a command line's login link to one would dead-end in a tab.
fn refuses_embedded_browsers(url: &str) -> bool {
    const HOSTS: [&str; 4] = [
        "accounts.google.com",
        "login.microsoftonline.com",
        "login.live.com",
        "appleid.apple.com",
    ];
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .is_some_and(|host| HOSTS.contains(&host.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_pages_that_refuse_embedding_stay_outside() {
        assert!(refuses_embedded_browsers(
            "https://accounts.google.com/o/oauth2/auth?client_id=x"
        ));
        assert!(refuses_embedded_browsers(
            "https://Login.MicrosoftOnline.com/common"
        ));
        assert!(!refuses_embedded_browsers(
            "https://github.com/login/device"
        ));
        assert!(!refuses_embedded_browsers("http://localhost:3000"));
    }

    fn candidate(
        id: usize,
        root: Option<&'static str>,
        shown_beside: bool,
    ) -> GitCandidate<'static> {
        GitCandidate {
            id,
            project_root: root.map(Path::new),
            shown_beside,
        }
    }

    #[test]
    fn a_browser_shows_the_repository_of_the_terminal_beside_it() {
        let project = Some(Path::new("/work/app"));
        // The agent's terminal split beside the browser wins.
        assert_eq!(
            pick_git_terminal(
                project,
                &[
                    candidate(1, Some("/work/app"), false),
                    candidate(2, Some("/work/app"), true)
                ]
            ),
            Some(2)
        );
        // Same project beats a terminal of another project shown beside it.
        assert_eq!(
            pick_git_terminal(
                project,
                &[
                    candidate(3, Some("/work/other"), true),
                    candidate(4, Some("/work/app"), false)
                ]
            ),
            Some(4)
        );
        // A browser opened outside a project borrows any project terminal.
        assert_eq!(
            pick_git_terminal(None, &[candidate(5, Some("/work/app"), false)]),
            Some(5)
        );
        // Projectless shells have no repository to lend.
        assert_eq!(
            pick_git_terminal(project, &[candidate(6, None, true)]),
            None
        );
        assert_eq!(pick_git_terminal(project, &[]), None);
    }
}
