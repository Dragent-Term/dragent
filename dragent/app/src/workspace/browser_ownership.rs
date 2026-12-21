//! Which agent opened which sidebar browser tab.
//!
//! An agent (the built-in one, or a CLI agent in a terminal tab) reuses the
//! tab it opened instead of opening another for every page, and closes it
//! when it is done. The registry is in memory only and pure bookkeeping:
//! the workspace asks it questions and does the closing.
//!
//! The "owner" is the pane-tab id of the terminal the agent runs in (what
//! `cli_caller_tab` identifies); the "browser" is the sidebar browser's tab id.

use std::time::Duration;

use warpui::r#async::Timer;
use warpui::ViewContext;

use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use crate::browser::agent::{self, AgentReply};

#[derive(Debug, Clone, PartialEq, Eq)]
struct Owned {
    browser: usize,
    owner: usize,
    /// A command-line agent (Claude Code, Codex…) was seen running in the
    /// owner's terminal. Once it is gone from there, so are its tabs.
    cli_agent: bool,
}

#[derive(Debug, Default)]
pub(crate) struct AgentBrowsers {
    owned: Vec<Owned>,
    /// Tabs whose owner is gone, waiting to be closed (the code that learns
    /// of a closed terminal has no view context to close them with).
    orphaned: Vec<usize>,
}

impl AgentBrowsers {
    /// `owner` opened (or took over a blank) browser tab `browser`.
    pub(crate) fn claim(&mut self, browser: usize, owner: usize, cli_agent: bool) {
        self.owned.retain(|entry| entry.browser != browser);
        self.owned.push(Owned {
            browser,
            owner,
            cli_agent,
        });
    }

    /// The tab `owner` opened earlier and still has, the newest first. Tabs
    /// the person took over are no longer in the registry, so never match.
    pub(crate) fn reusable(&self, owner: usize, exists: impl Fn(usize) -> bool) -> Option<usize> {
        self.owned
            .iter()
            .rev()
            .find(|entry| entry.owner == owner && exists(entry.browser))
            .map(|entry| entry.browser)
    }

    /// Every tab `owner` opened and still holds, oldest first.
    pub(crate) fn owned_by(&self, owner: usize) -> Vec<usize> {
        self.owned
            .iter()
            .filter(|entry| entry.owner == owner)
            .map(|entry| entry.browser)
            .collect()
    }

    pub(crate) fn owner_of(&self, browser: usize) -> Option<usize> {
        self.owned
            .iter()
            .find(|entry| entry.browser == browser)
            .map(|entry| entry.owner)
    }

    /// The person clicked, typed in or navigated tab `browser`: it is theirs.
    /// Returns whether it had an owner.
    pub(crate) fn taken_over(&mut self, browser: usize) -> bool {
        let before = self.owned.len();
        self.owned.retain(|entry| entry.browser != browser);
        self.orphaned.retain(|id| *id != browser);
        self.owned.len() != before
    }

    /// Tab `browser` is closed: forget it.
    pub(crate) fn closed(&mut self, browser: usize) {
        self.taken_over(browser);
    }

    /// Note whether a command-line agent is running in `owner`'s terminal.
    pub(crate) fn note_agent(&mut self, owner: usize, running: bool) {
        if running {
            for entry in self.owned.iter_mut().filter(|entry| entry.owner == owner) {
                entry.cli_agent = true;
            }
        }
    }

    /// Whether `owner` had a command-line agent that is not running any more.
    pub(crate) fn agent_finished(&self, owner: usize, running: bool) -> bool {
        !running
            && self
                .owned
                .iter()
                .any(|entry| entry.owner == owner && entry.cli_agent)
    }

    /// `owner` is gone (its terminal closed, its agent exited): its tabs
    /// are queued to close.
    pub(crate) fn owner_gone(&mut self, owner: usize) {
        let mut released = Vec::new();
        self.owned.retain(|entry| {
            if entry.owner == owner {
                released.push(entry.browser);
                false
            } else {
                true
            }
        });
        self.orphaned.extend(released);
    }

    pub(crate) fn take_orphaned(&mut self) -> Vec<usize> {
        std::mem::take(&mut self.orphaned)
    }

    pub(crate) fn has_orphans(&self) -> bool {
        !self.orphaned.is_empty()
    }
}

/// How long a finished agent's tabs wait, so a briefly missing process
/// (an agent restarting itself) doesn't cost it its page.
const EXIT_GRACE: Duration = Duration::from_secs(3);

