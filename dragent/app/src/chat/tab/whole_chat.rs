//! The whole conversation as Markdown, copied or saved. Only its end may be
//! loaded: what came before is read first.

use warpui::ViewContext;
use warpui_core::clipboard::ClipboardContent;

use super::acts::Act;
use super::view::ChatTabView;
use crate::chat::words;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    Copy,
    Save,
}

impl ChatTabView {
    pub(super) fn whole_chat(&mut self, what: Whole, ctx: &mut ViewContext<Self>) {
        self.whole = Some(what);
        if self.chat.has_earlier() && self.chat.trouble().is_none() {
            let loading =
                crate::i18n::translate("chat.earlier.loading", "Loading earlier messages…");
            self.say(loading, ctx);
        }
        self.whole_chat_read(ctx);
    }

    /// More of the conversation arrived, or couldn't be read.
    pub(super) fn whole_chat_read(&mut self, ctx: &mut ViewContext<Self>) {
        let Some(what) = self.whole else { return };
        if self.chat.has_earlier() {
            if self.chat.trouble().is_some() {
                // What went wrong is said by itself. Half of it is not handed out.
                self.whole = None;
                self.notice = None;
                return;
            }
            return self.tell.act(Act::Earlier);
        }
        self.whole = None;
        self.notice = None;
        match what {
            Whole::Save => self.export(ctx),
            Whole::Copy => {
                let (rows, agent) = (self.chat.conversation().rows(), self.chat.agent_name());
                let title = self
                    .chat
                    .chat()
                    .map(|chat| chat.title.trim())
                    .unwrap_or_default();
                let text = match title {
                    "" => words::of(rows, &agent),
                    title => words::whole(title, rows, &agent),
                };
                ctx.clipboard().write(ClipboardContent::plain_text(text));
                self.show_toast(ctx);
            }
        }
    }
}
