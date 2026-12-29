//! "Restart agent session" in the command palette: a fresh agent in the chat
//! in front, with its earlier messages still above.

use warpui::{ViewContext, ViewHandle};

use super::pane::WorkspacePane;
use super::search_palette::ActionItem;
use super::search_palette_view::ActionId;
use super::WorkspaceView;
use crate::chat::tab::ChatTabView;
use crate::icons::AppIcon;

impl WorkspaceView {
    pub(super) fn chat_in_front(&self) -> Option<&ViewHandle<ChatTabView>> {
        let front = self.tabs.iter().find(|tab| tab.id == self.active_tab_id)?;
        match &front.pane {
            WorkspacePane::Chat(chat) => Some(chat),
            _ => None,
        }
    }

    /// Offered while a chat that was started is in front.
    pub(super) fn agent_session_action(
        &self,
        app: &warpui::AppContext,
    ) -> Option<(ActionId, ActionItem, AppIcon, Option<String>)> {
        self.chat_in_front()?.read(app, |chat, _| {
            chat.chat_id().filter(|_| !chat.is_share_guest())
        })?;
        let words = ["clear", "new session", "reset", "fresh", "chat"];
        let item = ActionItem {
            label: crate::i18n::translate(
                "workspace.search_palette.restart-agent-session",
                "Restart agent session",
            ),
            keywords: words.map(str::to_string).to_vec(),
            description: String::new(),
            requires_query: false,
        };
        Some((
            ActionId::RestartAgentSession,
            item,
            AppIcon::RefreshCw,
            None,
        ))
    }

    pub(super) fn restart_agent_session(&mut self, ctx: &mut ViewContext<Self>) {
        if let Some(chat) = self.chat_in_front().cloned() {
            chat.update(ctx, |chat, ctx| {
                chat.new_session();
                ctx.notify();
            });
        }
    }
}