impl WorkspaceView {
    /// Whether a command-line agent is running in terminal tab `tab_id`.
    fn cli_agent_running(&self, tab_id: usize, ctx: &ViewContext<Self>) -> bool {
        self.tabs
            .iter()
            .chain(
                self.parked_workspace_tabs
                    .iter()
                    .flat_map(|surface| surface.panes.iter()),
            )
            .find(|tab| tab.id == tab_id)
            .is_some_and(|tab| match &tab.pane {
                WorkspacePane::Terminal(_) => tab.pane.active_ai_tool(ctx).is_some(),
                _ => false,
            })
    }

    /// An agent command came from terminal tab `tab_id`: note whether a
    /// command-line agent is running there (it is what ends its tabs).
    pub(crate) fn note_agent_activity(&mut self, tab_id: usize, ctx: &ViewContext<Self>) {
        let running = self.cli_agent_running(tab_id, ctx);
        self.agent_browsers.note_agent(tab_id, running);
    }

    /// Record that the caller opened sidebar browser `browser`.
    pub(crate) fn claim_agent_browser(
        &mut self,
        browser: usize,
        owner: usize,
        ctx: &ViewContext<Self>,
    ) {
        let running = self.cli_agent_running(owner, ctx);
        self.agent_browsers.claim(browser, owner, running);
    }

    /// A terminal's agent may have exited: when it is gone, close the tabs it
    /// opened (after a short grace) that the person hasn't taken over.
    pub(crate) fn check_agent_exit(&mut self, tab_id: usize, ctx: &mut ViewContext<Self>) {
        if self.agent_browsers.owned_by(tab_id).is_empty() {
            return;
        }
        ctx.spawn(Timer::after(EXIT_GRACE), move |view, _, ctx| {
            let running = view.cli_agent_running(tab_id, ctx);
            view.agent_browsers.note_agent(tab_id, running);
            if view.agent_browsers.agent_finished(tab_id, running) {
                view.agent_browsers.owner_gone(tab_id);
                view.close_orphaned_agent_browsers(ctx);
            }
        });
    }

    /// Close the tabs whose owner went away.
    pub(crate) fn close_orphaned_agent_browsers(&mut self, ctx: &mut ViewContext<Self>) {
        if !self.agent_browsers.has_orphans() {
            return;
        }
        for browser in self.agent_browsers.take_orphaned() {
            if self.is_dock_browser(browser) {
                self.close_dock_browser(browser, ctx);
            }
        }
    }

    /// `dragent browser close [--pane ID]`: the named tab, or with none every
    /// tab the caller opened. An agent may close only its own tabs unless it
    /// names one.
    pub(crate) fn close_browser_for_agent(
        &mut self,
        caller: Option<(usize, usize)>,
        named: Option<usize>,
        reply: AgentReply,
        ctx: &mut ViewContext<Self>,
    ) {
        let targets = match close_targets(
            named,
            caller.map(|(_, tab)| tab),
            |tab| self.agent_browsers.owned_by(tab),
            |id| self.is_dock_browser(id),
        ) {
            Ok(targets) => targets,
            Err(CloseRefused::NoSuchBrowser(id)) => {
                return reply(Err(agent::failure(
                    dragent_host::outcome::Status::InvalidTarget,
                    "no_such_browser",
                    format!("There's no sidebar browser {id}."),
                    "`dragent browser list` shows the browser tabs and their ids.",
                )))
            }
        };
        if targets.is_empty() {
            return reply(Ok("You have no browser tab open.".into()));
        }
        for id in &targets {
            self.agent_browsers.closed(*id);
            self.close_dock_browser(*id, ctx);
        }
        let ids = targets
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        reply(Ok(format!(
            "Closed browser tab{} {ids}.",
            if targets.len() == 1 { "" } else { "s" }
        )))
    }

