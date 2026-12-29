//! Which terminal went on from which chat, so the way back leads to the one
//! that is still open and not to another copy. Kept with the open tabs.

use uuid::Uuid;
use warpui::{AppContext, ViewContext};

use super::action::PromptAgent;
use super::action_projects::prompt_agent_for_key;
use super::chat_tabs::place_of;
use super::pane::WorkspacePane;
use super::view::{PaneTab, WorkspaceView};
use super::WorkspaceAction;

impl WorkspaceView {
    /// Terminal `pane` goes on from `chat`.
    pub(super) fn went_on_from(&mut self, pane: Uuid, chat: Uuid, ctx: &mut ViewContext<Self>) {
        self.chat_tabs.copies.insert(pane, chat);
        self.schedule_session_save(ctx);
    }

    fn open_pane(&self, pane: Uuid, app: &AppContext) -> Option<&PaneTab> {
        let terminal = |tab: &&PaneTab| {
            matches!(tab.pane, WorkspacePane::Terminal(_)) && tab.pane.pane_uuid(app) == pane
        };
        self.surfaces().flat_map(|(_, panes)| panes).find(terminal)
    }

    /// The chat terminal `pane` went on from, while it is open in any window.
    pub(super) fn open_chat_behind(&self, pane: Uuid, app: &AppContext) -> Option<Uuid> {
        let chat = *self.chat_tabs.copies.get(&pane)?;
        place_of(chat, app).map(|_| chat)
    }

    /// The open terminals that went on from `chat`, with their agents.
    pub(super) fn open_copies_of(&self, chat: Uuid, app: &AppContext) -> Vec<(PromptAgent, Uuid)> {
        let copies = self.chat_tabs.copies.iter().filter(|(_, from)| **from == chat);
        let agent_of = |pane: Uuid| match &self.open_pane(pane, app)?.pane {
            WorkspacePane::Terminal(terminal) => {
                let agent = |view: &crate::terminal::TerminalView, app: &AppContext| {
                    view.cli_chat_provider(app).or_else(|| view.agent_id.clone())
                };
                prompt_agent_for_key(&terminal.read(app, agent)?)
            }
            _ => None,
        };
        copies.filter_map(|(pane, _)| Some((agent_of(*pane)?, *pane))).collect()
    }

    /// Bring open terminal `pane` to the front.
    pub(super) fn go_to_terminal(&mut self, pane: Uuid, ctx: &mut ViewContext<Self>) {
        let action = WorkspaceAction::OpenAgentPane { pane: pane.to_string() };
        warpui::TypedActionView::handle_action(self, &action, ctx);
    }

    /// The links worth keeping: those of terminals that are still open.
    pub(super) fn copies_to_save(&self, app: &AppContext) -> std::collections::BTreeMap<Uuid, Uuid> {
        let copies = self.chat_tabs.copies.iter();
        copies.filter(|(pane, _)| self.open_pane(**pane, app).is_some()).map(|(pane, chat)| (*pane, *chat)).collect()
    }
}
