//! Nothing is asked that the chat's access level already allows.

use super::*;
use crate::chat::{Access, ChatState};

fn questions(rig: &Rig, chat: Uuid) -> usize {
    let asked = |entry: &&Entry| matches!(entry.event, ChatEvent::Asked(_));
    rig.entries(chat).iter().filter(asked).count()
}

#[test]
fn chat_on_full_access_is_never_asked() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::Full,
    });
    rig.send(chat, "ask rm");
    rig.wait_ends(chat, 1);
    assert!(said(&rig.entries(chat)).contains("answered allow_once"));
    assert_eq!(questions(&rig, chat), 0);
}

#[test]
fn chat_raised_to_full_access_answers_what_waits_and_what_follows() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "ask one\nask two");
    rig.wait_state(chat, ChatState::NeedsYou);
    // Edits only: this is no edit, so it goes on waiting.
    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::AcceptEdits,
    });
    assert_eq!(rig.chat(chat).state, ChatState::NeedsYou);
    assert!(rig.agent_heard("answer").is_empty());

    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::Full,
    });
    rig.wait_ends(chat, 1);
    assert_eq!(rig.agent_heard("answer").len(), 2);
    assert_eq!(questions(&rig, chat), 1, "the second was never asked");
}

#[test]
fn chat_lowered_again_asks() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::Full,
    });
    rig.send(chat, "ask one");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::SetAccess {
        chat,
        access: Access::Ask,
    });
    rig.send(chat, "ask two");
    rig.wait_state(chat, ChatState::NeedsYou);
    assert_eq!(questions(&rig, chat), 1);
}
