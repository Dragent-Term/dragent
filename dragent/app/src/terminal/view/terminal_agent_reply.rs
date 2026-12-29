//! Asking the agent from a terminal: the command line stays a command line.

use warpui::{AppContext, ReadModel, UpdateView, ViewContext};

use super::terminal_view::TerminalView;
use crate::agent::controller::block::AgentBlock;
use crate::chat::in_terminal::{lane_width, latest_turn, Turns};

/// What asking for `command` to be fixed reads as. What it takes is told to
/// the agent beside it.
pub(crate) fn fix_words(command: &str) -> String {
    let command = crate::chat::layout::first_line(command.trim(), 120).replace('`', "'");
    crate::i18n::translate_fmt("terminal.agent.fix-command", "Fix `{command}`", &[("command", &command)])
}

impl TerminalView {
    /// What the agent's blocks in the terminal are drawn with.
    pub(crate) fn turns<'a>(&'a self, blocks: &'a [AgentBlock], app: &AppContext) -> Turns<'a> {
        let mut ctx = self.block_render_context(app);
        let edges = 2.0 * crate::theme::TERMINAL_PADDING_LEFT;
        ctx.content_width_px = lane_width((self.dir_listing_viewport_width(app) - edges).max(80.0));
        Turns {
            ctx,
            blocks,
            open: &self.chat_open,
            latest: latest_turn(blocks),
            busy: self.agent_controller.read(app, |controller, _| controller.is_busy()),
            may_act: !self.remote_read_only,
        }
    }

    /// The person's own agent answers in this tab, not Dragent's.
    pub(crate) fn helper_answers(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        return !self.is_builtin_agent_tab() && crate::agent::terminal_helper::agent().is_some();
        #[cfg(target_family = "wasm")]
        false
    }

    /// Ask the agent, leaving a half-typed command where it is.
    pub(crate) fn ask_from_the_terminal(
        &mut self,
        request: String,
        found: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        let typed = self.command_editor.read(ctx, |editor, _| editor.get_text().to_string());
        self.submit_agent_query_with_system_context(request, found, None, ctx);
        if !typed.is_empty() {
            ctx.update_view(&self.command_editor, |editor, ectx| editor.set_text(&typed, ectx));
        }
    }
}
