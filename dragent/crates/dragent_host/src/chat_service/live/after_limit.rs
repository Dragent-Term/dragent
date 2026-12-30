//! Going on by itself once a usage limit has reset, when the person asked for
//! that. The service looks on its rounds, like for snoozed chats, so a
//! computer that slept through the time goes on when it wakes. Any turn that
//! starts first takes the wish back.

use super::*;

/// How long after the reset it starts: the agents' clocks aren't ours.
const GRACE_MS: i64 = 60_000;
/// Limits reset within weeks; a time beyond that is a mistake.
const MAX_AHEAD_MS: i64 = 35 * 24 * 60 * 60 * 1000;

impl LiveChat {
    /// Go on at `at_ms`; `None` takes it back.
    pub fn go_on_at(&self, at_ms: Option<i64>) -> Result<(), String> {
        self.settle();
        let mut inner = self.lock();
        if let Some(at) = at_ms {
            if inner.turn.is_some() || inner.worker {
                return Err("The agent is already working.".into());
            }
            if at > (self.clock)() + MAX_AHEAD_MS {
                return Err("That's too far away.".into());
            }
        }
        inner.saved.chat.more.goes_on_at_ms = at_ms;
        inner.changed();
        Ok(())
    }

    /// Go on when the time has come. True when it did.
    pub fn go_on_if_due(self: &Arc<Self>) -> bool {
        let now = (self.clock)();
        let mut inner = self.lock();
        let at = inner.chat().more.goes_on_at_ms;
        if !at.is_some_and(|at| at + GRACE_MS <= now) {
            return false;
        }
        inner.saved.chat.more.goes_on_at_ms = None;
        // A goal waits for the reset itself.
        if inner.turn.is_some() || inner.worker || inner.goal_active() {
            inner.changed();
            return false;
        }
        inner.back_from_done();
        inner.saved.chat.paused = None;
        inner.continue_asked = true;
        inner.changed();
        self.go_on(&mut inner);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::chat::{Access, NewChat};
    use crate::chat_service::fake::FakeAgents;

    const T0: i64 = 1_700_000_000_000;

    fn chat_at(now: Arc<Mutex<i64>>) -> Arc<LiveChat> {
        let dir = std::env::temp_dir().join(format!("dc-limit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let new = NewChat {
            workspace: None,
            folder: dir.clone(),
            agent: "claude".into(),
            account: "system".into(),
            model: None,
            effort: None,
            access: Access::Ask,
            fast: false,
            ultracode: false,
            in_terminal: None,
            secrets_closed: false,
        };
        let mut chat = LiveChat::create(&dir, new, Arc::new(FakeAgents)).unwrap();
        Arc::get_mut(&mut chat).unwrap().clock = Arc::new(move || *now.lock().unwrap());
        chat
    }

    #[test]
    fn it_goes_on_once_a_little_after_the_reset() {
        let now = Arc::new(Mutex::new(T0));
        let chat = chat_at(now.clone());
        assert!(chat.go_on_at(Some(T0 + MAX_AHEAD_MS + 1)).is_err());
        chat.go_on_at(Some(T0 + 1_000)).unwrap();
        *now.lock().unwrap() = T0 + 1_000;
        assert!(!chat.go_on_if_due(), "the agent's clock may be behind");
        *now.lock().unwrap() = T0 + 1_000 + GRACE_MS;
        assert!(chat.go_on_if_due());
        assert_eq!(chat.chat().more.goes_on_at_ms, None);
        assert!(!chat.go_on_if_due(), "once only");
    }

    #[test]
    fn the_wish_can_be_taken_back() {
        let now = Arc::new(Mutex::new(T0));
        let chat = chat_at(now.clone());
        chat.go_on_at(Some(T0 + 1_000)).unwrap();
        chat.go_on_at(None).unwrap();
        *now.lock().unwrap() = T0 + 10 * GRACE_MS;
        assert!(!chat.go_on_if_due());
    }

    #[test]
    fn a_chat_saved_before_this_was_there_reads_the_same() {
        let more: crate::chat::More = serde_json::from_str("{}").unwrap();
        assert_eq!(more.goes_on_at_ms, None);
        assert!(!serde_json::to_string(&more).unwrap().contains("goes_on"));
    }
}
