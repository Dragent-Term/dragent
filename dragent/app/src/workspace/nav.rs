//! Back / forward for the window: record where the person goes after each
//! action, and take them there again on request. Going back or forward
//! never records an entry of its own.

use warpui::{TypedActionView, UpdateView, ViewContext};

use super::action::WorkspaceAction;
use super::nav_history::{NavEntry, NavHistory, NavScreen};
use super::view::WorkspaceView;

impl WorkspaceView {
    /// Where the person is now.
    pub(crate) fn nav_entry(&self, ctx: &ViewContext<Self>) -> NavEntry {
        let screen = if self.settings_open {
            NavScreen::Settings
        } else if self.automations_open {
            NavScreen::Automations
        } else if self.teams_open {
            NavScreen::Teams
        } else if self.tasks_open {
            NavScreen::Tasks
        } else if self.kanban_open {
            NavScreen::Kanban
        } else if self.pull_requests_open {
            NavScreen::PullRequests
        } else {
            NavScreen::Home
        };
        NavEntry {
            screen,
            workspace_tab: self.active_workspace_tab_id,
            pane_tab: self
                .tabs
                .iter()
                .any(|tab| tab.id == self.active_tab_id)
                .then_some(self.active_tab_id),
            settings_section: (screen == NavScreen::Settings)
                .then(|| self.settings_view.as_ref(ctx).section),
        }
    }

    /// Whether an old entry can still be shown: its workspace and tab exist.
    fn nav_entry_valid(&self, entry: &NavEntry) -> bool {
        if !self.workspace_tab_order.contains(&entry.workspace_tab)
            && entry.workspace_tab != self.active_workspace_tab_id
        {
            return false;
        }
        let Some(pane) = entry.pane_tab else {
            return true;
        };
        if entry.workspace_tab == self.active_workspace_tab_id {
            self.tabs.iter().any(|tab| tab.id == pane)
        } else {
            self.parked_workspace_tabs
                .iter()
                .find(|parked| parked.id == entry.workspace_tab)
                .is_some_and(|parked| parked.panes.iter().any(|tab| tab.id == pane))
        }
    }

    pub(crate) fn nav_can_back(&self) -> bool {
        self.nav_history
            .as_ref()
            .is_some_and(|h| h.can_back(|e| self.nav_entry_valid(e)))
    }

    pub(crate) fn nav_can_forward(&self) -> bool {
        self.nav_history
            .as_ref()
            .is_some_and(|h| h.can_forward(|e| self.nav_entry_valid(e)))
    }

    /// After an action: remember the place the person ended up. `seed` is the
    /// place before the action, used once to start the history.
    pub(crate) fn record_nav(&mut self, seed: Option<NavEntry>, ctx: &mut ViewContext<Self>) {
        // Every place the person is on counts as a visit (the search
        // window's recent workspaces), going back and forward included.
        let visited = self.active_workspace_tab_id;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.workspace_visits.insert(visited, stamp);
        if self.nav_restoring {
            return;
        }
        let now = self.nav_entry(ctx);
        let changed = match (&mut self.nav_history, seed) {
            (Some(history), _) => history.push(now),
            (None, first) => {
                let mut history = NavHistory::new(first.unwrap_or(now));
                history.push(now);
                self.nav_history = Some(history);
                true
            }
        };
        if changed {
            ctx.notify();
        }
    }

    /// Step through the history (`forward` or back) and show that place.
    pub(crate) fn nav_step(&mut self, forward: bool, ctx: &mut ViewContext<Self>) {
        let Some(mut history) = self.nav_history.take() else {
            return;
        };
        let valid = |entry: &NavEntry| self.nav_entry_valid(entry);
        let target = if forward {
            history.forward(valid)
        } else {
            history.back(valid)
        };
        self.nav_history = Some(history);
        if let Some(entry) = target {
            self.show_nav_entry(&entry, ctx);
        }
    }

    fn show_nav_entry(&mut self, entry: &NavEntry, ctx: &mut ViewContext<Self>) {
        self.nav_restoring = true;
        self.go_home_from_full_window(ctx);
        if entry.workspace_tab != self.active_workspace_tab_id {
            self.handle_action(
                &WorkspaceAction::SelectWorkspaceTab {
                    workspace_tab_id: entry.workspace_tab,
                },
                ctx,
            );
        }
        if let Some(tab_id) = entry.pane_tab.filter(|id| *id != self.active_tab_id) {
            self.handle_action(&WorkspaceAction::SelectTab { tab_id }, ctx);
        }
        match entry.screen {
            NavScreen::Home => {}
            NavScreen::Settings => {
                self.open_settings(ctx);
                if let Some(section) = entry.settings_section {
                    let settings = self.settings_view.clone();
                    ctx.update_view(&settings, |view, view_ctx| {
                        view.show_section(section, view_ctx)
                    });
                }
            }
            #[cfg(not(target_family = "wasm"))]
            NavScreen::Automations => self.open_automations(ctx),
            #[cfg(not(target_family = "wasm"))]
            NavScreen::Teams => self.open_teams(None, ctx),
            #[cfg(not(target_family = "wasm"))]
            NavScreen::Tasks => self.open_tasks(ctx),
            #[cfg(not(target_family = "wasm"))]
            NavScreen::Kanban => match self.kanban_root.clone() {
                Some(root) => self.open_tasks_for_project(root, ctx),
                None => self.open_tasks(ctx),
            },
            #[cfg(not(target_family = "wasm"))]
            NavScreen::PullRequests => self.open_pull_requests(ctx),
            #[cfg(target_family = "wasm")]
            _ => {}
        }
        self.nav_restoring = false;
        ctx.notify();
    }
}
