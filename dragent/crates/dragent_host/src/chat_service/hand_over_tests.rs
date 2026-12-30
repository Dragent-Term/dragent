//! Going on with the same chat in another agent, or another account of it.

use super::super::store;
use super::*;
use crate::chat::{ChatEvent, ChatState, Successor};

fn to(agent: &str) -> Successor {
    Successor {
        agent: agent.into(),
        account: "system".into(),
        model: None,
        effort: None,
    }
}

fn handed(entries: &[Entry]) -> Vec<(String, String)> {
    entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ChatEvent::HandedOver { from, to, .. } => Some((from.clone(), to.clone())),
            _ => None,
        })
        .collect()
}

fn handings(entries: &[Entry]) -> Vec<crate::chat::Handing> {
    entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ChatEvent::HandedOver { more, .. } => more.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn the_new_agent_hears_the_conversation_first_once() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "make a plan\ndo it");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    let now = rig.chat(chat);
    assert_eq!(now.agent, "codex");
    assert_eq!(now.session, None);
    assert_eq!(now.state, ChatState::Idle);
    assert_eq!(
        handed(&rig.entries(chat)),
        vec![("claude".into(), "codex".into())]
    );
    let saved = store::read_saved(&rig.folder(chat)).unwrap();
    assert!(
        saved
            .opening
            .as_deref()
            .is_some_and(|o| o.contains("Another agent worked")),
        "{saved:?}"
    );

    rig.send(chat, "what next");
    rig.wait_ends(chat, 2);
    let sent = rig.agent_heard("send");
    let first = sent.last().unwrap();
    assert!(
        first.contains("Another agent worked on this conversation"),
        "{first}"
    );
    assert!(first.contains("make a plan"), "{first}");
    assert!(first.contains("what next"), "{first}");
    // The log keeps the message as it was sent: no opening in it.
    assert_eq!(
        yours(&rig.entries(chat)),
        vec!["make a plan\ndo it", "what next"]
    );
    let saved = store::read_saved(&rig.folder(chat)).unwrap();
    assert_eq!(saved.opening, None, "told once");

    rig.send(chat, "again");
    rig.wait_ends(chat, 3);
    assert!(!rig
        .agent_heard("send")
        .last()
        .unwrap()
        .contains("Another agent worked"));
    assert_eq!(rig.agent_heard("start").len(), 2, "one agent each");
}

#[test]
fn an_opening_survives_the_service_restarting() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    let killed = rig.service_pid();
    kill(killed);
    wait_for("a new service", || {
        rig.service().is_some_and(|service| service.pid != killed)
    });
    assert_eq!(rig.chat(chat).agent, "codex");
    rig.send(chat, "after restart");
    rig.wait_ends(chat, 2);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(
        sent.contains("first thing") && sent.contains("after restart"),
        "{sent}"
    );
}

#[test]
fn hand_over_refuses_what_cannot_be_handed_over() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    // Nothing would change.
    let same = rig
        .ask(ChatRequest::HandOver {
            chat,
            to: to("claude"),
        })
        .unwrap_err();
    assert!(same.contains("already"), "{same}");
    // No driver for it.
    let alien = rig
        .ask(ChatRequest::HandOver {
            chat,
            to: to("nothing"),
        })
        .unwrap_err();
    assert!(alien.contains("can't be used"), "{alien}");

    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    rig.send(chat, "wait go");
    rig.wait_state(chat, ChatState::Working);
    let busy = rig
        .ask(ChatRequest::HandOver {
            chat,
            to: to("codex"),
        })
        .unwrap_err();
    assert!(busy.contains("Stop the agent"), "{busy}");
    rig.touch("go");
    rig.wait_ends(chat, 2);

    rig.send(chat, "ask rm");
    rig.wait_state(chat, ChatState::NeedsYou);
    let asked = rig
        .ask(ChatRequest::HandOver {
            chat,
            to: to("codex"),
        })
        .unwrap_err();
    assert!(asked.contains("Stop the agent"), "{asked}");
    rig.done(ChatRequest::Answer {
        chat,
        question: rig
            .entries(chat)
            .iter()
            .rev()
            .find_map(|entry| match &entry.event {
                ChatEvent::Asked(question) => Some(question.id.clone()),
                _ => None,
            })
            .unwrap(),
        choice: "reject_once".into(),
    });
    rig.wait_ends(chat, 3);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    assert_eq!(rig.chat(chat).agent, "codex");
}

