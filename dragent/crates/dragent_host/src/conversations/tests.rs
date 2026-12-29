use super::*;
use crate::chat::{Access, More};

const DAY: i64 = 24 * 60 * 60 * 1000;
const NOW: i64 = 1_000 * DAY;

fn chat(id: u128, updated_at_ms: i64) -> Chat {
    Chat {
        id: Uuid::from_u128(id),
        workspace: None,
        folder: "/w".into(),
        agent: "claude".into(),
        account: "system".into(),
        session: Some(format!("session-{id}")),
        title: format!("chat {id}"),
        model: None,
        effort: None,
        access: Access::Ask,
        created_at_ms: 0,
        updated_at_ms,
        state: ChatState::Idle,
        waiting: Vec::new(),
        paused: None,
        sign_ins: Vec::new(),
        more: More::default(),
    }
}

fn terminal(id: u128, agent: &str, session: &str, updated_at_ms: i64) -> Conversation {
    Conversation {
        key: ConversationKey::Terminal(Uuid::from_u128(id)),
        agent: agent.into(),
        account: "system".into(),
        session: Some(session.into()),
        title: String::new(),
        folder: "/w".into(),
        updated_at_ms,
        mark: Mark::Quiet,
        done: false,
        snoozed_until_ms: None,
        now: Default::default(),
    }
}

fn keys(rows: &[Conversation]) -> Vec<u128> {
    let id = |row: &Conversation| match row.key {
        ConversationKey::Chat(id) | ConversationKey::Terminal(id) => id.as_u128(),
    };
    rows.iter().map(id).collect()
}

#[test]
fn a_conversation_has_one_row_and_the_newest_is_first() {
    let chats = [chat(1, NOW - 30), chat(2, NOW - 10)];
    let terminals = vec![
        // Chat 1's own session, used later than the chat.
        terminal(11, "claude", "session-1", NOW),
        // Another agent's session that happens to be named the same.
        terminal(12, "codex", "session-1", NOW - 20),
        terminal(13, "codex", "resumed", NOW - 50),
        terminal(14, "codex", "resumed", NOW - 5),
        terminal(15, "codex", "resumed", NOW - 40),
    ];
    let rows = merged(&chats, terminals, NOW);
    assert_eq!(keys(&rows), [14, 2, 12, 1]);
    assert_eq!(rows[3].key, ConversationKey::Chat(Uuid::from_u128(1)));
}

#[test]
fn side_chats_and_chats_without_a_message_stay_out_with_their_sessions() {
    let (mut side, mut empty) = (chat(1, NOW), chat(2, NOW));
    side.more.side_of = Some(Uuid::from_u128(9));
    empty.title = " ".into();
    let terminals = vec![terminal(11, "claude", "session-1", NOW)];
    assert!(merged(&[side, empty], terminals, NOW).is_empty());
}

#[test]
fn a_chats_mark_says_what_it_needs() {
    let mark = |state: ChatState, ended: Option<u64>, badly: bool, seen: Option<u64>| {
        let mut chat = chat(1, NOW);
        chat.state = state;
        chat.more.ended_seq = ended;
        chat.more.ended_badly = badly;
        chat.more.seen_seq = seen;
        merged(&[chat], Vec::new(), NOW)[0].mark
    };
    assert_eq!(mark(ChatState::Starting, None, false, None), Mark::Working);
    assert_eq!(mark(ChatState::Working, Some(3), true, None), Mark::Working);
    assert_eq!(mark(ChatState::NeedsYou, None, false, None), Mark::NeedsYou);
    assert_eq!(
        mark(ChatState::NeedsSignIn, Some(3), true, None),
        Mark::NeedsYou
    );
    assert_eq!(mark(ChatState::Idle, Some(3), false, None), Mark::Unread);
    assert_eq!(mark(ChatState::Idle, Some(3), false, Some(2)), Mark::Unread);
    assert_eq!(
        mark(ChatState::Interrupted, Some(3), true, Some(2)),
        Mark::Failed
    );
    assert_eq!(mark(ChatState::Idle, Some(3), true, Some(3)), Mark::Quiet);
    assert_eq!(
        mark(ChatState::Idle, None, false, None),
        Mark::Quiet,
        "an old one"
    );
}

#[test]
fn a_chat_is_done_when_put_away_or_after_a_week_unless_something_is_left() {
    let done = |updated_at_ms: i64, change: &dyn Fn(&mut Chat)| {
        let mut chat = chat(1, updated_at_ms);
        change(&mut chat);
        merged(&[chat], Vec::new(), NOW)[0].done
    };
    let (new, old) = (NOW - 7 * DAY + 1, NOW - 7 * DAY);
    assert!(!done(new, &|_| {}));
    assert!(done(old, &|_| {}));
    assert!(done(new, &|chat| chat.more.done_at_ms = Some(NOW)));
    assert!(!done(old, &|chat| chat.state = ChatState::Working));
    assert!(!done(old, &|chat| chat.state = ChatState::NeedsYou));
    assert!(!done(old, &|chat| chat.more.ended_seq = Some(1)), "unread");
    assert!(!done(old, &|chat| chat.more.snoozed_until_ms = Some(NOW + 1)));
    assert!(
        !done(old, &|chat| chat.more.kept_at_ms = Some(NOW - DAY)),
        "just taken out"
    );
    assert!(done(old, &|chat| chat.more.kept_at_ms = Some(old)));
}
