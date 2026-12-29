//! Against the agents installed here; run by hand.

use super::*;

/// Real Claude Code on its cheapest model: `cargo test -p dragent_host
/// lowering_access -- --ignored --nocapture`. Never writes outside a
/// temporary folder.
#[test]
#[ignore]
fn lowering_access_makes_the_agent_ask_again() {
    let dir = std::env::temp_dir().join(format!("chat-access-{}", Uuid::new_v4()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let new = NewChat {
        workspace: None,
        folder: work.clone(),
        agent: "claude".into(),
        account: "system".into(),
        model: Some("haiku".into()),
        effort: None,
        access: Access::Full,
        fast: false,
        ultracode: false,
        in_terminal: None,
        secrets_closed: false,
    };
    let chat =
        LiveChat::create(&dir, new, Arc::new(super::super::agent::InstalledAgents)).unwrap();
    let wait = |states: &[ChatState]| {
        let until = Instant::now() + Duration::from_secs(120);
        while !states.contains(&chat.chat().state) || chat.chat().waiting.len() > 0 {
            assert!(Instant::now() < until, "still {:?}", chat.chat());
            std::thread::sleep(Duration::from_millis(100));
        }
        chat.chat().state
    };
    let send = |text: &str| {
        let message = Waiting {
            id: Uuid::new_v4(),
            text: text.into(),
            files: vec![],
            from: None,
        };
        chat.send(message, false).unwrap();
        std::thread::sleep(Duration::from_millis(300));
    };
    send("Create the file a.txt containing: one. Use the Write tool, then say done.");
    assert_eq!(
        wait(&[ChatState::Idle, ChatState::NeedsYou]),
        ChatState::Idle
    );
    assert!(work.join("a.txt").exists(), "full access doesn't ask");

    chat.set_access(Access::Ask);
    send("Create the file b.txt containing: two. Use the Write tool, then say done.");
    assert_eq!(
        wait(&[ChatState::Idle, ChatState::NeedsYou]),
        ChatState::NeedsYou
    );
    assert!(!work.join("b.txt").exists());
    chat.stop();
    assert_eq!(wait(&[ChatState::Idle]), ChatState::Idle);
    assert!(!work.join("b.txt").exists());
    chat.close();
    for entry in match chat.read(None, 100).unwrap() {
        ChatAnswer::Entries { entries, .. } => entries,
        _ => vec![],
    } {
        println!("{} {:?}", entry.seq, entry.event);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// Real Claude Code forgets what is taken out, and a branch knows only what
/// came before it.
#[test]
#[ignore]
fn going_back_and_branching_reach_the_agents_memory() {
    let dir = std::env::temp_dir().join(format!("chat-back-{}", Uuid::new_v4()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let new = NewChat {
        workspace: None,
        folder: work,
        agent: "claude".into(),
        account: "system".into(),
        model: Some("haiku".into()),
        effort: None,
        access: Access::Ask,
        fast: false,
        ultracode: false,
        in_terminal: None,
        secrets_closed: false,
    };
    let chat =
        LiveChat::create(&dir, new, Arc::new(super::super::agent::InstalledAgents)).unwrap();
    let say = |chat: &Arc<LiveChat>, text: &str| -> (Uuid, String) {
        let id = Uuid::new_v4();
        let message = Waiting {
            id,
            text: text.into(),
            files: vec![],
            from: None,
        };
        chat.send(message, false).unwrap();
        let until = Instant::now() + Duration::from_secs(120);
        while !chat.is_quiet() {
            assert!(Instant::now() < until, "still {:?}", chat.chat());
            std::thread::sleep(Duration::from_millis(100));
        }
        let ChatAnswer::Entries { entries, .. } = chat.read(None, 1000).unwrap() else {
            panic!()
        };
        let turn = entries.last().unwrap().turn;
        let said = entries.iter().filter(|entry| entry.turn == turn);
        let said = said.filter_map(|entry| match &entry.event {
            ChatEvent::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        (id, said.collect())
    };
    const LIST: &str = "List every word I asked you to remember in this chat, nothing else.";
    say(&chat, "Remember the word APPLE. Reply only: ok");
    let (second, _) = say(&chat, "Also remember the word BANANA. Reply only: ok");
    let branch = chat.branch(&dir, 1).unwrap();
    let (_, all) = say(&chat, LIST);
    assert!(all.contains("APPLE") && all.contains("BANANA"), "{all}");
    let (_, branched) = say(&branch, LIST);
    chat.go_back(second).unwrap();
    let (_, back) = say(&chat, LIST);
    println!("all: {all}\nbranch: {branched}\nback: {back}");
    for heard in [branched, back] {
        assert!(heard.contains("APPLE") && !heard.contains("BANANA"), "{heard}");
    }
    chat.close();
    branch.close();
    std::fs::remove_dir_all(dir).unwrap();
}

/// Real Claude Code with Ultracode from the first message on, then off; a
/// model without it says so.
#[test]
#[ignore]
fn ultracode_reaches_the_real_agent() {
    let dir = std::env::temp_dir().join(format!("chat-ultra-{}", Uuid::new_v4()));
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    for (model, can) in [("opus", true), ("claude-haiku-4-5-20251001", false)] {
        let new = NewChat {
            workspace: None,
            folder: work.clone(),
            agent: "claude".into(),
            account: "system".into(),
            model: Some(model.into()),
            effort: None,
            access: Access::Ask,
            fast: false,
            ultracode: can,
            in_terminal: None,
            secrets_closed: false,
        };
        let chat = LiveChat::create(&dir, new, Arc::new(super::super::agent::InstalledAgents)).unwrap();
        let message = Waiting { id: Uuid::new_v4(), text: "Reply only: ok".into(), files: vec![], from: None };
        chat.send(message, false).unwrap();
        let until = Instant::now() + Duration::from_secs(60);
        while !chat.is_quiet() {
            assert!(Instant::now() < until, "still {:?}", chat.chat());
            std::thread::sleep(Duration::from_millis(100));
        }
        let more = chat.chat().more;
        println!("{model}: {more:?}");
        assert_eq!((more.can_ultracode, more.ultracode), (can, can));
        if can {
            chat.set_ultracode(false).unwrap();
            assert!(!chat.chat().more.ultracode);
        }
        chat.close();
    }
    std::fs::remove_dir_all(dir).unwrap();
}