#[test]
fn waiting_messages_go_to_the_new_agent_and_a_limit_pause_resumes() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    rig.send(chat, "ready\nwait go\nfail Usage limit reached");
    rig.wait_state(chat, ChatState::Working);
    rig.send(chat, "later please");
    rig.touch("go");
    rig.wait_ends(chat, 2);
    let held = rig.chat(chat);
    assert_eq!(held.paused.as_deref(), Some("Usage limit reached"));
    assert_eq!(held.waiting.len(), 1);

    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    rig.wait_ends(chat, 3);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(sent.contains("later please"), "{sent}");
    assert!(sent.contains("one"), "{sent}");
    assert!(rig.chat(chat).waiting.is_empty());
}

#[test]
fn a_pause_for_another_reason_stays_paused_after_hand_over() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "wait never");
    rig.send(chat, "held one");
    rig.wait_state(chat, ChatState::Working);
    rig.done(ChatRequest::Stop { chat });
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    let held = rig.chat(chat);
    assert_eq!(held.agent, "codex");
    assert!(held.paused.is_some(), "{held:?}");
    assert_eq!(held.waiting.len(), 1);

    rig.send(chat, "fresh one");
    rig.wait_ends(chat, 2);
    let sent = rig.agent_heard("send");
    assert!(sent.last().unwrap().contains("fresh one"), "{sent:?}");
    rig.done(ChatRequest::ResumeWaiting { chat });
    rig.wait_ends(chat, 3);
    assert!(rig.agent_heard("send").last().unwrap().contains("held one"));
    assert!(
        rig.agent_heard("send")
            .last()
            .unwrap()
            .contains("fresh one")
            == false
    );
}

#[test]
fn going_back_before_a_hand_over_retells_instead_of_forking_the_old_session() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    let second = rig.send(chat, "second thing");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    rig.send(chat, "third thing");
    rig.wait_ends(chat, 3);

    rig.done(ChatRequest::GoBack { chat, to: second });
    rig.send(chat, "instead thing");
    rig.wait_ends(chat, 4);
    assert!(
        rig.agent_heard("fork").is_empty(),
        "{:?}",
        rig.agent_heard("fork")
    );
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(sent.contains("first thing"), "{sent}");
    assert!(!sent.contains("second thing"), "{sent}");
    assert!(sent.contains("instead thing"), "{sent}");
    assert!(rig.entries(chat).iter().any(|entry| matches!(
        &entry.event,
        ChatEvent::WentBack { to } if *to == second
    )));
}

#[test]
fn branching_before_a_hand_over_gives_the_new_chat_the_retelling() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    rig.send(chat, "second thing");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    rig.send(chat, "third thing");
    rig.wait_ends(chat, 3);

    let branched = match rig.ask(ChatRequest::Branch { chat, turn: 1 }) {
        Ok(ChatAnswer::Chat(chat)) => chat,
        other => panic!("{other:?}"),
    };
    assert_eq!(branched.agent, "codex");
    assert_eq!(branched.session, None);
    rig.send(branched.id, "branch on");
    rig.wait_ends(branched.id, 2);
    assert!(
        rig.agent_heard("fork").is_empty(),
        "{:?}",
        rig.agent_heard("fork")
    );
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(
        sent.contains("first thing") && sent.contains("branch on"),
        "{sent}"
    );
    assert!(!sent.contains("second thing"), "{sent}");
    assert_eq!(
        yours(&rig.entries(branched.id)),
        vec!["first thing", "branch on"]
    );
}

