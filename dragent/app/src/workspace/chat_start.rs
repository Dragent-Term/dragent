//! A new workspace whose agent works in a chat instead of a terminal: the
//! chat is open and at work on the request as soon as the workspace shows.
//! And a chat opened from an agent's launch card, ready with what it picked.

use std::path::PathBuf;

use dragent_host::agent_accounts::Selection;
use dragent_host::chat::Access;
use uuid::Uuid;
use warpui::{UpdateView, ViewContext};

use super::action::PromptAgent;
use super::agent_launch_picker::AgentLaunchExtras;
use super::pane::WorkspacePane;
use super::view::{PaneTab, WorkspaceView};
use crate::chat::tab::remember::Setup;
use crate::chat::tab::view::Beginning;
use crate::chat::tab::Address;
use crate::terminal::view::agent_launch_choices as launch;

/// The access picked where the workspace is made, for a chat. One that
/// approves by itself has no equal there, so the chat asks about commands.
pub(super) fn picked_access(picked: launch::Access) -> Access {
    match picked {
        launch::Access::Ask => Access::Ask,
        launch::Access::AcceptEdits | launch::Access::Auto => Access::AcceptEdits,
        launch::Access::Full => Access::Full,
    }
}

/// Whether `agent` can work in a chat.
pub(crate) fn can_chat(agent: PromptAgent) -> bool {
    dragent_acp::is_chat_agent(agent.command_key())
}

/// `None`: the account the project uses.
fn account_id(picked: &Selection) -> Option<String> {
    match picked {
        Selection::Inherit => None,
        Selection::System => Some("system".into()),
        Selection::Profile(id) => Some(id.to_string()),
    }
}

fn new_chat(agent: PromptAgent) -> Address {
    Address {
        chat: None,
        agent: agent.command_key().to_string(),
        reading: None,
        seen: 0,
    }
}

impl WorkspaceView {
    /// Open a chat with `agent` in a new tab, set to what the launch card
    /// picked, with full access. No terminal and no command: the agent starts with the first
    /// message.
    pub(super) fn launch_chat(
        &mut self,
        agent: PromptAgent,
        account: &Selection,
        extras: AgentLaunchExtras,
        ctx: &mut ViewContext<Self>,
    ) {
        let setup = Setup {
            model: extras.model,
            effort: extras.effort,
            ..Setup::default()
        };
        if let Some(chat) = self.open_new_chat(new_chat(agent), None, ctx) {
            chat.update(ctx, |chat, ctx| chat.prepare(setup, account_id(account), ctx));
        }
    }

    /// The agent picked for a new workspace works in a chat.
    pub(super) fn prompt_as_chat(&self) -> bool {
        self.prompt_mode_chat && can_chat(self.prompt_agent)
    }

    /// The tab of a new workspace whose agent works in a chat, already
    /// started on `text` with what the screen has picked.
    pub(super) fn prompt_chat_tab(
        &mut self,
        root: PathBuf,
        text: String,
        files: Vec<PathBuf>,
        leads: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) -> PaneTab {
        let agent = self.prompt_agent;
        let picked = self.prompt_access.map_or(Access::Full, picked_access);
        let beginning = Beginning {
            setup: Setup {
                model: self.prompt_lead_model.clone().or_else(|| self.prompt_model.clone()),
                effort: self.prompt_effort.clone(),
                access: picked,
                ..Setup::default()
            },
            account: account_id(&self.prompt_agent_account),
            text,
            files,
            leads,
        };
        let tab = self.chat_tab(new_chat(agent), Uuid::new_v4(), root.clone(), Some(root), ctx);
        if let WorkspacePane::Chat(chat) = &tab.pane {
            chat.update(ctx, |chat, ctx| chat.begin(beginning, ctx));
        }
        tab
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_never_gets_more_access_than_was_picked() {
        assert_eq!(picked_access(launch::Access::Ask), Access::Ask);
        assert_eq!(picked_access(launch::Access::Auto), Access::AcceptEdits);
        assert_eq!(picked_access(launch::Access::Full), Access::Full);
    }

    #[test]
    fn only_agents_with_a_chat_offer_one() {
        assert!(can_chat(PromptAgent::Claude) && can_chat(PromptAgent::Cursor) && can_chat(PromptAgent::Goose));
        assert!(can_chat(PromptAgent::Antigravity) && !can_chat(PromptAgent::Dragent));
        assert!(!can_chat(PromptAgent::Letta));
    }
}
