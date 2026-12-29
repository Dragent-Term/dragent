//! Browsers live in the right sidebar: a Browser tab beside Files, Search,
//! Changes and Review, with its own page tabs in a strip under the address
//! bar and a + for a new one. They are never main tabs or split panes.

use std::path::PathBuf;

use dragent_workspace_model::BrowserUrl;
use warpui::{TypedActionView, UpdateView, ViewContext, ViewHandle};

use super::pane::WorkspacePane;
use super::pane_layout::PaneLayout;
use super::project_sidebar::SidebarTab;
use super::view::{PaneTab, WorkspaceView};
use super::WorkspaceAction;
use crate::browser::BrowserView;
use crate::browser::DockTab;

/// The id agent commands see for the sidebar's browsers where they expect a
/// workspace tab (`dragent browser list`). No real workspace tab has it.
pub(crate) const DOCK_SURFACE_ID: usize = usize::MAX - 7;

impl WorkspaceView {
    pub(crate) fn is_dock_browser(&self, tab_id: usize) -> bool {
        self.dock_browsers.iter().any(|tab| tab.id == tab_id)
    }

    pub(crate) fn dock_browser(&self, tab_id: usize) -> Option<ViewHandle<BrowserView>> {
        self.dock_browsers.iter().find_map(|tab| match &tab.pane {
            WorkspacePane::Browser(browser) if tab.id == tab_id => Some(browser.clone()),
            _ => None,
        })
    }

    /// The sidebar browser on show (or the last one, if the choice is stale).
    pub(crate) fn active_dock_browser(&self) -> Option<(usize, ViewHandle<BrowserView>)> {
        let id = self
            .dock_browser_active
            .filter(|id| self.is_dock_browser(*id))
            .or_else(|| self.dock_browsers.last().map(|tab| tab.id))?;
        self.dock_browser(id).map(|browser| (id, browser))
    }

    /// A new browser tab in the right sidebar, shown at once. `focus` gives
    /// it the keyboard (the address bar of a blank one).
    pub(crate) fn open_dock_browser(
        &mut self,
        url: Option<BrowserUrl>,
        project_root: Option<PathBuf>,
        focus: bool,
        ctx: &mut ViewContext<Self>,
    ) -> usize {
        self.new_tab_picker_open = false;
        // A tab nothing has been opened in yet is reused rather than
        // joined by another blank one (the shown one first).
        if let Some((id, browser)) = self.blank_dock_browser(ctx) {
            if let Some(url) = url {
                ctx.update_view(&browser, |view, view_ctx| view.navigate(url, view_ctx));
            }
            self.show_dock_browser(id, focus, ctx);
            return id;
        }
        let project_root = project_root.or_else(|| self.active_project_root());
        // Built without focus: the main panes keep theirs until the
        // sidebar shows the page.
        let mut tab = self.create_browser_tab_focus(url, project_root, false, ctx);
        tab.hidden_from_sidebar = true;
        let id = tab.id;
        self.dock_browsers.push(tab);
        self.show_dock_browser(id, focus, ctx);
        id
    }

    /// A sidebar browser still on its start page (nothing opened from it),
    /// preferring the one on show.
    fn blank_dock_browser(
        &self,
        ctx: &ViewContext<Self>,
    ) -> Option<(usize, ViewHandle<BrowserView>)> {
        let blank = |browser: &ViewHandle<BrowserView>| {
            browser.read(ctx, |view, _| view.session().url.is_blank())
        };
        if let Some((id, browser)) = self.active_dock_browser() {
            if blank(&browser) {
                return Some((id, browser));
            }
        }
        self.dock_browsers.iter().find_map(|tab| match &tab.pane {
            WorkspacePane::Browser(browser) if blank(browser) => Some((tab.id, browser.clone())),
            _ => None,
        })
    }

    /// Show sidebar browser `tab_id` in the right sidebar's Browser tab.
    pub(crate) fn show_dock_browser(
        &mut self,
        tab_id: usize,
        focus: bool,
        ctx: &mut ViewContext<Self>,
    ) {
        if !self.is_dock_browser(tab_id) {
            return;
        }
        self.dock_browser_active = Some(tab_id);
        if self.environment_page != super::environment_panel::EnvironmentPage::Browser
            || !self.right_panel_visible
        {
            self.handle_action(
                &WorkspaceAction::SetProjectSidebarTab {
                    tab: SidebarTab::Browser,
                },
                ctx,
            );
        }
        if focus {
            if let Some(browser) = self.dock_browser(tab_id) {
                ctx.focus(&browser);
            }
        }
        self.sync_dock_browsers(ctx);
        self.schedule_session_save(ctx);
        ctx.notify();
    }