#[test]
fn handing_back_goes_on_in_the_agents_own_session() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    let first = rig.chat(chat).session.expect("a session");
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    rig.send(chat, "codex turn");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("claude"),
    });
    assert_eq!(rig.chat(chat).agent, "claude");
    assert_eq!(rig.chat(chat).session.as_ref(), Some(&first), "its own session again");
    rig.send(chat, "back again");
    rig.wait_ends(chat, 3);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(
        sent.contains("codex turn") && sent.contains("back again"),
        "{sent}"
    );
    // The scripted agent repeats what it hears, so look for the message itself.
    assert!(!sent.contains("User: first thing /"), "it remembers that itself: {sent}");
    assert_eq!(rig.agent_heard("open").last().unwrap(), &format!("open {first}"));
    let details = handings(&rig.entries(chat));
    assert!(!details[0].remembers && details[1].remembers, "{details:?}");
    assert_eq!((details[1].passed.messages, details[1].passed.replies), (1, 1));
    assert_eq!(
        handed(&rig.entries(chat)),
        vec![
            ("claude".into(), "codex".into()),
            ("codex".into(), "claude".into())
        ]
    );
}

#[test]
fn another_account_of_the_same_agent_is_a_hand_over() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    let before = rig.chat(chat).session.expect("a session");
    rig.done(ChatRequest::HandOver {
        chat,
        to: Successor {
            agent: "claude".into(),
            account: "work".into(),
            model: None,
            effort: None,
        },
    });
    let now = rig.chat(chat);
    assert_eq!(
        (now.agent.as_str(), now.account.as_str()),
        ("claude", "work")
    );
    assert_eq!(now.session, None);
    assert_eq!(
        handed(&rig.entries(chat)),
        vec![("claude".into(), "claude".into())]
    );
    rig.send(chat, "under work");
    rig.wait_ends(chat, 2);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(
        sent.contains("first thing") && sent.contains("under work"),
        "{sent}"
    );
    assert_ne!(rig.chat(chat).session.as_deref(), Some(before.as_str()));
}

#[test]
fn a_missing_agent_shows_as_missing_and_handing_back_still_works() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("gemini"),
    });
    let missing = rig.chat(chat);
    assert_eq!(missing.agent, "gemini");
    assert_eq!(missing.state, ChatState::NotInstalled);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("claude"),
    });
    let back = rig.chat(chat);
    assert_eq!(
        (back.agent.as_str(), back.state),
        ("claude", ChatState::Idle)
    );
    rig.send(chat, "back home");
    rig.wait_ends(chat, 2);
    assert!(rig
        .agent_heard("send")
        .last()
        .unwrap()
        .contains("back home"));

    rig.done(ChatRequest::HandOver {
        chat,
        to: to("copilot"),
    });
    assert_eq!(rig.chat(chat).state, ChatState::NeedsSignIn);
}

#[test]
fn a_form_secret_is_never_retold() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "form secretq");
    rig.wait_state(chat, ChatState::NeedsYou);
    let answers = crate::chat::Answers::from([
        ("name".to_string(), vec!["nia".to_string()]),
        ("key".to_string(), vec!["hunter2".to_string()]),
    ]);
    rig.done(ChatRequest::Reply {
        chat,
        question: rig
            .entries(chat)
            .iter()
            .rev()
            .find_map(|entry| match &entry.event {
                ChatEvent::Asked(question) => Some(question.id.clone()),
                _ => None,
            })
            .unwrap(),
        answers: Some(answers),
    });
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    rig.send(chat, "next please");
    rig.wait_ends(chat, 2);
    for line in rig.agent_heard("send") {
        assert!(!line.contains("hunter2"), "{line}");
    }
    let log = rig.entries(chat);
    let text = format!("{log:?}");
    assert!(!text.contains("hunter2"), "{text}");
}

