//! Carries out the buttons over an open file.

use warpui::{UpdateView, ViewContext};

use super::project_sidebar::DocumentAction;
use super::view::WorkspaceView;

impl WorkspaceView {
    pub(crate) fn document_action(&mut self, action: &DocumentAction, ctx: &mut ViewContext<Self>) {
        let sidebar = self.project_sidebar_view.clone();
        match action {
            DocumentAction::ToggleExplorer => {
                ctx.update_view(&sidebar, |view, ctx| {
                    let hidden = !view.explorer_hidden();
                    view.set_explorer_hidden(hidden, ctx);
                });
                self.schedule_session_save(ctx);
            }
            DocumentAction::TogglePage => {
                ctx.update_view(&sidebar, |view, ctx| view.toggle_page(ctx));
                self.schedule_session_save(ctx);
            }
            DocumentAction::CopyContents => {
                ctx.update_view(&sidebar, |view, ctx| view.copy_contents(ctx));
            }
            DocumentAction::OpenPageInBrowser => {
                if let Some((folder, page)) = sidebar.read(ctx, |view, ctx| view.page_address(ctx))
                {
                    self.open_dock_browser(Some(page), Some(folder), true, ctx);
                }
            }
            DocumentAction::FollowLink(url) => self.open_link(url, ctx),
        }
        ctx.notify();
    }
}
