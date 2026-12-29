//! Dragent's own tools need its account. When this terminal's agent was
//! refused one, the way in shows above the command line.

use uuid::Uuid;
use warpui::{AppContext, Element, ViewContext};

use super::terminal_view::TerminalView;
use crate::chat::tab::account;

impl TerminalView {
    /// Its agent works in conversation `chat`, or did.
    fn asked_in(&mut self, chat: Uuid) -> bool {
        self.agent_did
            .cards()
            .chain(self.suggestion.as_mut())
            .any(|card| card.work.at.is_some_and(|(at, _)| at == chat))
    }

    /// The agent was refused one of Dragent's tools in `chat`. False when
    /// that isn't this terminal's.
    pub(crate) fn needs_account(&mut self, chat: Uuid, ctx: &mut ViewContext<Self>) -> bool {
        let here = self.asked_in(chat);
        if here {
            self.needs_account = true;
            ctx.notify();
        }
        here
    }

    /// The person signed in to Dragent.
    pub(crate) fn has_account(&mut self, ctx: &mut ViewContext<Self>) {
        if std::mem::take(&mut self.needs_account) {
            self.ask_words(account::go_on(), ctx);
            ctx.notify();
        }
    }

    pub(super) fn render_account(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        self.needs_account
            .then(|| crate::terminal::suggestion::account::card(&self.block_render_context(app)))
    }
}
