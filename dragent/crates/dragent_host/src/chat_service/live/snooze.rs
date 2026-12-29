//! Putting a chat away until later, and bringing it back when the time
//! comes. The service asks every chat on its rounds; a chat found snoozed
//! past its time at load is brought back then too.

use super::*;
use crate::chat::SNOOZED_BACK;

/// The furthest a chat can be put away: a little over a year of days.
const MAX_AHEAD_MS: i64 = 366 * 24 * 60 * 60 * 1000;

impl LiveChat {
    pub fn snooze(&self, until_ms: Option<i64>) -> Result<(), String> {
        let now = (self.clock)();
        if let Some(until) = until_ms {
            if until <= now {
                return Err("That time is already past.".into());
            }
            if until > now + MAX_AHEAD_MS {
                return Err("That's more than a year away.".into());
            }
        }
        let mut inner = self.lock();
        inner.saved.chat.more.snoozed_until_ms = until_ms;
        inner.changed();
        Ok(())
    }

    /// Bring the chat back when its snooze has run out. True when it did.
    pub fn wake_if_due(&self) -> bool {
        let now = (self.clock)();
        let mut inner = self.lock();
        if !inner
            .chat()
            .more
            .snoozed_until_ms
            .is_some_and(|until| until <= now)
        {
            return false;
        }
        inner.saved.chat.more.snoozed_until_ms = None;
        inner.back_from_done();
        let turn = inner.turn_to_log();
        inner.record(
            turn,
            vec![ChatEvent::Notice {
                text: SNOOZED_BACK.into(),
            }],
        );
        inner.changed();
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::chat::{Access, ChatAnswer, NewChat};
    use crate::chat_service::fake::FakeAgents;
    use crate::chat_service::store;

    fn test_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dc-snooze-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const T0: i64 = 1_700_000_000_000;

    /// A chat on a clock the test moves.
    fn chat_at(dir: &Path, now: Arc<Mutex<i64>>) -> Arc<LiveChat> {
        let mut chat = LiveChat::create(
            dir,
            NewChat {
                workspace: None,
                folder: dir.to_path_buf(),
                agent: "claude".into(),
                account: "system".into(),
                model: None,
                effort: None,
                access: Access::Ask,
                fast: false,
                ultracode: false,
                in_terminal: None,
                secrets_closed: false,
            },
            Arc::new(FakeAgents),
        )
        .unwrap();
        Arc::get_mut(&mut chat).unwrap().clock = Arc::new(move || *now.lock().unwrap());
        chat
    }

    fn notices(chat: &Arc<LiveChat>) -> Vec<String> {
        match chat.read(None, 100).unwrap() {
            ChatAnswer::Entries { entries, .. } => entries
                .iter()
                .filter_map(|entry| match &entry.event {
                    ChatEvent::Notice { text } => Some(text.clone()),
                    _ => None,
                })
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_snooze_must_be_ahead_and_within_a_year() {
        let dir = test_dir();
        let now = Arc::new(Mutex::new(T0));
        let chat = chat_at(&dir, now.clone());
        assert!(chat.snooze(Some(T0 - 1)).is_err(), "the past is refused");
        assert!(chat.snooze(Some(T0)).is_err(), "now is already past");
        assert!(
            chat.snooze(Some(T0 + MAX_AHEAD_MS + 1)).is_err(),
            "over a year is refused"
        );
        chat.snooze(Some(T0 + MAX_AHEAD_MS)).unwrap();
        assert_eq!(chat.chat().more.snoozed_until_ms, Some(T0 + MAX_AHEAD_MS));
        chat.snooze(Some(T0 + 60_000)).unwrap();
        chat.snooze(None).unwrap();
        assert_eq!(
            chat.chat().more.snoozed_until_ms,
            None,
            "None brings it back"
        );
    }

    #[test]
    fn the_chat_wakes_at_its_time_and_says_so() {
        let dir = test_dir();
        let now = Arc::new(Mutex::new(T0));
        let chat = chat_at(&dir, now.clone());
        chat.snooze(Some(T0 + 500)).unwrap();
        chat.set_done(true).unwrap();
        assert!(!chat.wake_if_due());
        assert_eq!(chat.chat().more.snoozed_until_ms, Some(T0 + 500));
        *now.lock().unwrap() = T0 + 500;
        assert!(chat.wake_if_due());
        assert_eq!(chat.chat().more.snoozed_until_ms, None);
        assert_eq!(chat.chat().more.done_at_ms, None, "back from Done too");
        assert!(!chat.wake_if_due(), "once only");
        assert_eq!(notices(&chat), vec![SNOOZED_BACK.to_string()]);
    }

    #[test]
    fn a_snooze_that_ran_out_while_down_ends_at_load() {
        let dir = test_dir();
        let now = Arc::new(Mutex::new(now_ms()));
        let chat = chat_at(&dir, now);
        let until = now_ms() + 60_000;
        chat.snooze(Some(until)).unwrap();
        chat.set_done(true).unwrap();
        let folder = dir.join(chat.chat().id.to_string());
        drop(chat);
        let mut saved = store::read_saved(&folder).unwrap();
        saved.chat.more.snoozed_until_ms = Some(now_ms() - 1000);
        store::write_saved(&folder, &saved).unwrap();
        let loaded = LiveChat::load(folder, Arc::new(FakeAgents)).unwrap();
        assert_eq!(loaded.chat().more.snoozed_until_ms, None);
        assert_eq!(loaded.chat().more.done_at_ms, None);
        assert_eq!(notices(&loaded), vec![SNOOZED_BACK.to_string()]);
    }
}
