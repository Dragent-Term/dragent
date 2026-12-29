//! Telling the host what the person has seen, so every window and list knows.

use dragent_host::chat::ChatRequest;
use warpui::{View, ViewContext};

use super::state::Happened;
use super::view::{ChatTabEvent, ChatTabView};

/// The person is in this window now.
pub(crate) fn in_front<V: View>(ctx: &ViewContext<V>) -> bool {
    #[cfg(test)]
    if let Some(front) = testing::FRONT.get() {
        return front;
    }
    ctx.windows().app_is_active() && ctx.windows().active_window() == Some(ctx.window_id())
}

#[cfg(test)]
pub(crate) mod testing {
    thread_local! {
        /// Tests have no window the person could be in.
        pub(crate) static FRONT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }
}

impl ChatTabView {
    /// The window came forward with this chat in it.
    pub fn window_came_forward(&mut self, ctx: &mut ViewContext<Self>) {
        self.note_seen(ctx);
    }

    /// When the person has the end of a chat before them, and its agent is
    /// done: it is seen. Said once for each end.
    pub(super) fn note_seen(&mut self, ctx: &mut ViewContext<Self>) {
        let last = self.chat.conversation().last_seq();
        if !self.active()
            || last <= self.told_seen
            || !self.chat.loaded()
            || self.chat.working()
            || self.is_share_guest()
            || self.rows.reading().is_some()
            || !in_front(ctx)
        {
            return;
        }
        let Some(record) = self.chat.chat() else {
            return;
        };
        let (chat, known) = (record.id, record.more.seen_seq);
        self.told_seen = last;
        ctx.emit(ChatTabEvent::Happened(Happened::Seen));
        if known.is_some_and(|known| known >= last) {
            return;
        }
        let host = self.host.clone();
        crate::bg::detach(move || {
            // An older service doesn't know the request: nothing to bother
            // the person with.
            if let Err(error) = host.chat(ChatRequest::MarkSeen { chat, seq: last }) {
                log::debug!("[chat] couldn't note that chat {chat} was seen: {error}");
            }
        });
    }
}
