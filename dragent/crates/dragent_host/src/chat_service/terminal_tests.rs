//! From a chat to a terminal agent and back.

use super::*;

fn to(agent: &str) -> Successor {
    Successor {
        agent: agent.into(),
        account: "system".into(),
        model: None,
        effort: None,
    }
}

fn copy(rig: &Rig, chat: Uuid, agent: Option<&str>) -> TerminalCopy {
    let agent = agent.map(str::to_string);
    match rig.ask(ChatRequest::ToTerminal { chat, agent }).unwrap() {
        ChatAnswer::Terminal(copy) => copy,
        other => panic!("{other:?}"),
    }
}

fn told(copy: &TerminalCopy) -> String {
    std::fs::read_to_string(copy.told.as_ref().expect("nothing is told")).unwrap()
}

#[test]
fn each_agent_of_a_chat_starts_from_what_it_knows() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    assert!(
        rig.ask(ChatRequest::ToTerminal { chat, agent: None })
            .is_err(),
        "nothing said yet"
    );
    rig.send(chat, "plant the oak");
    rig.wait_ends(chat, 1);
    let first = rig.chat(chat).session.unwrap();
    let own = copy(&rig, chat, None);
    assert_eq!(
        (own.agent.as_str(), own.copy_of.as_deref(), &own.told),
        ("claude", Some(first.as_str()), &None)
    );

    rig.done(ChatRequest::HandOver {
        chat,
        to: to("codex"),
    });
    // Codex hasn't heard of the chat yet: it is told all of it.
    let unheard = copy(&rig, chat, None);
    assert_eq!((unheard.agent.as_str(), &unheard.copy_of), ("codex", &None));
    assert!(told(&unheard).contains("plant the oak"));
    rig.send(chat, "water the elm");
    rig.wait_ends(chat, 2);
    let before = rig.chat(chat);
    assert_eq!(before.more.earlier, ["claude"]);

    // The agent it has now knows everything, an earlier one only its part.
    let now = copy(&rig, chat, None);
    assert_eq!((&now.copy_of, &now.told), (&before.session, &None));
    let back = copy(&rig, chat, Some("claude"));
    assert_eq!(back.copy_of.as_deref(), Some(first.as_str()));
    let words = told(&back);
    assert!(
        words.contains("water the elm") && !words.lines().any(|line| line == "User: plant the oak"),
        "{words}"
    );
    // One that can't copy a session, and never worked here.
    let new = copy(&rig, chat, Some("gemini"));
    let words = told(&new);
    assert!(
        new.copy_of.is_none() && words.contains("plant the oak") && words.contains("water the elm")
    );
    assert_eq!(rig.chat(chat), before, "the chat stays as it is");
}

#[test]
fn a_chat_gone_back_in_is_told_as_it_stands() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "plant the oak");
    rig.wait_ends(chat, 1);
    let second = rig.send(chat, "burn it down");
    rig.wait_ends(chat, 2);
    rig.done(ChatRequest::GoBack { chat, to: second });
    let copy = copy(&rig, chat, None);
    let words = told(&copy);
    assert!(
        copy.copy_of.is_none()
            && words.contains("plant the oak")
            && !words.contains("burn it down")
    );
}

#[test]
fn a_terminal_conversation_goes_on_in_a_chat() {
    let rig = Rig::new();
    let (pane, session) = (Uuid::new_v4(), Uuid::new_v4().to_string());
    let from = |session: &str| {
        ChatRequest::FromTerminal(FromTerminal {
            pane,
            workspace: None,
            session: session.into(),
            model: None,
            effort: None,
            access: Access::Ask,
        })
    };
    let organisation = rig
        .folder(Uuid::nil())
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let record = organisation.join("agent-sessions").join(pane.to_string());
    std::fs::create_dir_all(&record).unwrap();
    let json = serde_json::json!({
        "pane_uuid": pane, "generation": Uuid::new_v4(), "provider": "claude", "cwd": rig.work(),
        "executable": "claude", "resume_options": [], "conversation_id": session, "active": true,
        "workspace_id": "w", "terminal_id": "t",
    });
    std::fs::write(record.join("session.json"), json.to_string()).unwrap();
    let early = rig.ask(from(&session)).unwrap_err();
    assert!(early.contains("hasn't saved"), "{early}");
    // Nothing was said in it: a new chat, whether or not it has a name.
    let said_nothing = |id: Option<&str>| {
        let mut record_now = json.clone();
        (record_now["used"], record_now["conversation_id"]) = (false.into(), id.into());
        std::fs::write(record.join("session.json"), record_now.to_string()).unwrap();
        let ChatAnswer::Chat(chat) = rig.ask(from(id.unwrap_or_default())).unwrap() else {
            panic!()
        };
        assert_eq!((chat.agent.as_str(), &chat.session), ("claude", &None));
        assert!(rig.entries(chat.id).is_empty());
        rig.send(chat.id, "hello");
        rig.wait_ends(chat.id, 1);
    };
    said_nothing(None);
    said_nothing(Some(&session));
    std::fs::write(record.join("session.json"), json.to_string()).unwrap();

    let projects = rig.dir.join(".claude/projects");
    let project = projects.join(crate::agent_transcript::claude_project_folder(&rig.work()));
    std::fs::create_dir_all(&project).unwrap();
    let long = "tall ".repeat(4_000);
    let lines = [
        serde_json::json!({"type": "user", "uuid": "a", "message": {"role": "user", "content": "plant the oak"}}),
        serde_json::json!({"type": "assistant", "uuid": "b", "message": {"role": "assistant",
            "content": [{"type": "text", "text": long}]}}),
    ];
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(project.join(format!("{session}.jsonl")), text).unwrap();

    assert!(rig.ask(from("another")).unwrap_err().contains("changed"));
    let ChatAnswer::Chat(chat) = rig.ask(from(&session)).unwrap() else {
        panic!()
    };
    assert_eq!(
        (chat.title.as_str(), chat.session.as_deref()),
        ("plant the oak", Some(session.as_str()))
    );
    let entries = rig.entries(chat.id);
    assert_eq!(yours(&entries), ["plant the oak"]);
    assert_eq!(said(&entries).trim(), long.trim(), "nothing is cut short");
    assert!(
        matches!(&entries.last().unwrap().event, ChatEvent::Notice { text } if text == FROM_TERMINAL)
    );
    assert!(rig
        .ask(from(&session))
        .unwrap_err()
        .contains("already open"));

    let mine = rig.send(chat.id, "water it");
    rig.wait_ends(chat.id, 2);
    assert_eq!(
        rig.chat(chat.id).session.as_deref(),
        Some(session.as_str()),
        "the same conversation"
    );
    assert_in_order(&rig.entries(chat.id));
    // Its terminal part can still be gone back to.
    rig.done(ChatRequest::GoBack {
        chat: chat.id,
        to: mine,
    });
    rig.send(chat.id, "leave it");
    rig.wait_ends(chat.id, 3);
    assert!(rig
        .agent_heard("send")
        .last()
        .unwrap()
        .contains("plant the oak"));
}