    /// The person acted in sidebar browser `tab_id`: it is theirs now.
    pub(crate) fn browser_taken_over(&mut self, tab_id: usize) {
        self.agent_browsers.taken_over(tab_id);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CloseRefused {
    NoSuchBrowser(usize),
}

/// The tabs `close` shuts: the one named (any, if it exists), else every tab
/// the caller opened.
fn close_targets(
    named: Option<usize>,
    caller: Option<usize>,
    owned_by: impl Fn(usize) -> Vec<usize>,
    exists: impl Fn(usize) -> bool,
) -> Result<Vec<usize>, CloseRefused> {
    match named {
        Some(id) if exists(id) => Ok(vec![id]),
        Some(id) => Err(CloseRefused::NoSuchBrowser(id)),
        None => Ok(caller.map(owned_by).unwrap_or_default()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_reuses_the_tab_it_opened() {
        let mut registry = AgentBrowsers::default();
        assert_eq!(registry.reusable(1, |_| true), None);
        registry.claim(10, 1, false);
        registry.claim(11, 2, false);
        assert_eq!(registry.reusable(1, |_| true), Some(10));
        assert_eq!(registry.reusable(2, |_| true), Some(11));
        assert_eq!(registry.reusable(3, |_| true), None);
        // The newest of an agent's own tabs wins.
        registry.claim(12, 1, false);
        assert_eq!(registry.reusable(1, |_| true), Some(12));
        // A tab that no longer exists is skipped.
        assert_eq!(registry.reusable(1, |id| id != 12), Some(10));
    }

    #[test]
    fn a_tab_the_person_took_over_is_not_reused_or_closed() {
        let mut registry = AgentBrowsers::default();
        registry.claim(10, 1, true);
        assert!(registry.taken_over(10));
        assert!(!registry.taken_over(10));
        assert_eq!(registry.reusable(1, |_| true), None);
        assert!(registry.owned_by(1).is_empty());
        registry.owner_gone(1);
        assert!(registry.take_orphaned().is_empty());
    }

    #[test]
    fn a_gone_owner_releases_only_its_own_tabs() {
        let mut registry = AgentBrowsers::default();
        registry.claim(10, 1, false);
        registry.claim(11, 1, false);
        registry.claim(12, 2, false);
        registry.owner_gone(1);
        assert!(registry.has_orphans());
        assert_eq!(registry.take_orphaned(), vec![10, 11]);
        assert!(!registry.has_orphans());
        assert_eq!(registry.owned_by(2), vec![12]);
        assert_eq!(registry.owner_of(12), Some(2));
        assert_eq!(registry.owner_of(10), None);
    }

    #[test]
    fn a_closed_tab_is_forgotten_even_while_queued() {
        let mut registry = AgentBrowsers::default();
        registry.claim(10, 1, false);
        registry.owner_gone(1);
        registry.closed(10);
        assert!(registry.take_orphaned().is_empty());
        registry.claim(11, 1, false);
        registry.closed(11);
        assert!(registry.owned_by(1).is_empty());
    }

    #[test]
    fn a_command_line_agent_that_left_costs_it_its_tabs() {
        let mut registry = AgentBrowsers::default();
        // A person's own shell (no agent ever seen) keeps its tabs.
        registry.claim(10, 1, false);
        assert!(!registry.agent_finished(1, false));
        // An agent seen running, then gone.
        registry.claim(11, 2, false);
        registry.note_agent(2, true);
        assert!(!registry.agent_finished(2, true));
        assert!(registry.agent_finished(2, false));
        // Another terminal's agent is not this one's.
        assert!(!registry.agent_finished(3, false));
    }

    #[test]
    fn claiming_a_tab_again_moves_it_to_the_new_owner() {
        let mut registry = AgentBrowsers::default();
        registry.claim(10, 1, false);
        registry.claim(10, 2, false);
        assert!(registry.owned_by(1).is_empty());
        assert_eq!(registry.owned_by(2), vec![10]);
    }

    #[test]
    fn close_without_an_id_shuts_the_callers_tabs_only() {
        let owned = |owner: usize| if owner == 1 { vec![10, 11] } else { vec![] };
        let exists = |id: usize| [10, 11, 12].contains(&id);
        assert_eq!(
            close_targets(None, Some(1), owned, exists),
            Ok(vec![10, 11])
        );
        assert_eq!(close_targets(None, Some(2), owned, exists), Ok(vec![]));
        assert_eq!(close_targets(None, None, owned, exists), Ok(vec![]));
    }

    #[test]
    fn close_with_an_id_shuts_that_tab_even_if_it_is_not_the_callers() {
        let owned = |_: usize| vec![10];
        let exists = |id: usize| [10, 12].contains(&id);
        assert_eq!(
            close_targets(Some(12), Some(1), owned, exists),
            Ok(vec![12])
        );
        assert_eq!(
            close_targets(Some(99), Some(1), owned, exists),
            Err(CloseRefused::NoSuchBrowser(99))
        );
    }
}