#[test]
fn a_session_that_cannot_be_reopened_is_told_everything() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver { chat, to: to("codex") });
    rig.send(chat, "codex turn");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::HandOver { chat, to: to("claude") });
    rig.touch("forget-session");
    rig.send(chat, "back again");
    rig.wait_ends(chat, 3);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    for told in ["first thing", "codex turn", "back again"] {
        assert!(sent.contains(told), "{told}: {sent}");
    }
}

#[test]
fn a_session_that_knows_what_was_taken_out_is_not_gone_back_to() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    let second = rig.send(chat, "secret thing");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::HandOver { chat, to: to("codex") });
    rig.send(chat, "codex turn");
    rig.wait_ends(chat, 3);
    rig.done(ChatRequest::GoBack { chat, to: second });
    rig.done(ChatRequest::HandOver { chat, to: to("claude") });
    assert_eq!(rig.chat(chat).session, None);
    rig.send(chat, "back again");
    rig.wait_ends(chat, 4);
    let sent = rig.agent_heard("send").last().unwrap().clone();
    assert!(sent.contains("first thing") && !sent.contains("secret thing"), "{sent}");
}

#[test]
fn a_branch_never_goes_on_in_the_first_chats_sessions() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver { chat, to: to("codex") });
    rig.send(chat, "codex turn");
    rig.wait_ends(chat, 2);
    let Ok(ChatAnswer::Chat(branch)) = rig.ask(ChatRequest::Branch { chat, turn: 2 }) else {
        panic!("no branch");
    };
    rig.done(ChatRequest::HandOver { chat: branch.id, to: to("claude") });
    assert_eq!(rig.chat(branch.id).session, None);
}

#[test]
fn a_message_can_hand_the_chat_over_as_it_is_sent() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "first thing");
    rig.wait_ends(chat, 1);
    let send = |id: u128, agent: &str, text: &str| ChatRequest::SendOn {
        chat,
        to: Successor { model: Some("gpt".into()), ..to(agent) },
        id: Uuid::from_u128(id),
        text: text.into(),
        files: Vec::new(),
    };
    // Nothing is sent, to anyone, when it can't be handed over.
    assert!(rig.ask(send(1, "nothing", "lost")).is_err());
    assert!(rig.ask(send(2, "codex", " ")).is_err());
    assert_eq!(rig.chat(chat).agent, "claude");

    rig.done(send(3, "codex", "go on"));
    rig.done(send(3, "codex", "go on"));
    rig.wait_ends(chat, 2);
    // The next one, sent before the app heard of it, hands nothing over.
    rig.done(send(4, "codex", "and on"));
    rig.wait_ends(chat, 3);
    assert_eq!(yours(&rig.entries(chat)), vec!["first thing", "go on", "and on"]);
    let details = handings(&rig.entries(chat));
    assert_eq!(details.len(), 1);
    assert_eq!(details[0].to_model.as_deref(), Some("gpt"));
    assert_eq!((details[0].passed.messages, details[0].passed.left_out), (1, 0));
    let heard = rig.agent_heard("send");
    assert!(heard[1].contains("first thing") && heard[1].contains("go on"), "{heard:?}");
}

/// A chat shows that its turn has ended a moment before the turn's thread is
/// done. What is asked right then is not refused as if the agent still worked.
#[test]
fn what_is_asked_the_moment_a_turn_ends_is_done() {
    let rig = Rig::with(&[(live::SLOW_END_ENV, "300")]);
    let chat = rig.new_chat();
    let first = rig.send(chat, "one");
    rig.wait_state(chat, ChatState::Idle);
    rig.wait_ends(chat, 1);
    rig.done(ChatRequest::HandOver { chat, to: to("codex") });
    rig.send(chat, "two");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::NewSession { chat });
    rig.send(chat, "three");
    rig.wait_ends(chat, 3);
    rig.done(ChatRequest::GoBack { chat, to: first });
}
