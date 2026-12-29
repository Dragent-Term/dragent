//! What the person has open goes with their messages. The log keeps a message
//! as they wrote it.

use super::*;

impl LiveChat {
    /// `text`, for the agent of `turn`: with what is open in the editor, when
    /// that changed since it was last told.
    pub(super) fn with_open(&self, turn: u64, text: &str) -> String {
        let folder = {
            let inner = self.lock();
            let theirs = inner.turn.as_ref().is_some_and(|now| now.number == turn && now.message.is_some());
            // A command's words are its own.
            if !theirs || text.starts_with('/') {
                return text.to_string();
            }
            inner.chat().folder.clone()
        };
        let places = crate::open_now::all();
        let mut inner = self.lock();
        match inner.agent.as_mut().and_then(|agent| agent.told.news_of(&places, &folder)) {
            Some(news) => format!("{text}\n\n{news}"),
            None => text.to_string(),
        }
    }
}
