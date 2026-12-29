//! An agent knows what the person has open in the editor, tried with a real
//! one signed in on this machine. Run by hand, as `chat_live` is:
//!
//! ```text
//! CHAT_LIVE=claude cargo test -p dragent_host --test chat_live_open_files -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use dragent_host::chat::{Access, ChatEvent, ChatRequest, TurnEnd};
use dragent_host::open_now::{keep, DockTerminal, OpenFile, Place, Window, DOCK_IDS};
use live_rig::*;

#[test]
#[ignore = "talks to a real agent"]
fn it_knows_the_file_in_front_and_the_terminal_below() {
    let rig = Rig::new();
    let file = |path: &str, line| OpenFile { path: path.into(), in_front: line > 0, line: Some(line).filter(|line| *line > 0), ..Default::default() };
    let show = |files| {
        let dock = DockTerminal { id: DOCK_IDS + 3, title: "price watcher".into(), folder: rig.work(), shown: true, running: true };
        let place = Place { root: rig.work(), shown: true, files, dock: vec![dock], ..Default::default() };
        keep("live", &Window { pid: std::process::id(), places: vec![place] }).unwrap();
    };
    show(vec![file("src/checkout_total.rs", 41), file("README.md", 0)]);
    let chat = rig.create(Access::Ask);
    let app = rig.open(chat);
    app.send("Without using any tool: which file do I have in front in the editor, at which line, and what is the terminal below it called? One short line.");
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    let said = app.said();
    eprintln!("RESULT first: {said}");
    assert!(said.contains("checkout_total.rs") && said.contains("41") && said.to_lowercase().contains("price watcher"));
    show(vec![file("src/checkout_total.rs", 0), file("README.md", 7)]);
    app.send("Without using any tool: and which file is in front now? Only its name.");
    assert_eq!(app.end_of(2), TurnEnd::Finished);
    let then = app.said()[said.len()..].to_string();
    eprintln!("RESULT then: {then}");
    assert!(then.contains("README.md"));
    // What was added is not among what the person wrote.
    for entry in app.entries() {
        if !matches!(entry.event, ChatEvent::Text { .. }) {
            assert!(!format!("{:?}", entry.event).contains("dragent_open_now"), "{entry:?}");
        }
    }
    app.ask(ChatRequest::Close { chat }).unwrap();
}
