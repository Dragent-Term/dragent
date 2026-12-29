//! What the person has looked at, and what they moved to Done. Neither is use
//! of the chat: its place in a list by time stays.

use super::*;

impl LiveChat {
    /// The person has seen the log up to `seq`.
    pub fn mark_seen(&self, seq: u64) -> Result<(), String> {
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        let seq = seq.min(inner.log()?.last_seq());
        if seq > inner.chat().more.seen_seq.unwrap_or(0) {
            inner.saved.chat.more.seen_seq = Some(seq);
            inner.noted();
        }
        Ok(())
    }

    /// Move the chat to Done, or back.
    pub fn set_done(&self, done: bool) -> Result<(), String> {
        let now = (self.clock)();
        let mut inner = self.lock();
        if inner.deleted {
            return Err(CHAT_GONE.into());
        }
        let more = &mut inner.saved.chat.more;
        if done && more.done_at_ms.is_some() {
            return Ok(());
        }
        more.done_at_ms = done.then_some(now);
        // Also for one that is in Done by its age alone.
        more.kept_at_ms = (!done).then_some(now);
        inner.noted();
        Ok(())
    }
}

impl Inner {
    /// Save and tell the record without counting it as use of the chat.
    fn noted(&mut self) {
        self.save();
        let chat = self.chat().clone();
        self.tell(ChatNews::Chat(chat), 0);
    }

    /// A turn ended with the newest entry. Without `news` the person ended it
    /// themselves, so they know: it counts as seen.
    pub(super) fn ended(&mut self, news: bool, badly: bool) {
        let Ok(newest) = self.log().map(|log| log.last_seq()) else {
            return;
        };
        let more = &mut self.saved.chat.more;
        more.ended_seq = Some(newest);
        more.ended_badly = badly;
        if !news {
            more.seen_seq = Some(newest);
        }
    }

    /// There is something new in it. True when it was in Done; the caller
    /// saves.
    pub(super) fn back_from_done(&mut self) -> bool {
        self.saved.chat.more.done_at_ms.take().is_some()
    }
}
