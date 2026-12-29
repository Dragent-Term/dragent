//! Making room on request, through the fake agent.

use super::*;
use crate::chat::{ChatEvent, ChatState};

#[test]
fn chat_makes_room_as_a_turn_of_its_own() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    // Nothing to sum up yet.
    assert!(rig.ask(ChatRequest::Compact { chat }).is_err());

    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    rig.wait_state(chat, ChatState::Idle);

    rig.done(ChatRequest::Compact { chat });
    rig.wait_ends(chat, 2);
    rig.wait_state(chat, ChatState::Idle);

    let entries = rig.entries(chat);
    assert_eq!(yours(&entries), vec!["one"], "no message was sent for it");
    let compacted = entries
        .iter()
        .find(|entry| entry.event == ChatEvent::Compacted);
    assert_eq!(compacted.map(|entry| entry.turn), Some(2));
    assert_eq!(rig.agent_heard("compact"), vec!["compact 2"]);
}

#[test]
fn chat_wont_make_room_while_the_agent_works() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    let refused = rig.ask(ChatRequest::Compact { chat });
    assert!(
        refused.unwrap_err().contains("finish this turn"),
        "while the agent works"
    );
    rig.touch("go");
    rig.wait_ends(chat, 1);
}

#[test]
fn a_failed_compact_is_part_of_the_conversation() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    rig.touch("no-compact");

    rig.done(ChatRequest::Compact { chat });
    let ends = rig.wait_ends(chat, 2);
    assert!(
        matches!(&ends[1], TurnEnd::Failed { reason } if reason.contains("can't make room")),
        "{ends:?}"
    );
    rig.wait_state(chat, ChatState::Idle);
    assert_eq!(yours(&rig.entries(chat)), vec!["one"]);
}
