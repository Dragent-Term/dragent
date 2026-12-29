//! Fast mode and snoozing, from the app's side.

use super::*;

fn changed_fast(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match &entry.event {
            ChatEvent::Changed { what, value } if what == "fast" => Some(value.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn fast_mode_is_kept_applied_and_reported() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    let now = rig.chat(chat);
    assert!(now.more.can_go_fast, "the agent said it can: {now:?}");

    rig.done(ChatRequest::SetFast { chat, fast: true });
    assert!(rig.chat(chat).more.fast);
    assert_eq!(changed_fast(&rig.entries(chat)), vec!["on"]);
    assert_eq!(rig.agent_heard("fast"), vec!["fast true"]);

    // The next turn on the same agent doesn't ask again.
    rig.send(chat, "two");
    rig.wait_ends(chat, 2);
    assert_eq!(rig.agent_heard("fast"), vec!["fast true"]);

    // A cooldown reported by the agent turns the record off.
    rig.send(chat, "cool");
    rig.wait_ends(chat, 3);
    let now = rig.chat(chat);
    assert!(now.more.can_go_fast && !now.more.fast, "{now:?}");

    // Back on, then the service goes away: the next agent is asked again.
    rig.done(ChatRequest::SetFast { chat, fast: true });
    let killed = rig.service_pid();
    kill(killed);
    wait_for("a new service", || {
        let _ = rig.chat(chat);
        rig.service().is_some_and(|service| service.pid != killed)
    });
    rig.send(chat, "three");
    rig.wait_ends(chat, 4);
    assert_eq!(
        rig.agent_heard("fast"),
        vec!["fast true", "fast true", "fast true"]
    );
    assert_eq!(changed_fast(&rig.entries(chat)), vec!["on", "on"]);

    rig.done(ChatRequest::SetFast { chat, fast: false });
    assert!(!rig.chat(chat).more.fast);
    assert_eq!(changed_fast(&rig.entries(chat)), vec!["on", "on", "off"]);
}

#[test]
fn fast_mode_is_refused_when_the_agent_cant() {
    let rig = Rig::new();
    rig.touch("no-fast");
    let chat = rig.new_chat();
    rig.send(chat, "one");
    rig.wait_ends(chat, 1);
    assert!(!rig.chat(chat).more.can_go_fast);
    assert_eq!(
        rig.ask(ChatRequest::SetFast { chat, fast: true }),
        Err("This agent can't work faster with the model it has.".into())
    );
    assert!(!rig.chat(chat).more.fast);
    assert_eq!(changed_fast(&rig.entries(chat)), Vec::<String>::new());
}

fn snooze(rig: &Rig, chat: Uuid, until_ms: i64) -> Result<(), String> {
    match rig.ask(ChatRequest::Snooze {
        chat,
        until_ms: Some(until_ms),
    }) {
        Ok(ChatAnswer::Done) => Ok(()),
        Ok(other) => panic!("{other:?}"),
        Err(error) => Err(error),
    }
}

#[test]
fn snoozing_refuses_the_past_and_more_than_a_year() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let now = now_ms_of(&rig, chat);
    assert!(snooze(&rig, chat, now - 1000).is_err());
    assert!(snooze(&rig, chat, now + 367 * 24 * 60 * 60 * 1000).is_err());
    snooze(&rig, chat, now + 3_600_000).unwrap();
    assert_eq!(rig.chat(chat).more.snoozed_until_ms, Some(now + 3_600_000));
    rig.done(ChatRequest::Snooze {
        chat,
        until_ms: None,
    });
    assert_eq!(rig.chat(chat).more.snoozed_until_ms, None);
}

fn now_ms_of(_rig: &Rig, _chat: Uuid) -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

#[test]
fn a_snoozed_chat_wakes_by_itself() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    snooze(&rig, chat, now_ms_of(&rig, chat) + 1_500).unwrap();
    wait_for("the wake", || {
        rig.chat(chat).more.snoozed_until_ms.is_none()
    });
    let notices: Vec<String> = rig
        .entries(chat)
        .iter()
        .filter_map(|entry| match &entry.event {
            ChatEvent::Notice { text } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(notices, vec![SNOOZED_BACK.to_string()]);
}

#[test]
fn sending_and_a_question_and_an_end_each_bring_a_snoozed_chat_back() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let in_an_hour = |rig: &Rig| now_ms_of(rig, chat) + 3_600_000;

    snooze(&rig, chat, in_an_hour(&rig)).unwrap();
    rig.send(chat, "hello");
    assert_eq!(
        rig.chat(chat).more.snoozed_until_ms,
        None,
        "sending ends it"
    );
    rig.wait_ends(chat, 1);

    rig.send(chat, "ready\nwait go\nask rm");
    wait_for("the turn", || said(&rig.entries(chat)).ends_with("ready"));
    snooze(&rig, chat, in_an_hour(&rig)).unwrap();
    rig.touch("go");
    rig.wait_state(chat, ChatState::NeedsYou);
    assert_eq!(
        rig.chat(chat).more.snoozed_until_ms,
        None,
        "a question ends it"
    );

    rig.send(chat, "again\nwait went\ndone");
    // The question above is still open; answer it so this turn can run.
    let question = rig
        .entries(chat)
        .iter()
        .rev()
        .find_map(|entry| match &entry.event {
            ChatEvent::Asked(question) => Some(question.id.clone()),
            _ => None,
        })
        .expect("a question");
    rig.done(ChatRequest::Answer {
        chat,
        question,
        choice: "allow_once".into(),
    });
    wait_for("the question answered turn", || {
        said(&rig.entries(chat)).contains("answered")
    });
    wait_for("the turn waiting", || rig.agent_heard("send").len() >= 2);
    snooze(&rig, chat, in_an_hour(&rig)).unwrap();
    rig.touch("went");
    rig.wait_ends(chat, 3);
    assert_eq!(
        rig.chat(chat).more.snoozed_until_ms,
        None,
        "a turn that ended ends it"
    );
}
