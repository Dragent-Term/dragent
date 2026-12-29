//! A real chat with an agent on this computer, over the protocol:
//! `DRAGENT_LIVE_AGENT=agy cargo test -p dragent_acp -- --ignored --nocapture any_real_agent`.

use crate::{Event, StopReason, Update};
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// Hear a turn out, allowing what it asks for. Its words, and how often it
/// asked.
fn hear(agent: &dyn crate::ChatDriver, events: &Receiver<Event>, turn: u64) -> (String, usize) {
    let (mut words, mut asked) = (String::new(), 0);
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match events.recv_timeout(left).expect("the turn never ended") {
            Event::Update { update: Update::AgentText { text, .. }, .. } => words.push_str(&text),
            Event::Update { update, .. } => println!("{update:?}"),
            Event::Permission(request) => {
                println!("asks: {} ({}) {:?}", request.tool.title, request.tool.kind, request.options);
                asked += 1;
                let allow = request.options.iter().find(|option| option.kind == "allow_once").unwrap();
                agent.answer_permission(&request.request, Some(&allow.id)).unwrap();
            }
            Event::TurnEnded { turn: ended, result, .. } => {
                assert_eq!((ended, result), (turn, Ok(StopReason::EndTurn)));
                return (words, asked);
            }
            Event::Exited => panic!("it exited: {:?}", agent.error_output()),
            other => println!("{other:?}"),
        }
    }
}

#[test]
#[ignore]
fn any_real_agent_asks_first_and_goes_on_later() {
    let id = std::env::var("DRAGENT_LIVE_AGENT").unwrap_or_else(|_| "agy".into());
    let known = crate::agents::chat_agent(&id).expect("a chat agent");
    let dir = std::env::temp_dir().join(format!("dragent-live-{id}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let start = || {
        let agent = crate::start_chat(&id, Path::new(known.program), &[], &dir, &[], Vec::new()).unwrap();
        let events = agent.take_events().unwrap();
        (agent, events)
    };

    let (agent, events) = start();
    let session = agent.open(&dir, None).unwrap();
    let options = session.options;
    println!("models {:?}\nefforts {:?}\naccess {:?}", options.model, options.effort, options.mode);
    let access = options.mode.expect("access levels").via;
    if let Some(effort) = &options.effort {
        agent.set_option(&session.id, &effort.via, &effort.choices[0].id).unwrap();
    }
    agent.set_option(&session.id, &access, "ask").unwrap();
    agent.send(&session.id, 1, "Run the shell command: echo hi > one.txt . Remember the word walnut. Then say done.", &[]).unwrap();
    let (words, asked) = hear(&*agent, &events, 1);
    println!("said {words:?}");
    assert!(asked > 0 && dir.join("one.txt").exists(), "asked {asked} times");

    agent.set_option(&session.id, &access, "full").unwrap();
    agent.send(&session.id, 2, "Run the shell command: echo hi > two.txt . Then say done.", &[]).unwrap();
    let (_, asked) = hear(&*agent, &events, 2);
    assert!(asked == 0 && dir.join("two.txt").exists(), "asked {asked} times");
    agent.shutdown();

    let (agent, events) = start();
    let again = agent.open(&dir, Some(&session.id)).unwrap();
    assert_eq!(again.id, session.id);
    agent.send(&session.id, 1, "Which word did I ask you to remember? Reply with the word only.", &[]).unwrap();
    let (words, _) = hear(&*agent, &events, 1);
    assert!(words.to_lowercase().contains("walnut"), "{words:?}");

    agent.send(&session.id, 2, "Write a 2000 word essay about walnuts.", &[]).unwrap();
    std::thread::sleep(Duration::from_secs(4));
    agent.cancel(&session.id).unwrap();
    let ended = loop {
        if let Event::TurnEnded { result, .. } = events.recv_timeout(Duration::from_secs(20)).unwrap() {
            break result;
        }
    };
    assert_eq!(ended, Ok(StopReason::Cancelled));
    agent.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
