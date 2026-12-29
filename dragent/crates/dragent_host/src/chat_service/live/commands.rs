//! The `/` commands and skills the running agent offers. They are not part
//! of the saved record's story: subscribers are told, and the chat keeps
//! its place in lists, as with sign-ins.

use super::*;
use crate::chat::AgentCommand;

impl Inner {
    pub(super) fn offered_commands(&mut self, offered: Vec<dragent_acp::AgentCommand>) {
        let commands: Vec<AgentCommand> = offered
            .into_iter()
            .map(|command| AgentCommand {
                name: command.name,
                about: command.about,
                hint: command.hint,
                skill: command.skill,
            })
            .collect();
        if self.saved.chat.more.commands != commands && !self.deleted {
            self.saved.chat.more.commands = commands;
            self.quiet_since = Instant::now();
            let chat = self.chat().clone();
            self.tell(ChatNews::Chat(chat), 0);
        }
    }
}
