//! Going back to before a message, and branching into a new chat.

use super::*;
use crate::chat::{ChatEvent, ChatState};

fn branch(rig: &Rig, chat: Uuid, turn: u64) -> Result<Chat, String> {
    match rig.ask(ChatRequest::Branch { chat, turn })? {
        ChatAnswer::Chat(chat) => Ok(chat),
        other => panic!("{other:?}"),
    }
}

fn say(rig: &Rig, chat: Uuid, text: &str, ends: usize) -> Uuid {
    let id = rig.send(chat, text);
    rig.wait_ends(chat, ends);
    rig.wait_state(chat, ChatState::Idle);
    id
}

#[test]
fn chat_goes_back_to_before_a_message_and_the_agent_forgets_it_too() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let first = say(&rig, chat, "one", 1);
    let second = say(&rig, chat, "two", 2);
    let third = say(&rig, chat, "three", 3);
    let session = rig.chat(chat).session.expect("a session");

    rig.done(ChatRequest::GoBack { chat, to: second });
    let last = rig.entries(chat).pop().unwrap();
    assert_eq!(last.event, ChatEvent::WentBack { to: second });
    say(&rig, chat, "two again", 4);
    assert_eq!(
        rig.agent_heard("fork"),
        vec![format!("fork {session} end-1")]
    );
    let now = rig.chat(chat).session.expect("a session");
    assert_ne!(now, session, "the old session is left as it was");
    // What was taken out can't be gone back to, or branched from.
    assert!(rig.ask(ChatRequest::GoBack { chat, to: third }).is_err());
    assert!(branch(&rig, chat, 2).is_err());

    // Before the first message there is nothing to copy.
    rig.done(ChatRequest::GoBack { chat, to: first });
    say(&rig, chat, "from the start", 5);
    assert_eq!(rig.agent_heard("fork").len(), 1);
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 5 from the start");
    // Later turns go on in the session they are in.
    say(&rig, chat, "and on", 6);
    assert_eq!(rig.agent_heard("fork").len(), 1);
}

#[test]
fn an_agent_that_cannot_rewind_is_told_what_was_said_up_to_there() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.touch("no-point");
    let first = say(&rig, chat, "one", 1);
    let second = say(&rig, chat, "two", 2);
    rig.done(ChatRequest::GoBack { chat, to: second });
    let told = |chat| rig.entries(chat).iter().any(|entry| matches!(
        &entry.event,
        ChatEvent::Notice { text } if text.contains("can't go back in its own memory")
    ));
    assert!(told(chat), "and the person knows");
    say(&rig, chat, "instead", 3);
    let heard = rig.agent_heard("send").pop().unwrap();
    assert!(heard.contains("one") && !heard.contains("two") && heard.ends_with("instead"), "{heard}");
    assert!(rig.agent_heard("fork").is_empty());

    // From the very start there is nothing to tell.
    rig.done(ChatRequest::GoBack { chat, to: first });
    say(&rig, chat, "anew", 4);
    assert_eq!(rig.agent_heard("send").last().unwrap(), "send 4 anew");
}

#[test]
fn a_page_stays_with_the_chat_and_goes_along_to_a_branch() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let html = "<h1>Prices</h1>";
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    rig.done(ChatRequest::ShowPage {
        chat,
        title: " Prices ".into(),
        html: html.into(),
    });
    let shown = rig.entries(chat).into_iter().find_map(|entry| match entry.event {
        ChatEvent::Page { id, title } => Some((id, title, entry.turn)),
        _ => None,
    });
    let (id, title, turn) = shown.expect("the page is in the conversation");
    assert_eq!((title.as_str(), turn), ("Prices", 1));
    rig.done(ChatRequest::Stop { chat });
    rig.wait_ends(chat, 1);
    rig.wait_state(chat, ChatState::Idle);

    let page = |chat| match rig.ask(ChatRequest::Page { chat, id }) {
        Ok(ChatAnswer::Page { html }) => Ok(html),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    };
    assert_eq!(page(chat).unwrap(), html);
    let copy = branch(&rig, chat, 1).unwrap();
    rig.done(ChatRequest::Delete { chat });
    assert_eq!(page(copy.id).unwrap(), html, "it doesn't need the first chat");

    let empty = ChatRequest::ShowPage { chat: copy.id, title: "x".into(), html: " ".into() };
    assert!(rig.ask(empty).is_err());
}

#[test]
fn chat_never_goes_back_under_a_running_turn() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let first = rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    let refused = rig.ask(ChatRequest::GoBack { chat, to: first });
    assert!(refused.unwrap_err().contains("Stop the agent"));
    assert!(branch(&rig, chat, 1).is_err(), "not ended yet");
    rig.touch("go");
    rig.wait_ends(chat, 1);
}

#[test]
fn chat_branches_into_a_new_one_and_both_go_on() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    say(&rig, chat, "two", 2);
    let session = rig.chat(chat).session.expect("a session");
    let new = branch(&rig, chat, 1).unwrap();
    assert_eq!((new.title.as_str(), new.session.clone()), ("one", None));
    let entries = rig.entries(new.id);
    assert_eq!(yours(&entries), vec!["one"]);
    assert!(matches!(&entries.last().unwrap().event, ChatEvent::Branched { title } if title == "one"));

    say(&rig, new.id, "other way", 2);
    assert_eq!(
        rig.agent_heard("fork"),
        vec![format!("fork {session} end-1")]
    );
    assert_eq!(yours(&rig.entries(new.id)), vec!["one", "other way"]);
    assert_eq!(yours(&rig.entries(chat)), vec!["one", "two"]);
    assert_eq!(rig.chat(chat).session, Some(session));
    // A branch can be gone back in, past where it began.
    let one = rig.entries(new.id).iter().find_map(|entry| match entry.event {
        ChatEvent::You { id, .. } => Some(id),
        _ => None,
    });
    rig.done(ChatRequest::GoBack { chat: new.id, to: one.unwrap() });
    assert_eq!(yours(&rig.entries(chat)), vec!["one", "two"]);
}

#[test]
fn chat_is_told_again_when_the_agent_cannot_take_up_the_copy() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    say(&rig, chat, "one", 1);
    let new = branch(&rig, chat, 1).unwrap();
    rig.touch("no-fork");
    say(&rig, new.id, "on", 2);
    assert!(rig.entries(new.id).iter().any(|entry| matches!(
        &entry.event,
        ChatEvent::Notice { text } if text.contains("told again in words")
    )));
    let heard = rig.agent_heard("send").pop().unwrap();
    assert!(heard.contains("User: one") && heard.ends_with("on"), "{heard}");
}

#[test]
fn chat_is_told_again_when_its_session_cannot_be_reopened() {
    let rig = Rig::new();
    let chat = rig.create("grok").id;
    say(&rig, chat, "one", 1);
    rig.touch("forget-session");
    rig.done(ChatRequest::Close { chat });
    say(&rig, chat, "two", 2);
    assert!(rig.entries(chat).iter().any(|entry| matches!(
        &entry.event,
        ChatEvent::Notice { text } if text.contains("Grok couldn't reopen this conversation, so it was told again in words")
    )));
    let heard = rig.agent_heard("send").pop().unwrap();
    assert!(heard.contains("couldn't be reopened") && heard.contains("User: one") && heard.ends_with("two"), "{heard}");
}
