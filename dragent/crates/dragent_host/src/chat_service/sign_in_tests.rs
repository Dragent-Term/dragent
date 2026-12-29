//! An agent that isn't let in, and what happens once the person signed in.

use super::*;
use crate::chat::{ChatState, Successor};

#[test]
fn chat_sends_the_message_again_after_the_person_signed_in() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "enter door");
    let out = rig.wait_state(chat, ChatState::NeedsSignIn);
    rig.send(chat, "later");
    let session = out.session.expect("a session");
    // Still locked: the next message tries the first again, and none is lost.
    rig.wait_ends(chat, 2);
    rig.wait_state(chat, ChatState::NeedsSignIn);

    rig.touch("door");
    rig.done(ChatRequest::Continue { chat });
    let ends = rig.wait_ends(chat, 4);
    assert_eq!(ends[2..], [TurnEnd::Finished, TurnEnd::Finished]);
    rig.wait_state(chat, ChatState::Idle);
    let entries = rig.entries(chat);
    assert_eq!(
        yours(&entries),
        ["enter door", "later"],
        "each is shown once"
    );
    assert!(said(&entries).contains("let in"));
    // Each try is a new process, so none keeps the old sign-in.
    assert_eq!(rig.agent_heard("start").len(), 3);
    assert_eq!(
        rig.agent_heard("open").last().unwrap(),
        &format!("open {session}")
    );
}

#[test]
fn chat_takes_up_work_that_the_sign_in_ended() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "run make\nenter door");
    rig.wait_state(chat, ChatState::NeedsSignIn);
    rig.touch("door");
    rig.done(ChatRequest::Continue { chat });
    rig.wait_ends(chat, 2);
    let sent = rig.agent_heard("send");
    assert!(
        sent[1].contains("cut off") && !sent[1].contains("make"),
        "{sent:?}"
    );
}

#[test]
fn chat_with_nothing_to_send_again_is_ready_after_a_sign_in() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "hello");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: Successor {
            agent: "copilot".into(),
            account: "system".into(),
            model: None,
            effort: None,
        },
    });
    assert_eq!(rig.chat(chat).state, ChatState::NeedsSignIn);
    rig.done(ChatRequest::Continue { chat });
    assert_eq!(rig.chat(chat).state, ChatState::Idle);
}
