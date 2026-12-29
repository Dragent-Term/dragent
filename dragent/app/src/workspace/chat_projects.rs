//! A chat that hasn't started goes on in another project, or in none.

use std::path::PathBuf;

use uuid::Uuid;
use warpui::{AppContext, ReadView, UpdateView, ViewContext, ViewHandle};

use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use crate::chat::composer::ProjectChoice;
use crate::chat::tab::{Address, ChatTabView};

impl WorkspaceView {
    /// The projects the sidebar lists, in its order.
    pub(super) fn projects_for_chats(&self, app: &AppContext) -> Vec<ProjectChoice> {
        self.left_panel_view.read(app, |panel, _| {
            let projects = panel.projects.iter();
            projects
                .map(|project| ProjectChoice {
                    root: PathBuf::from(&project.key),
                    name: project.label.clone(),
                })
                .collect()
        })
    }

    /// The chat in pane `pane`, in front or not.
    fn chat_anywhere(&self, pane: Uuid, app: &AppContext) -> Option<ViewHandle<ChatTabView>> {
        let mut tabs = self.surfaces().flat_map(|(_, panes)| panes.iter());
        tabs.find_map(|tab| match &tab.pane {
            WorkspacePane::Chat(chat) if tab.pane.pane_uuid(app) == pane => Some(chat.clone()),
            _ => None,
        })
    }

    /// The chat in `pane` is still open and hasn't started.
    pub(super) fn can_move_chat(&self, pane: Uuid, app: &AppContext) -> bool {
        self.chat_anywhere(pane, app)
            .is_some_and(|chat| chat.read(app, |chat, _| chat.can_move()))
    }

    pub(super) fn move_new_chat(
        &mut self,
        pane: Uuid,
        project: Option<PathBuf>,
        ctx: &mut ViewContext<Self>,
    ) {
        let Some(project) = project else {
            return self.open_home_chat_from(Some(pane), ctx);
        };
        let Some(chat) = self.chat_anywhere(pane, ctx) else {
            return;
        };
        let address = chat.read(ctx, |chat, _| chat.same_agent());
        self.open_chat_there(address, project, Some(pane), ctx);
    }

    /// Open `address` in the workspace in front. What was typed and picked in
    /// the chat in pane `from` comes along, and that one closes.
    pub(super) fn open_or_move(
        &mut self,
        mut address: Address,
        folder: PathBuf,
        project: Option<PathBuf>,
        from: Option<Uuid>,
        ctx: &mut ViewContext<Self>,
    ) -> Option<ViewHandle<ChatTabView>> {
        let old = match from {
            // It was closed or started while the person was asked for trust.
            Some(from) if !self.can_move_chat(from, ctx) => return None,
            Some(from) => self.chat_anywhere(from, ctx),
            None => None,
        };
        if let Some(old) = &old {
            address = old.read(ctx, |old, _| old.same_agent());
        }
        let new = self.open_new_chat_in(address, Some(folder), project, ctx)?;
        if let (Some(old), Some(from)) = (old, from) {
            let carried = old.update(ctx, |old, ctx| old.pack(ctx));
            new.update(ctx, |new, ctx| new.unpack(carried, ctx));
            // The web viewer has no projects to move to.
            #[cfg(not(target_family = "wasm"))]
            self.close_agent_tab(from, ctx);
            #[cfg(target_family = "wasm")]
            let _ = from;
        }
        Some(new)
    }
}
