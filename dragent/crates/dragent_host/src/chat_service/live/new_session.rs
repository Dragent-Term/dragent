//! A fresh agent session in the same chat: what was said stays to be read, and
//! the agent remembers none of it.

use super::*;

const BUSY: &str = "Stop the agent first, then start a new session.";

/// The agent has a conversation to go on in.
pub(super) fn has_begun(saved: &Saved) -> bool {
    saved.chat.session.is_some() || saved.start_from.is_some()
}

/// The agent was started afresh between the message `to` and the turn before
/// it, so that message was the first thing it heard.
pub(super) fn began_before(entries: &[Entry], to: Uuid) -> bool {
    let kept = retell::still_there(entries);
    let at = kept
        .iter()
        .position(|entry| matches!(&entry.event, ChatEvent::You { id, .. } if *id == to));
    let Some(at) = at else { return false };
    let mut before = kept[..at].iter().rev().map(|entry| &entry.event);
    before.find_map(|event| match event {
        ChatEvent::NewSession => Some(true),
        ChatEvent::TurnStarted | ChatEvent::You { .. } => Some(false),
        _ => None,
    }) == Some(true)
}

impl LiveChat {
    pub fn new_session(&self) -> Result<(), String> {
        self.settle();
        let agents = {
            let mut inner = self.lock();
            if inner.deleted {
                return Err(CHAT_GONE.into());
            }
            if inner.turn.is_some()
                || inner.worker
                || inner.has_next()
                || !inner.questions.is_empty()
            {
                return Err(BUSY.into());
            }
            // Said twice in a row it is still one new session.
            if !has_begun(&inner.saved) && inner.saved.opening.is_none() && inner.agent.is_none() {
                return Ok(());
            }
            let agents = inner.take_agent();
            inner.goal_pause_with("You started a new session.", None);
            let turn = inner.turn_to_log();
            if !inner.record(turn, vec![ChatEvent::NewSession]) {
                return Err("The chat couldn't be saved.".into());
            }
            inner.point = None;
            inner.saved.chat.session = None;
            inner.saved.start_from = None;
            inner.saved.opening = None;
            // An agent that comes back begins here too.
            inner.saved.left.clear();
            inner.saved.undelivered = None;
            inner.saved.cut_off = false;
            if matches!(inner.chat().state, ChatState::Interrupted) {
                inner.saved.chat.state = ChatState::Idle;
            }
            inner.changed();
            agents
        };
        stop_all(agents);
        Ok(())
    }
}
