//! A side chat: a question asked beside a conversation, which stays as it is.
//!
//! It is a chat of its own, with an empty log, that starts its agent in a copy
//! of the conversation it was asked beside. An agent that can't be given a
//! copy is told the conversation as text before its first question.

use super::retell::{has_conversation, told, OPENING_LIMIT};
use super::*;

/// How much of the running turn is written out.
const RUNNING_LIMIT: usize = 8_000;

const ASIDE: &str = "This is a question asked on the side of our conversation. Answer it, \
                     don't go on with the main task, and change nothing.";
const EARLIER: &str = "Here is our conversation so far:";
const RUNNING: &str = "The turn that was running when this question began had done this so far:";
const AGAIN: &str = "You worked on this conversation before, but it couldn't be reopened. Here is \
                     what was said and done so far. Go on from there, and check the files yourself \
                     instead of trusting old contents.";

impl Inner {
    /// The agent's own copy of the conversation is gone or can't be had: have
    /// it told in words before the message of turn `turn`. False when there
    /// is nothing to tell.
    pub(super) fn tell_instead(&mut self, turn: u64) -> bool {
        let main = self.saved.chat.more.side_of;
        let log = match (main, self.folder.parent()) {
            (Some(main), Some(chats)) => EventLog::open(&chats.join(main.to_string()))
                .map(|log| (log.path().to_path_buf(), log.all()))
                .map_err(|error| error.to_string()),
            _ => self.log().map(|log| (log.path().to_path_buf(), log.all())),
        };
        let mut entries = log.and_then(|(path, places)| read(&path, &places)).unwrap_or_default();
        if main.is_none() {
            entries.retain(|entry| entry.turn < turn);
        }
        if !has_conversation(&entries) {
            return false;
        }
        self.saved.opening = Some(match main {
            Some(_) => format!("{}\n\n{ASIDE}", told(&entries, OPENING_LIMIT, EARLIER)),
            None => told(&entries, OPENING_LIMIT, AGAIN),
        });
        self.save();
        true
    }
}

impl LiveChat {
    /// A side chat that knows this one's conversation so far.
    pub fn side(&self, chats: &Path) -> Result<Arc<LiveChat>, String> {
        let (saved, running) = {
            let inner = self.lock();
            (
                inner.saved.clone(),
                inner.turn.as_ref().map(|turn| turn.number),
            )
        };
        // The newest stand is the end of the turn before a running one. One of
        // an agent that handed the chat over is of no use to this one.
        let point = saved
            .stands
            .last()
            .filter(|stand| stand.agent.is_empty() || stand.agent == saved.chat.agent)
            .filter(|_| saved.opening.is_none() && new_session::has_begun(&saved))
            .and_then(|stand| stand.point.clone());
        let mut opening = String::new();
        if point.is_none() || running.is_some() {
            let mut entries = self.whole_log()?;
            let (heading, limit) = match (&point, running) {
                (Some(_), Some(turn)) => {
                    entries.retain(|entry| entry.turn == turn);
                    (RUNNING, RUNNING_LIMIT)
                }
                _ => (EARLIER, OPENING_LIMIT),
            };
            if has_conversation(&entries) {
                opening = told(&entries, limit, heading) + "\n\n";
            }
        }
        opening.push_str(ASIDE);
        let now = now_ms();
        let mut more = saved.chat.more.for_a_copy();
        more.side_of = Some(saved.chat.id);
        let chat = Chat {
            id: Uuid::new_v4(),
            workspace: saved.chat.workspace,
            folder: saved.chat.folder.clone(),
            agent: saved.chat.agent.clone(),
            account: saved.chat.account.clone(),
            session: None,
            title: String::new(),
            model: saved.chat.model.clone(),
            effort: saved.chat.effort.clone(),
            access: Access::Plan,
            created_at_ms: now,
            updated_at_ms: now,
            state: ChatState::Idle,
            waiting: Vec::new(),
            paused: None,
            sign_ins: Vec::new(),
            more,
        };
        let side = Saved {
            chat,
            undelivered: None,
            cut_off: false,
            stands: Vec::new(),
            start_from: point,
            opening: Some(opening),
            left: Vec::new(),
            from_terminal: saved.from_terminal,
        };
        let folder = chats.join(side.chat.id.to_string());
        store::private_dir(&folder)
            .and_then(|()| store::write_saved(&folder, &side))
            .map_err(|e| format!("Couldn't save the side chat: {e}"))?;
        Ok(Arc::new(LiveChat {
            starter: self.starter.clone(),
            inner: Mutex::new(Inner::new(folder, side)),
            clock: system_clock(),
        }))
    }

    /// Make this side chat, or a terminal's, a chat of its own.
    pub fn keep_side(&self) -> Result<(), String> {
        let mut inner = self.lock();
        let more = &mut inner.saved.chat.more;
        if more.side_of.take().is_none() && more.in_terminal.take().is_none() {
            return Ok(());
        }
        inner.changed();
        Ok(())
    }
}
