//! Full access never asks, tried with a real agent signed in on this
//! machine. Run by hand, as `chat_live` is:
//!
//! ```text
//! CHAT_LIVE=claude cargo test -p dragent_host --test chat_live_access -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use dragent_host::chat::{Access, ChatEvent, ChatRequest, TurnEnd};
use live_rig::*;

#[test]
#[ignore = "talks to a real agent"]
fn raised_to_full_access_in_the_middle_of_a_turn_it_asks_no_more() {
    let rig = Rig::new();
    let chat = rig.create(Access::Ask);
    let app = rig.open(chat);
    app.send(
        "Run these three shell commands one after the other, each in its own tool call and only \
         after the one before it ended, then reply with only the word FINISHED: \
         `touch one`, `touch two`, `touch three`",
    );
    let asks = |event: &ChatEvent| matches!(event, ChatEvent::Asked(_));
    app.wait_for("the first question", asks);
    app.ask(ChatRequest::SetAccess {
        chat,
        access: Access::Full,
    })
    .unwrap();
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    assert!(["one", "two", "three"]
        .iter()
        .all(|file| rig.work().join(file).exists()));
    let asked = app
        .entries()
        .iter()
        .filter(|entry| asks(&entry.event))
        .count();
    eprintln!("RESULT asked {asked} time(s)");
    assert_eq!(asked, 1);
    app.ask(ChatRequest::Close { chat }).unwrap();
}