    /// Close sidebar browser `tab_id`; its neighbour takes its place. The
    /// last one closing leaves the sidebar on Files.
    pub(crate) fn close_dock_browser(&mut self, tab_id: usize, ctx: &mut ViewContext<Self>) {
        let Some(index) = self.dock_browsers.iter().position(|tab| tab.id == tab_id) else {
            return;
        };
        let tab = self.dock_browsers.remove(index);
        self.agent_browsers.closed(tab_id);
        tab.pane.set_workspace_active(false, ctx);
        self.dispose_surface_panes(std::slice::from_ref(&tab), ctx);
        if self.dock_browser_active == Some(tab_id) {
            self.dock_browser_active = self
                .dock_browsers
                .get(index)
                .or_else(|| self.dock_browsers.get(index.saturating_sub(1)))
                .map(|tab| tab.id);
        }
        if self.dock_browsers.is_empty()
            && self.environment_page == super::environment_panel::EnvironmentPage::Browser
        {
            if self.right_panel_visible {
                self.handle_action(
                    &WorkspaceAction::SetProjectSidebarTab {
                        tab: SidebarTab::Files,
                    },
                    ctx,
                );
            } else {
                // Agents close their pages when they finish: a closed
                // sidebar is ready on Files, and stays closed.
                self.sidebar_open_tabs.open_tab(SidebarTab::Files);
                self.sync_sidebar_open_tabs(ctx);
                self.environment_page = super::environment_panel::EnvironmentPage::Files;
            }
        }
        self.sync_dock_browsers(ctx);
        self.schedule_session_save(ctx);
        ctx.notify();
    }

    /// A sidebar browser tab dragged onto another moves to its place:
    /// dragged right it lands after the target, dragged left before it.
    pub(crate) fn move_dock_browser(
        &mut self,
        source: usize,
        target: usize,
        ctx: &mut ViewContext<Self>,
    ) {
        let from = self.dock_browsers.iter().position(|tab| tab.id == source);
        let to = self.dock_browsers.iter().position(|tab| tab.id == target);
        let (Some(from), Some(to)) = (from, to) else {
            return;
        };
        if from == to {
            return;
        }
        let tab = self.dock_browsers.remove(from);
        self.dock_browsers
            .insert(to.min(self.dock_browsers.len()), tab);
        self.sync_dock_browsers(ctx);
        // The order is part of the saved workspace.
        ctx.notify();
    }

