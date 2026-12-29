//! The automations page following the app's theme.

use warpui::{UpdateView, ViewContext};

use super::view::AutomationsView;
use crate::theme::Theme;

impl AutomationsView {
    /// The app's theme changed: repaint the page and its text fields in it.
    /// The fields keep their own colours, so each has to be told.
    pub(crate) fn set_theme(&mut self, theme: Theme, ctx: &mut ViewContext<Self>) {
        self.theme = theme;
        for editor in [
            &self.search_editor,
            &self.name_editor,
            &self.prompt_editor,
            &self.branch_search_editor,
            &self.tag_editor,
            &self.copy_editor,
            &self.watch_query_editor,
            &self.agent_search_editor,
        ] {
            ctx.update_view(editor, |input, input_ctx| input.set_theme(theme, input_ctx));
        }
        ctx.notify();
    }
}
