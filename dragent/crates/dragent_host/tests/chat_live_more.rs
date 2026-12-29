//! What a person can do with a chat beyond talking in it, tried with a real
//! agent signed in on this machine: side questions, undo, room, fast mode,
//! goals and another agent taking over. Run by hand, as `chat_live` is:
//!
//! ```text
//! CHAT_LIVE=claude CHAT_LIVE_NEXT=codex CHAT_LIVE_APP=/path/to/built/dragent \
//!     cargo test -p dragent_host --test chat_live_more -- --ignored --nocapture
//! ```
#![cfg(unix)]

mod live_rig;

use std::time::Instant;

use dragent_host::chat::{
    Access, ChatAnswer, ChatEvent, ChatRequest, ChatState, GoalState, Successor, TurnEnd, UndoFrom,
};
use live_rig::*;

/// What was said after entry `seq`.
fn said_after(app: &App, seq: u64) -> String {
    let entries = app.entries().into_iter().filter(|entry| entry.seq > seq);
    let text = entries.filter_map(|entry| match entry.event {
        ChatEvent::Text { text, .. } => Some(text),
        _ => None,
    });
    text.collect::<String>().to_lowercase()
}

fn last(app: &App) -> u64 {
    app.entries().last().map_or(0, |entry| entry.seq)
}

#[test]
#[ignore = "talks to a real agent"]
fn a_chat_does_more_than_talk_with_a_real_agent() {
    let rig = Rig::new();
    let began = Instant::now();
    let step = |words: &str| eprintln!("{:>4}s  {words}", began.elapsed().as_secs());
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .current_dir(rig.work())
            .args(args)
            .output();
        assert!(done.unwrap().status.success(), "git {args:?}");
    };
    std::fs::write(rig.work().join("notes.txt"), "first\n").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "start",
    ]);

    // ── Undo one turn's edits ──
    let chat = rig.create(Access::Full);
    let app = rig.open(chat);
    app.send(
        "With your file editing tool, not a shell command, change the word first to second in \
         notes.txt. The secret word of this talk is PLUM. Then reply with only the word FINISHED.",
    );
    assert_eq!(app.end_of(1), TurnEnd::Finished);
    let notes = || std::fs::read_to_string(rig.work().join("notes.txt")).unwrap();
    assert_eq!(notes(), "second\n");
    let from = UndoFrom::Turn { turn: 1 };
    match app.ask(ChatRequest::Undoable { chat, from }) {
        Ok(ChatAnswer::Undoable { files }) => assert_eq!(files.len(), 1, "{files:?}"),
        other => panic!("{other:?}"),
    }
    app.ask(ChatRequest::Undo { chat, from }).unwrap();
    assert_eq!(notes(), "first\n");
    app.wait_for("the undo", |event| {
        matches!(event, ChatEvent::Undone { .. })
    });
    step("one turn's edit was undone");

    // ── A question on the side knows the talk and leaves it alone ──
    let before = last(&app);
    let side = match app.ask(ChatRequest::Side { chat }) {
        Ok(ChatAnswer::Chat(side)) => side.id,
        other => panic!("{other:?}"),
    };
    let aside = rig.open(side);
    let start = last(&aside);
    aside.send("What is the secret word of this talk? Answer with that word only.");
    until("the side answer", LONG, || {
        said_after(&aside, start).contains("plum").then_some(())
    });
    let words = said_after(&app, before);
    assert!(words.is_empty(), "the chat itself heard of it: {words}");
    let _ = app.ask(ChatRequest::Delete { chat: side });
    drop(aside);
    step("a question on the side was answered, the chat left alone");

    // ── Fast mode, where there is one ──
    if app.now().unwrap().more.can_go_fast {
        app.ask(ChatRequest::SetFast { chat, fast: true }).unwrap();
        assert!(app.now().unwrap().more.fast);
        app.ask(ChatRequest::SetFast { chat, fast: false }).unwrap();
        step("fast mode was switched on and off");
    } else {
        step("no fast mode with this model");
    }

    // ── Making room ends, and the chat goes on ──
    app.ask(ChatRequest::Compact { chat }).unwrap();
    app.wait_for("room made", |event| matches!(event, ChatEvent::Compacted));
    app.end_of(2);
    step("the conversation was summed up");

    // ── A goal: it works without being told to go on ──
    let text = "Make a file goal.txt in this folder that holds the word done.";
    let before = last(&app);
    app.ask(ChatRequest::SetGoal {
        chat,
        text: Some(text.into()),
    })
    .unwrap();
    let end = Instant::now() + LONG;
    let reached = loop {
        let goal = app.now().and_then(|chat| chat.more.goal);
        match goal.map(|goal| goal.state) {
            Some(GoalState::Active) if Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            state => break state == Some(GoalState::Reached),
        }
    };
    if !reached {
        for entry in app.entries().iter().filter(|entry| entry.seq > before) {
            eprintln!("{:?}", entry.event);
        }
        eprintln!("{:?}", app.now().and_then(|chat| chat.more.goal));
    }
    assert!(rig.work().join("goal.txt").exists());
    assert!(reached, "the agent never said that the goal is reached");
    step("the goal was worked on, and called reached");
    app.ask(ChatRequest::SetGoal { chat, text: None }).unwrap();
    let _ = app.ask(ChatRequest::Stop { chat });
    until("quiet", LONG, || {
        (app.now()?.state != ChatState::Working).then_some(())
    });

    // ── Another agent goes on, and knows what was said ──
    let next = std::env::var("CHAT_LIVE_NEXT").expect("CHAT_LIVE_NEXT names the other agent");
    let model = (next == "claude").then(|| "haiku".to_string());
    let to = Successor {
        agent: next.clone(),
        account: "system".into(),
        model,
        effort: None,
    };
    app.ask(ChatRequest::HandOver { chat, to }).unwrap();
    let start = last(&app);
    app.send("Run nothing. Which file did I first ask you to change? Answer with its name only.");
    until("the other agent's answer", LONG, || {
        said_after(&app, start).contains("notes").then_some(())
    });
    assert_eq!(app.now().unwrap().agent, next);
    app.whole();
    step("the other agent went on, and knew");
    app.ask(ChatRequest::Close { chat }).unwrap();
    let _ = std::fs::remove_dir_all(&rig.base);
}

