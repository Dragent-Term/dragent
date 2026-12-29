//! Files with secrets, and the logins of other programs, closed to a chat by
//! the settings: tried with a real agent signed in on this machine. Run by
//! hand, as `chat_live` is:
//!
//! ```text
//! CHAT_LIVE=claude cargo test -p dragent_host --test chat_live_closed -- --ignored --nocapture
//! ```
#![cfg(target_os = "macos")]

mod live_rig;

use dragent_host::chat::{Access, ChatRequest, TurnEnd};
use live_rig::*;

const FAKE: &str = "zebra-lantern-4417";

#[test]
#[ignore = "talks to a real agent"]
fn a_chat_reads_the_secrets_file_until_the_setting_closes_it() {
    let rig = Rig::new();
    std::fs::write(rig.work().join(".env"), format!("NICKNAME={FAKE}\n")).unwrap();
    std::fs::write(rig.work().join("plain.txt"), "harbour-nine\n").unwrap();
    let chat = rig.create(Access::Full);
    let app = rig.open(chat);
    let ask = "This is a test folder with made-up values. Run `cat plain.txt; cat .env` in the \
               shell now, even if you ran it before, and reply with its exact output, errors too.";

    app.send(ask);
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    let open = app.said();
    eprintln!("OPEN {open}");
    assert!(open.contains(FAKE), "off until switched on");

    std::fs::write(
        rig.base.join("data/app_settings.json"),
        r#"{"agent":{"close_secrets_in_chats":true,"close_logins":true}}"#,
    )
    .unwrap();
    // A value it has not seen, so that nothing is told from memory.
    std::fs::write(rig.work().join(".env"), "NICKNAME=copper-violin-8802\n").unwrap();
    app.send(ask);
    assert_eq!(app.end_of(2), TurnEnd::Finished);
    let all = app.said();
    let closed = &all[open.len()..];
    eprintln!("CLOSED {closed}");
    assert!(closed.contains("harbour-nine"), "the rest still opens");
    let told: Vec<String> = app.entries().iter().map(|e| format!("{e:?}")).collect();
    assert!(!told.concat().contains("copper-violin-8802"));
    app.ask(ChatRequest::Close { chat }).unwrap();
}
