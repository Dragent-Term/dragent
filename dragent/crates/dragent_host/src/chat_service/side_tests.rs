//! Side chats: a question asked beside a conversation.

use super::*;
use crate::chat::{Access, ChatState};

fn side(rig: &Rig, chat: Uuid) -> Chat {
    match rig.ask(ChatRequest::Side { chat }) {
        Ok(ChatAnswer::Chat(side)) => side,
        other => panic!("{other:?}"),
    }
}

fn say(rig: &Rig, chat: Uuid, text: &str, ends: usize) -> Uuid {
    let id = rig.send(chat, text);
    rig.wait_ends(chat, ends);
    rig.wait_state(chat, ChatState::Idle);
    id
}

fn saved(rig: &Rig, chat: Uuid) -> crate::chat_service::store::Saved {
    crate::chat_service::store::read_saved(&rig.folder(chat)).unwrap()
}

fn last_send(rig: &Rig) -> String {
    rig.agent_heard("send").pop().unwrap()
}

#[test]
fn a_side_chat_knows_the_conversation_and_leaves_it_alone() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let session = rig.chat(chat).session.expect("a session");
    let before = rig.entries(chat);

    let made = side(&rig, chat);
    assert_eq!(made.more.side_of, Some(chat));
    assert_eq!(made.access, Access::Plan);
    assert_eq!(
        (made.agent.as_str(), made.account.as_str()),
        ("claude", "system")
    );
    assert_eq!(made.folder, rig.work());
    assert_eq!((made.session, made.state), (None, ChatState::Idle));
    assert!(rig.entries(made.id).is_empty(), "a log of its own, empty");
    // It is on record, and lists say what it is.
    assert_eq!(rig.chat(made.id).more.side_of, Some(chat));

    rig.send(made.id, "what did we do?");
    rig.wait_ends(made.id, 1);
    rig.wait_state(made.id, ChatState::Idle);

    assert_eq!(
        rig.agent_heard("fork"),
        vec![format!("fork {session} end-1")]
    );
    let send = last_send(&rig);
    assert!(send.ends_with("what did we do?"), "{send}");
    assert!(send.contains("question asked on the side"), "{send}");
    // The opening is the agent's alone, never the person's words.
    assert_eq!(yours(&rig.entries(made.id)), vec!["what did we do?"]);
    // Nothing happened in the main chat.
    assert_eq!(rig.entries(chat), before);
}

#[test]
fn a_side_chat_asked_while_the_agent_works_knows_the_turn_so_far() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let session = rig.chat(chat).session.expect("a session");
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    let before = rig.entries(chat);

    let made = side(&rig, chat);
    rig.send(made.id, "and this?");
    rig.wait_ends(made.id, 1);
    rig.wait_state(made.id, ChatState::Idle);

    // It knows up to the turn before, then what the running one did.
    assert_eq!(
        rig.agent_heard("fork"),
        vec![format!("fork {session} end-1")]
    );
    let send = last_send(&rig);
    assert!(send.contains("wait go"), "{send}");
    assert!(send.contains("and this?"), "{send}");
    assert_eq!(rig.entries(chat), before, "the running turn is untouched");

    rig.touch("go");
    rig.wait_ends(chat, 2);
}

#[test]
fn an_agent_that_cannot_copy_is_told_the_conversation_as_text() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    rig.touch("no-fork");
    let made = side(&rig, chat);
    rig.send(made.id, "and this?");
    rig.wait_ends(made.id, 1);
    rig.wait_state(made.id, ChatState::Idle);

    // It opened a session of its own, and was told what came before.
    assert_eq!(
        rig.agent_heard("open"),
        vec!["open new".to_string(), "open new".to_string()]
    );
    let send = last_send(&rig);
    assert!(send.contains("User: one"), "{send}");
    assert!(send.contains("Assistant: one"), "{send}");
    assert!(send.contains("and this?"), "{send}");
    assert_eq!(yours(&rig.entries(made.id)), vec!["and this?"]);
    // Nothing is left to be sent again once the agent had it.
    assert_eq!(saved(&rig, made.id).opening, None);
}

#[test]
fn after_a_hand_over_a_side_chat_never_uses_the_old_agents_session() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let to = crate::chat::Successor {
        agent: "codex".into(),
        account: "system".into(),
        model: None,
        effort: None,
    };
    rig.done(ChatRequest::HandOver { chat, to });
    let made = side(&rig, chat);
    assert_eq!(made.agent, "codex");
    say(&rig, made.id, "what did we do?", 1);
    assert!(rig.agent_heard("fork").is_empty());
    let send = last_send(&rig);
    assert!(send.contains("User: one") && send.contains("on the side"), "{send}");
}

#[test]
fn a_side_chat_is_kept_or_goes_with_its_main_chat() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);

    // Kept: a chat of its own.
    let kept = side(&rig, chat);
    rig.done(ChatRequest::KeepSide { chat: kept.id });
    assert_eq!(rig.chat(kept.id).more.side_of, None);
    rig.done(ChatRequest::Delete { chat });
    assert!(rig.folder(kept.id).exists());
    assert_eq!(
        rig.ask(ChatRequest::Stop { chat: kept.id }),
        Ok(ChatAnswer::Done)
    );

    // Not kept: deleted with the chat it was asked beside.
    let again = rig.new_chat();
    let unkept = side(&rig, again);
    rig.done(ChatRequest::Delete { chat: again });
    assert!(!rig.folder(unkept.id).exists());
    assert_eq!(
        rig.ask(ChatRequest::Stop { chat: unkept.id }),
        Err(CHAT_GONE.to_string())
    );
}

#[test]
fn a_chat_in_a_terminal_stays_out_of_lists_until_it_is_kept() {
    let rig = Rig::new();
    let pane = Uuid::from_u128(5);
    let new = crate::chat::NewChat {
        workspace: None,
        folder: rig.work(),
        agent: "claude".into(),
        account: "system".into(),
        model: None,
        effort: None,
        access: crate::chat::Access::Ask,
        fast: false,
        ultracode: false,
        in_terminal: Some(pane),
        secrets_closed: false,
    };
    let Ok(ChatAnswer::Chat(chat)) = rig.ask(ChatRequest::Create(new)) else {
        panic!("it wasn't made");
    };
    say(&rig, chat.id, "one", 1);
    let more = saved(&rig, chat.id).chat.more;
    assert_eq!(more.in_terminal, Some(pane), "it is known by its tab after a restart");
    assert!(!more.listed());
    rig.done(ChatRequest::KeepSide { chat: chat.id });
    assert!(rig.chat(chat.id).more.listed());
}
