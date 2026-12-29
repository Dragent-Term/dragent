//! What the guided tour points at in a terminal: "Ask", and the agent's box
//! it opens.

use warpui::{ReadView, ViewContext};

use super::actions::SuggestAct;
use super::terminal_view::TerminalView;
use crate::terminal::suggestion::Stage;

/// "Ask", over the command line.
pub(crate) const ASK_BUTTON: &str = "terminal-ask-button";
/// The agent's box, once it is open.
pub(crate) const ASK_BOX: &str = "terminal-ask-box";

impl TerminalView {
    /// Opens the agent's box to show it, unless the person has something
    /// going there or on the command line.
    pub(crate) fn tour_opens_ask(&mut self, ctx: &mut ViewContext<Self>) -> bool {
        let typed = self
            .command_editor
            .read(ctx, |editor, _| !editor.get_text().trim().is_empty());
        if typed || !self.suggests() || self.suggestion_shown().is_some() {
            return false;
        }
        self.act_on_suggestion(SuggestAct::Ask, ctx);
        self.suggestion_shown().is_some()
    }

    /// Puts it away again, as long as nothing was asked.
    pub(crate) fn tour_closes_ask(&mut self, ctx: &mut ViewContext<Self>) {
        if self
            .suggestion_shown()
            .is_some_and(|card| matches!(card.stage, Stage::Asking | Stage::Trouble(_)))
        {
            self.act_on_suggestion(SuggestAct::Close, ctx);
        }
    }
}
