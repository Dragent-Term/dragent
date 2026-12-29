//! What a chat promises when things go away in the middle of a turn, tried
//! with a real agent signed in on this machine. Run by hand, one agent at a
//! time; each part is a short turn on a cheap model:
//!
//! ```text
//! CHAT_LIVE=claude cargo test -p dragent_host --test chat_live -- --ignored --nocapture
//! CHAT_LIVE=codex  cargo test -p dragent_host --test chat_live -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use std::time::{Duration, Instant};

use dragent_host::chat::{Access, ChatEvent, ChatRequest, ChatState, TurnEnd};
use live_rig::*;
use uuid::Uuid;

/// A turn that takes a while and leaves `file` behind.
fn slow(file: &str, seconds: u32) -> String {
    format!(
        "Run exactly this one shell command in the foreground, wait for it, and then reply with \
         only the word FINISHED: sleep {seconds} && echo ok > {file}"
    )
}

fn running(event: &ChatEvent) -> bool {
    matches!(event, ChatEvent::Tool(tool) if tool.kind == "execute")
}

#[test]
#[ignore = "talks to a real agent"]
fn a_chat_keeps_its_promises_with_a_real_agent() {
    let rig = Rig::new();
    let began = Instant::now();
    let step = |words: &str| eprintln!("{:>4}s  {words}", began.elapsed().as_secs());

    // ── The app goes away mid-turn, and the host is replaced by an update ──
    let chat = rig.create(Access::Full);
    let app = rig.open(chat);
    app.send(&slow("one", 12));
    app.wait_for("the command", running);
    drop(app);
    kill(rig.pid_in("host.json"));
    step("app closed, host gone");
    let app = rig.open(chat);
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    app.whole();
    assert!(rig.work().join("one").exists());
    assert_eq!(app.said().matches("FINISHED").count(), 1, "{}", app.said());
    step("the turn went on, and is there once");

    // ── The agent dies mid-turn ──
    let service = rig.pid_in("chat-service.json");
    let session = app.now().unwrap().session.expect("a session");
    app.send(&slow("two", 60));
    until("the second command", LONG, || {
        (app.entries().iter().filter(|entry| running(&entry.event)).count() >= 2).then_some(())
    });
    children(service).into_iter().for_each(kill);
    assert!(matches!(app.end_of(2), TurnEnd::Interrupted { .. }), "{:?}", app.end_of(2));
    assert_eq!(app.now().unwrap().state, ChatState::Interrupted);
    step("agent killed: interrupted");
    app.ask(ChatRequest::Continue { chat }).unwrap();
    until("taken up again", LONG, || {
        matches!(app.now()?.state, ChatState::Working).then_some(())
    });
    app.ask(ChatRequest::Stop { chat }).unwrap();
    app.end_of(3);
    assert_eq!(app.now().unwrap().session.as_deref(), Some(session.as_str()));
    step("continued in the same session");

    // ── The chat service dies mid-turn ──
    let before = app.entries().iter().filter(|entry| running(&entry.event)).count();
    app.send(&slow("three", 60));
    until("the third command", LONG, || {
        (app.entries().iter().filter(|entry| running(&entry.event)).count() > before).then_some(())
    });
    kill(service);
    let end = app.end_of(4);
    assert!(matches!(end, TurnEnd::Interrupted { .. }), "{end:?}");
    app.ask(ChatRequest::Send {
        chat,
        id: Uuid::new_v4(),
        text: "Don't run anything. Which file did the very first command I gave you write? \
               Answer with its name only."
            .into(),
        files: vec![],
        steer: false,
        from: None,
    })
    .unwrap();
    assert_eq!(app.end_of(5), TurnEnd::Finished);
    app.whole();
    let said = app.said();
    let last = said.rsplit("FINISHED").next().unwrap_or_default().to_lowercase();
    assert!(last.contains("one"), "{said}");
    step("service killed: interrupted, and it still remembers");

    // ── Stop ──
    let count = app.entries().iter().filter(|entry| running(&entry.event)).count();
    app.send(&slow("four", 20));
    until("the fourth command", LONG, || {
        (app.entries().iter().filter(|entry| running(&entry.event)).count() > count).then_some(())
    });
    app.ask(ChatRequest::Stop { chat }).unwrap();
    assert_eq!(app.end_of(6), TurnEnd::Stopped);
    let after = |app: &App| {
        let quiet = |event: &ChatEvent| {
            matches!(event, ChatEvent::Tool(_) | ChatEvent::Text { .. } | ChatEvent::TurnStarted)
        };
        app.entries().iter().filter(|entry| quiet(&entry.event)).count()
    };
    let then = after(&app);
    std::thread::sleep(Duration::from_secs(25));
    assert_eq!(after(&app), then, "it did something after Stop");
    assert!(!rig.work().join("four").exists(), "the command went on after Stop");
    step("stopped, and nothing more happened");
    app.ask(ChatRequest::Close { chat }).unwrap();
    drop(app);

    // ── An approval answered after the app was opened again ──
    let chat = rig.create(Access::Ask);
    let app = rig.open(chat);
    app.send("Run exactly this one shell command, then reply with only the word FINISHED: touch five");
    app.wait_for("the question", |event| matches!(event, ChatEvent::Asked(_)));
    drop(app);
    let app = rig.open(chat);
    let asked = app.wait_for("the question again", |event| matches!(event, ChatEvent::Asked(_)));
    assert_eq!(app.now().unwrap().state, ChatState::NeedsYou);
    assert!(!rig.work().join("five").exists(), "it didn't wait for the answer");
    let ChatEvent::Asked(question) = asked.event else { unreachable!() };
    let choice = question.choices.iter().find(|choice| choice.kind == "allow_once").unwrap();
    let answer = ChatRequest::Answer {
        chat,
        question: question.id.clone(),
        choice: choice.id.clone(),
    };
    app.ask(answer.clone()).unwrap();
    assert!(app.ask(answer).is_err(), "a second answer was taken");
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    assert!(rig.work().join("five").exists());
    app.whole();
    step("the approval reached it once");

    // ── A file change asks too, and a refusal is kept to ──
    app.send(
        "Create a file named six holding the word hi with your file editing tool, not a shell \
         command. If that is refused, change nothing and reply with only the word REFUSED.",
    );
    let asked = until("the question about the file", LONG, || {
        app.entries().into_iter().rev().find_map(|entry| match entry.event {
            ChatEvent::Asked(asked) if asked.id != question.id => Some(asked),
            _ => None,
        })
    });
    assert!(!rig.work().join("six").exists(), "it didn't wait for the answer");
    let no = asked.choices.iter().find(|choice| choice.kind == "reject_once").unwrap();
    app.ask(ChatRequest::Answer { chat, question: asked.id.clone(), choice: no.id.clone() }).unwrap();
    app.end_of(2);
    assert!(!rig.work().join("six").exists(), "it wrote the file after a refusal");
    step("a file change asked, and was refused");
    app.ask(ChatRequest::Close { chat }).unwrap();
    let _ = std::fs::remove_dir_all(&rig.base);
}
