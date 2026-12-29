//! A fresh agent session in the same chat, through the fake agent.

use super::*;
use crate::chat::{ChatEvent, ChatState};

fn say(rig: &Rig, chat: Uuid, text: &str, ends: usize) -> Uuid {
    let id = rig.send(chat, text);
    rig.wait_ends(chat, ends);
    rig.wait_state(chat, ChatState::Idle);
    id
}

#[test]
fn the_agent_begins_afresh_and_the_messages_stay() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let before = rig.chat(chat).session.expect("a session");
    rig.done(ChatRequest::NewSession { chat });
    // Asked twice, it is one new session.
    rig.done(ChatRequest::NewSession { chat });
    assert_eq!(rig.chat(chat).session, None);
    assert!(
        rig.ask(ChatRequest::Compact { chat }).is_err(),
        "nothing to sum up"
    );

    let second = say(&rig, chat, "two", 2);
    let after = rig.chat(chat).session.expect("a session");
    assert_ne!(after, before);
    let entries = rig.entries(chat);
    assert_eq!(yours(&entries), vec!["one", "two"]);
    let lines = entries
        .iter()
        .filter(|entry| entry.event == ChatEvent::NewSession);
    assert_eq!(lines.count(), 1);
    assert_eq!(
        rig.agent_heard("send").last().unwrap(),
        "send 2 two",
        "told nothing of before"
    );

    // Back to its first message is not back into the session before.
    rig.done(ChatRequest::GoBack { chat, to: second });
    say(&rig, chat, "two again", 3);
    assert!(rig.agent_heard("fork").is_empty());
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 3 two again");
}

#[test]
fn going_back_past_the_line_goes_on_in_the_session_before() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let session = rig.chat(chat).session.expect("a session");
    let second = say(&rig, chat, "two", 2);
    rig.done(ChatRequest::NewSession { chat });
    say(&rig, chat, "three", 3);
    rig.done(ChatRequest::GoBack { chat, to: second });
    say(&rig, chat, "two again", 4);
    assert_eq!(
        rig.agent_heard("fork"),
        vec![format!("fork {session} end-1")]
    );
}

#[test]
fn no_new_session_under_a_running_turn() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    let refused = rig.ask(ChatRequest::NewSession { chat });
    assert!(refused.unwrap_err().contains("Stop the agent"));
    rig.touch("go");
    rig.wait_ends(chat, 1);
}
