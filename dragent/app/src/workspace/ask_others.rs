//! New chats with a message ready: one for each of several models, the person
//! staying in the chat they wrote in, or one from a prompt link.

use uuid::Uuid;
use warpui::{ViewContext, ViewHandle, WindowId};

use super::WorkspaceView;
use crate::chat::tab::{Address, Beginning, ChatTabView};

impl WorkspaceView {
    pub(super) fn ask_others(
        &mut self,
        from: &ViewHandle<ChatTabView>,
        (window, pane): (WindowId, Uuid),
        chats: Vec<(String, Beginning)>,
        ctx: &mut ViewContext<Self>,
    ) {
        let (folder, project_root) = from.read(ctx, |chat, _| {
            (chat.folder().to_path_buf(), chat.project_root())
        });
        for (agent, beginning) in chats {
            let address = Address {
                chat: None,
                agent,
                reading: None,
                seen: 0,
            };
            let new =
                self.open_new_chat_in(address, Some(folder.clone()), project_root.clone(), ctx);
            if let Some(new) = new {
                new.update(ctx, |chat, ctx| chat.begin(beginning, ctx));
            }
        }
        self.go_to_pane((ctx.view_id(), window, pane), ctx);
    }

    /// A prompt link was opened: its words wait in the box of a new chat, for
    /// the person to read and send.
    pub(super) fn open_prompt_link(&mut self, text: &str, ctx: &mut ViewContext<Self>) {
        let agent = super::action_projects::default_prompt_agent().command_key();
        let agent = match dragent_acp::agents::is_chat_agent(agent) {
            true => agent,
            false => dragent_acp::agents::AGENTS[0].id,
        };
        let address = Address {
            chat: None,
            agent: agent.to_string(),
            reading: None,
            seen: 0,
        };
        if let Some(chat) = self.open_new_chat(address, None, ctx) {
            chat.update(ctx, |chat, ctx| {
                chat.write(text, ctx);
                chat.say(
                    crate::i18n::translate(
                        "chat.prompt-link.opened",
                        "This message came with a link. Read it before you send it.",
                    ),
                    ctx,
                );
            });
        }
    }
}
