//! Applying a theme change to a whole window.

use warpui::{UpdateView, ViewContext};

use super::{InputEditor, WorkspaceView};
use crate::theme::Theme;

impl WorkspaceView {
    /// Re-colour this window for `new_theme` (the id it came from is
    /// `theme_id`). Every text field in the window follows first, so no
    /// input keeps the old theme's text colour (light text on a light
    /// page); then each screen applies its own variant of the theme on top
    /// (workspace colours, Settings' window material).
    pub(crate) fn apply_theme(
        &mut self,
        new_theme: Theme,
        theme_id: &str,
        ctx: &mut ViewContext<Self>,
    ) {
        self.theme = new_theme;
        new_theme.use_for_scrollbars();
        // The Dock icon deliberately does not follow the theme: it is the
        // person's own choice (Settings → Appearance), applied when that
        // choice changes — see `crate::app_icon::apply_app_icon`.
        let window = ctx.window_id();
        for editor in ctx.views_of_type::<InputEditor>(window).unwrap_or_default() {
            ctx.update_view(&editor, |editor, editor_ctx| {
                editor.set_theme(new_theme, editor_ctx);
            });
        }
        // Every browser (in a pane or the right sidebar): its toolbar and the
        // page's own light/dark follow the app's theme, not the system's.
        for browser in ctx
            .views_of_type::<crate::browser::BrowserView>(window)
            .unwrap_or_default()
        {
            ctx.update_view(&browser, |browser, browser_ctx| {
                browser.set_theme(new_theme, browser_ctx);
            });
        }
        // Every agent chat, also those in tabs that aren't shown.
        for chat in ctx
            .views_of_type::<crate::chat::tab::ChatTabView>(window)
            .unwrap_or_default()
        {
            ctx.update_view(&chat, |chat, chat_ctx| chat.set_theme(new_theme, chat_ctx));
        }

        let settings = self.settings_view.clone();
        let followed = theme_id.to_string();
        ctx.update_view(&settings, |view, view_ctx| {
            view.follow_theme(&followed, view_ctx)
        });
        let automations = self.automations_view.clone();
        ctx.update_view(&automations, |view, view_ctx| {
            view.set_theme(new_theme, view_ctx)
        });

        let lp = self.left_panel_view.clone();
        ctx.update_view(&lp, |lp_view, lp_ctx| {
            lp_view.set_theme(new_theme, lp_ctx);
        });

        let psv = self.project_sidebar_view.clone();
        ctx.update_view(&psv, |ps_view, ps_ctx| {
            ps_view.set_theme(new_theme, ps_ctx);
        });

        // Catch every agent conversation and terminal in the window, so a
        // view that lives outside our tab/parked/document_terminal maps (a
        // tool-spawned conversation, a detached lead, …) still re-colours.
        // Terminals get a plain base theme here; `sync_all_pane_colors`
        // below then overrides with the per-pane workspace tint.
        for agent in ctx
            .views_of_type::<crate::agent::conversation_view::AgentConversationView>(window)
            .unwrap_or_default()
        {
            ctx.update_view(&agent, |agent, agent_ctx| {
                agent.set_theme(new_theme, agent_ctx);
            });
        }
        for term in ctx
            .views_of_type::<crate::terminal::TerminalView>(window)
            .unwrap_or_default()
        {
            ctx.update_view(&term, |term, term_ctx| {
                term.set_theme(new_theme, term_ctx);
            });
        }

        let prs = self.pull_requests_view.clone();
        ctx.update_view(&prs, |page, c| page.set_theme(new_theme, c));
        let teams = self.teams_view.clone();
        ctx.update_view(&teams, |page, page_ctx| {
            page.set_theme(new_theme, page_ctx);
        });
        let automations = self.automations_view.clone();
        ctx.update_view(&automations, |page, page_ctx| page.set_theme(new_theme, page_ctx));
        let tasks = self.tasks_view.clone();
        ctx.update_view(&tasks, |page, page_ctx| page.set_theme(new_theme, page_ctx));

        self.sync_all_pane_colors(ctx);
        self.schedule_agent_theme_restarts(ctx);
        ctx.notify();
    }
}