    /// Tell every sidebar browser whether it is on screen (only the shown
    /// one runs its page) and refresh the tab strip under the address bar.
    pub(crate) fn sync_dock_browsers(&mut self, ctx: &mut ViewContext<Self>) {
        let page_shown = self.right_panel_visible
            && !self.settings_open
            && self.environment_page == super::environment_panel::EnvironmentPage::Browser;
        let active = self.active_dock_browser().map(|(id, _)| id);
        let tabs: Vec<DockTab> = self
            .dock_browsers
            .iter()
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) => {
                    let (title, favicon) = browser.read(ctx, |browser, _| {
                        (browser.title(), browser.favicon_path().map(PathBuf::from))
                    });
                    Some(DockTab {
                        id: tab.id,
                        title,
                        favicon,
                        active: Some(tab.id) == active,
                    })
                }
                _ => None,
            })
            .collect();
        let browsers: Vec<(usize, ViewHandle<BrowserView>)> = self
            .dock_browsers
            .iter()
            .filter_map(|tab| match &tab.pane {
                WorkspacePane::Browser(browser) => Some((tab.id, browser.clone())),
                _ => None,
            })
            .collect();
        for (id, browser) in browsers {
            let shown = page_shown && Some(id) == active;
            let tabs = tabs.clone();
            ctx.update_view(&browser, |view, view_ctx| {
                view.set_dock_tabs(Some(tabs), view_ctx);
                view.set_active(shown, view_ctx);
            });
        }
    }

    /// The sidebar's Browser tab with nothing open yet starts a blank page.
    pub(crate) fn ensure_dock_browser(&mut self, ctx: &mut ViewContext<Self>) {
        if self.dock_browsers.is_empty() {
            let project_root = self.active_project_root();
            let mut tab = self.create_browser_tab_focus(None, project_root, false, ctx);
            tab.hidden_from_sidebar = true;
            self.dock_browser_active = Some(tab.id);
            self.dock_browsers.push(tab);
        }
    }

    /// Browsers saved in the main panes by older builds move into the right
    /// sidebar: out of every workspace tab and split. A workspace tab left
    /// with nothing closes when its workspace has other tabs.
    pub(crate) fn move_browsers_to_dock(&mut self, ctx: &mut ViewContext<Self>) {
        let mut moved = Vec::new();
        let active_emptied = take_browsers(
            &mut self.tabs,
            &mut self.split_tree,
            &mut self.active_tab_id,
            &mut moved,
        );
        let mut emptied = Vec::new();
        if active_emptied {
            emptied.push(self.active_workspace_tab_id);
        }
        for surface in &mut self.parked_workspace_tabs {
            if take_browsers(
                &mut surface.panes,
                &mut surface.split_tree,
                &mut surface.active_tab_id,
                &mut moved,
            ) {
                emptied.push(surface.id);
            }
        }
        if moved.is_empty() {
            return;
        }
        for mut tab in moved {
            tab.hidden_from_sidebar = true;
            tab.pane.set_workspace_active(false, ctx);
            // This runs before the restored panes are subscribed, and that
            // pass only sees the main panes these just left.
            super::tabs_panes::subscribe_workspace_pane(
                tab.id,
                &tab.pane,
                self.persistence_writer.sender(),
                ctx,
            );
            self.dock_browsers.push(tab);
        }
        if self.dock_browser_active.is_none() {
            self.dock_browser_active = self.dock_browsers.last().map(|tab| tab.id);
        }
        for surface_id in emptied {
            let shared = self.workspaces.iter().any(|workspace| {
                workspace.tab_ids.contains(&surface_id) && workspace.tab_ids.len() > 1
            });
            if shared && self.workspace_tab_order.len() > 1 {
                self.handle_action(
                    &WorkspaceAction::CloseWorkspaceTabConfirmed {
                        workspace_tab_id: surface_id,
                    },
                    ctx,
                );
            }
        }
        if !self.tabs.iter().any(|tab| tab.id == self.active_tab_id) {
            if let Some(first) = self.tabs.first() {
                self.active_tab_id = first.id;
            }
        }
        self.update_active_pane(ctx);
        self.sync_dock_browsers(ctx);
        self.schedule_session_save(ctx);
    }

    /// The sidebar's browsers, for the saved session.
    pub(crate) fn serialize_dock_browsers(
        &self,
        app: &warpui::AppContext,
    ) -> (
        Vec<dragent_persistence::SerializedDockBrowser>,
        Option<uuid::Uuid>,
    ) {
        let mut active = None;
        let browsers = self
            .dock_browsers
            .iter()
            .filter_map(|tab| match &tab.pane {
                // A project's own page has no address after a restart.
                WorkspacePane::Browser(browser)
                    if browser.read(app, |browser, _| {
                        crate::browser::file_server::is_ours(browser.session().url.as_str())
                    }) =>
                {
                    None
                }
                WorkspacePane::Browser(browser) => {
                    let (uuid, url) = browser.read(app, |browser, _| {
                        (
                            browser.session().pane_id,
                            browser.session().url.as_str().to_string(),
                        )
                    });
                    if self.dock_browser_active == Some(tab.id) {
                        active = Some(uuid);
                    }
                    Some(dragent_persistence::SerializedDockBrowser {
                        uuid,
                        url,
                        project_root: tab.project_root.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        (browsers, active)
    }

    /// Bring back the sidebar's browsers from the saved session, asleep
    /// until shown.
    pub(crate) fn restore_dock_browsers(
        &mut self,
        document: &dragent_persistence::SerializedDocumentSession,
        ctx: &mut ViewContext<Self>,
    ) {
        for saved in &document.dock_browsers {
            let url = BrowserUrl::parse(&saved.url)
                .unwrap_or_else(|_| BrowserUrl::parse("about:blank").expect("static URL"));
            let owner = super::browser_tabs::browser_owner(
                &dragent_persistence::current_org(),
                saved.project_root.as_deref(),
            );
            let session =
                dragent_workspace_model::BrowserPaneSession::restore(saved.uuid, owner, url);
            let pane = Self::spawn_browser_pane(
                session,
                saved.project_root.clone(),
                self.workspace_theme(),
                self.ui_font,
                ctx,
            );
            let id = self.next_tab_id;
            self.next_tab_id += 1;
            super::tabs_panes::subscribe_workspace_pane(
                id,
                &pane,
                self.persistence_writer.sender(),
                ctx,
            );
            let surface_id = self.register_surface(&pane, ctx);
            if document.dock_browser_active == Some(saved.uuid) {
                self.dock_browser_active = Some(id);
            }
            self.dock_browsers.push(PaneTab {
                id,
                surface_id,
                title: "Browser".to_string(),
                custom_label: None,
                color: None,
                work_item_id: None,
                project_root: saved.project_root.clone(),
                hidden_from_sidebar: true,
                pane,
            });
        }
        self.sync_dock_browsers(ctx);
    }
}

/// Take the browser panes out of one workspace tab's panes and layout.
/// Returns whether the tab was left with no panes.
fn take_browsers(
    panes: &mut Vec<PaneTab>,
    split_tree: &mut Option<PaneLayout>,
    active_tab_id: &mut usize,
    moved: &mut Vec<PaneTab>,
) -> bool {
    if !panes.iter().any(|tab| tab.pane.is_browser()) {
        return false;
    }
    let mut kept = Vec::with_capacity(panes.len());
    for tab in panes.drain(..) {
        if tab.pane.is_browser() {
            if let Some(layout) = split_tree.as_mut() {
                if !layout.close_pane(tab.id) && layout.contains(tab.id) {
                    // The layout's last pane: the split is gone.
                    *split_tree = None;
                }
            }
            moved.push(tab);
        } else {
            kept.push(tab);
        }
    }
    *panes = kept;
    if split_tree
        .as_ref()
        .is_some_and(|layout| layout.panes().len() < 2)
    {
        *split_tree = None;
    }
    if !panes.iter().any(|tab| tab.id == *active_tab_id) {
        if let Some(first) = panes.first() {
            *active_tab_id = first.id;
        }
    }
    panes.is_empty()
}
