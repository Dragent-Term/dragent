//! What the rows of the conversation ask of the tab.

use dragent_host::chat::{ChatRequest, UndoFrom};
use uuid::Uuid;
use warpui::{UpdateView, ViewContext};

use super::menu::MenuOn;
use super::view::{ChatTabEvent, ChatTabView};
use crate::chat::actions::ChatAction;

impl ChatTabView {
    /// The replies show which answers are in the message box.
    pub(super) fn note_answers(&mut self, ctx: &mut ViewContext<Self>) {
        let picked = self.message_box.as_ref(ctx).picked_answers();
        if picked != self.answers {
            self.answers = picked;
            self.pages.show_picked(&self.answers);
            self.rows.redraw();
            ctx.notify();
        }
    }

    pub(super) fn row_action(&mut self, action: ChatAction, ctx: &mut ViewContext<Self>) {
        match action {
            ChatAction::Toggle(key) => {
                self.rows.stay(&key);
                self.chat.toggle(key.clone());
                // The question about going back looks the files up when it opens.
                if let Some(id) = key
                    .strip_prefix("go-back:")
                    .filter(|_| self.chat.is_open(&key))
                {
                    if let Ok(id) = Uuid::parse_str(id) {
                        let from = UndoFrom::Message { id };
                        self.chat.look_again(&from);
                        self.ask_undoable(from);
                    }
                }
                if let Some(job) = key.strip_prefix("job-output:") {
                    self.follow_output(job.to_string(), ctx);
                }
                self.rows.sync(&self.chat, &self.tell);
                ctx.notify();
            }
            ChatAction::Copy { key, text } => self.copy(key, text, ctx),
            #[cfg(not(target_family = "wasm"))]
            ChatAction::ReadAloud { key, text } => self.read_aloud(&key, &text, ctx),
            #[cfg(target_family = "wasm")]
            ChatAction::ReadAloud { .. } => {}
            ChatAction::FileMenu { path, at } => self.open_menu(MenuOn::File(path), at, ctx),
            ChatAction::ReplyMenu { id, at } => self.open_menu(MenuOn::Reply(id), at, ctx),
            ChatAction::PickAnswer(pick) => {
                self.message_box.update(ctx, |message_box, ctx| message_box.pick_answer(&pick, ctx));
                self.note_answers(ctx);
            }
            ChatAction::SendAnswers => {
                self.message_box.update(ctx, |message_box, ctx| message_box.send(false, ctx))
            }
            ChatAction::RunCommand(command) => {
                let title = command.lines().next().unwrap_or_default();
                ctx.emit(ChatTabEvent::RunInTerminal {
                    title: title.chars().take(40).collect(),
                    command,
                });
            }
            ChatAction::Answer { question, choice } => self.answer(&question, &choice, ctx),
            ChatAction::Retry { id } => {
                let orders = self.chat.retry(&id);
                self.carry_out(orders);
                self.settle(ctx);
            }
            ChatAction::Continue => self.ask(self.chat.id(), |chat| ChatRequest::Continue { chat }),
            ChatAction::GoOnAt(at_ms) => {
                self.ask(self.chat.id(), |chat| ChatRequest::GoOnAt { chat, at_ms })
            }
            ChatAction::HandOver(to) => self.hand_over_now(to, ctx),
            ChatAction::GoBack { id } => self.go_back(&id, ctx),
            ChatAction::GoBackUndo { id } => self.go_back_undo(&id, ctx),
            ChatAction::SayAfresh { id } => self.say_afresh(&id, ctx),
            // Asked once, when the pointer comes into the card.
            ChatAction::UndoAsk { turn } => self.ask_undoable(UndoFrom::Turn { turn }),
            ChatAction::Undo { turn } => {
                self.chat.toggle(format!("undo:confirm:{turn}"));
                if let Some(chat) = self.chat.id() {
                    self.link.ask(ChatRequest::Undo {
                        chat,
                        from: UndoFrom::Turn { turn },
                    });
                }
                ctx.notify();
            }
            ChatAction::Branch { turn } => self.branch(turn),
            ChatAction::AskAside { quote } => self.ask_aside(quote, ctx),
            ChatAction::OpenFile(path) => self.open_file(path, ctx),
            ChatAction::OpenFileAt { path, line } => self.open_file_at(path, line, ctx),
            ChatAction::OpenLink(url) => ctx.emit(ChatTabEvent::OpenLink(url)),
            ChatAction::OpenDiff { path } => ctx.emit(ChatTabEvent::OpenDiff { path }),
            action @ (ChatAction::CommentFrom { .. }
            | ChatAction::CommentTo { .. }
            | ChatAction::CommentWrite
            | ChatAction::CommentCancel
            | ChatAction::CommentAdd(_)) => self.comment_action(action, ctx),
            other => self.answer_action(other, ctx),
        }
    }
}
