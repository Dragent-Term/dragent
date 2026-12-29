//! What the agent is doing right now, kept in the chat's record for lists.

use super::*;

/// What only an agent that runs knows, from before the service stopped.
pub(super) fn forget_agent(chat: &mut Chat) {
    chat.sign_ins.clear();
    chat.more.commands.clear();
    chat.more.now = Default::default();
}

impl Inner {
    /// What happened in the chat, before it is saved.
    pub(super) fn heard(&mut self, events: &[ChatEvent]) {
        self.goal_heard(events);
        let chat = &mut self.saved.chat;
        for event in events {
            // Told with the entries: whoever follows the chat works it out.
            chat.more.now.heard(event, &chat.folder);
        }
    }
}
