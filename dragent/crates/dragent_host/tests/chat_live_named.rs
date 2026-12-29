//! What a chat is called, by a real agent signed in on this machine. Run by
//! hand, as `chat_live` is:
//!
//! ```text
//! CHAT_LIVE=claude cargo test -p dragent_host --test chat_live_named -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use std::time::{Duration, Instant};

use dragent_host::chat::{Access, ChatRequest, TurnEnd};
use live_rig::*;

#[test]
#[ignore = "talks to a real agent"]
fn a_greeting_is_no_title_and_the_first_request_is() {
    let rig = Rig::new();
    let chat = rig.create(Access::Full);
    let app = rig.open(chat);
    app.send("hey");
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(app.now().unwrap().title, "hey");
    app.send(
        "Imagine a web shop whose invoice totals are off by a cent when there is a discount. \
         Use no tools. In one sentence, what is the likely cause?",
    );
    let since = Instant::now();
    let named = loop {
        let now = app.now().unwrap();
        if !now.more.unnamed {
            break now.title;
        }
        assert!(since.elapsed() < Duration::from_secs(60), "it was never named");
        std::thread::sleep(Duration::from_millis(100));
    };
    eprintln!("RESULT {named:?} after {:?}", since.elapsed());
    assert!(!named.to_lowercase().contains("hey") && !named.to_lowercase().contains("greeting"));
    assert_eq!(app.end_of(2), TurnEnd::Finished);
    let since = Instant::now();
    app.ask(ChatRequest::NameAgain { chat }).unwrap();
    eprintln!("AGAIN {:?} after {:?}", app.now().unwrap().title, since.elapsed());
    app.ask(ChatRequest::Close { chat }).unwrap();
}