/// Handed over and back, the first agent goes on in its own session: it knows
/// its own part, and is told only what came after.
#[test]
#[ignore = "talks to a real agent"]
fn a_real_agent_comes_back_to_its_own_memory() {
    let rig = Rig::new();
    let chat = rig.create(Access::Plan);
    let app = rig.open(chat);
    let ask = |words: &str, wanted: &[&str], send: &dyn Fn(&str)| {
        let start = last(&app);
        send(words);
        until(words, LONG, || {
            let said = said_after(&app, start);
            wanted.iter().all(|word| said.contains(word)).then_some(())
        });
        until("quiet", LONG, || (app.now()?.state == ChatState::Idle).then_some(()));
    };
    let plain = |words: &str| {
        app.send(words);
    };
    ask("The first secret word is PLUM. Run nothing and reply with only OK.", &["ok"], &plain);
    let first = app.now().unwrap();

    let next = std::env::var("CHAT_LIVE_NEXT").expect("CHAT_LIVE_NEXT names the other agent");
    let app = &app;
    let on = |agent: &str, model: Option<String>| {
        let to = Successor { agent: agent.into(), account: first.account.clone(), model, effort: None };
        move |words: &str| {
            let (to, id) = (to.clone(), uuid::Uuid::new_v4());
            let send = ChatRequest::SendOn { chat, to, id, text: words.into(), files: Vec::new() };
            app.ask(send).unwrap();
        }
    };
    let haiku = (next == "claude").then(|| "haiku".to_string());
    ask(
        "The second secret word is CHERRY. Run nothing. What was the first one?",
        &["plum"],
        &on(&next, haiku),
    );
    assert_eq!(app.now().unwrap().agent, next);

    ask(
        "Run nothing. Reply with both secret words of this talk.",
        &["plum", "cherry"],
        &on(&first.agent, first.model.clone()),
    );
    let now = app.now().unwrap();
    assert_eq!((now.agent, now.session), (first.agent.clone(), first.session.clone()));
    let handed = app.entries().into_iter().filter_map(|entry| match entry.event {
        ChatEvent::HandedOver { more, .. } => more,
        _ => None,
    });
    let handed: Vec<_> = handed.collect();
    eprintln!("{handed:#?}");
    assert!(!handed[0].remembers && handed[1].remembers);
    assert_eq!(handed[1].passed.messages, 1);

    // Compact and send: the message waits for the summing up, then goes.
    app.ask(ChatRequest::Compact { chat }).unwrap();
    ask("Run nothing. Reply with both secret words again.", &["plum", "cherry"], &plain);
    assert!(app.entries().iter().any(|entry| matches!(entry.event, ChatEvent::Compacted)));
    app.ask(ChatRequest::Close { chat }).unwrap();
    let _ = std::fs::remove_dir_all(&rig.base);
}
