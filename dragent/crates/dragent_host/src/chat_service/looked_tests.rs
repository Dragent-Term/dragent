//! What is unread and what is Done, from the app's side.

use super::*;
use crate::conversations::{merged, Mark};

fn mark(rig: &Rig, chat: Uuid) -> Mark {
    let chat = rig.chat(chat);
    let now = chat.updated_at_ms;
    merged(&[chat], Vec::new(), now)[0].mark
}

fn seen(rig: &Rig, chat: Uuid, seq: u64) {
    rig.done(ChatRequest::MarkSeen { chat, seq });
}

fn done(rig: &Rig, chat: Uuid, done: bool) {
    rig.done(ChatRequest::SetDone { chat, done });
}

/// Finish a turn and return the entry it ended with.
fn turn(rig: &Rig, chat: Uuid, text: &str, ends: usize) -> u64 {
    rig.send(chat, text);
    rig.wait_ends(chat, ends);
    let entries = rig.entries(chat);
    let end = entries
        .iter()
        .rev()
        .find(|entry| matches!(entry.event, ChatEvent::TurnEnded { .. }));
    end.unwrap().seq
}

#[test]
fn what_was_seen_never_goes_back_and_isnt_use_of_the_chat() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let end = turn(&rig, chat, "hello", 1);
    let before = rig.wait_state(chat, ChatState::Idle);
    assert_eq!(
        (before.more.ended_seq, before.more.ended_badly),
        (Some(end), false)
    );
    assert_eq!(before.more.seen_seq, None);
    assert_eq!(mark(&rig, chat), Mark::Unread);

    // Someone else watching hears of it.
    let heard: Arc<Mutex<Vec<Chat>>> = Arc::default();
    let (client, follow, news) = (rig.client(), ChatFollow::new(), heard.clone());
    let following = {
        let follow = follow.clone();
        std::thread::spawn(move || {
            let _ = client.follow_chat(chat, 0, &follow, |told| {
                if let ChatNews::Chat(chat) = told {
                    news.lock().unwrap().push(chat);
                }
            });
        })
    };
    wait_for("the first record", || !heard.lock().unwrap().is_empty());

    seen(&rig, chat, end - 1);
    assert_eq!(mark(&rig, chat), Mark::Unread, "its end wasn't seen yet");
    seen(&rig, chat, 1_000_000);
    let newest = rig.entries(chat).last().unwrap().seq;
    assert_eq!(
        rig.chat(chat).more.seen_seq,
        Some(newest),
        "never past the newest entry"
    );
    wait_for("the news", || {
        heard.lock().unwrap().last().unwrap().more.seen_seq == Some(newest)
    });
    let told = heard.lock().unwrap().len();
    seen(&rig, chat, 1);
    seen(&rig, chat, newest);
    assert_eq!(rig.chat(chat).more.seen_seq, Some(newest), "never back");

    done(&rig, chat, true);
    wait_for("the news", || {
        heard
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .more
            .done_at_ms
            .is_some()
    });
    assert_eq!(
        heard.lock().unwrap().len(),
        told + 1,
        "nothing is said when nothing moved"
    );
    let after = rig.chat(chat);
    assert_eq!(
        after.updated_at_ms, before.updated_at_ms,
        "looking isn't use"
    );
    follow.stop();
    following.join().unwrap();

    kill(rig.service_pid());
    let restarted = rig.chat(chat);
    assert_eq!(
        (
            restarted.more.seen_seq,
            restarted.more.done_at_ms,
            restarted.updated_at_ms
        ),
        (Some(newest), after.more.done_at_ms, before.updated_at_ms),
        "a restart keeps them"
    );
    assert_eq!(mark(&rig, chat), Mark::Quiet);
}

#[test]
fn a_message_or_a_question_brings_a_chat_back_from_done() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    turn(&rig, chat, "hello", 1);
    rig.wait_state(chat, ChatState::Idle);
    done(&rig, chat, true);
    done(&rig, chat, false);
    let back = rig.chat(chat).more;
    assert!(back.done_at_ms.is_none() && back.kept_at_ms.is_some());

    done(&rig, chat, true);
    rig.send(chat, "ready\nwait go\nask rm");
    assert_eq!(rig.chat(chat).more.done_at_ms, None, "a message");
    wait_for("the turn", || said(&rig.entries(chat)).ends_with("ready"));
    done(&rig, chat, true);
    rig.touch("go");
    rig.wait_state(chat, ChatState::NeedsYou);
    assert_eq!(rig.chat(chat).more.done_at_ms, None, "a question");
    assert_eq!(mark(&rig, chat), Mark::NeedsYou);
}

#[test]
fn a_turn_cut_off_is_a_failure_to_look_at_and_a_stopped_one_is_nothing() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    rig.send(chat, "ready\nwait never");
    wait_for("the turn", || said(&rig.entries(chat)).ends_with("ready"));
    assert_eq!(mark(&rig, chat), Mark::Working);
    rig.done(ChatRequest::Stop { chat });
    assert_eq!(rig.wait_ends(chat, 1), [TurnEnd::Stopped]);
    let stopped = rig.wait_state(chat, ChatState::Idle).more;
    assert_eq!(stopped.seen_seq, stopped.ended_seq);
    assert!(stopped.ended_seq.is_some() && !stopped.ended_badly);
    assert_eq!(mark(&rig, chat), Mark::Quiet);

    rig.send(chat, "die");
    rig.wait_state(chat, ChatState::Interrupted);
    assert_eq!(mark(&rig, chat), Mark::Failed);
    seen(&rig, chat, u64::MAX);
    assert_eq!(mark(&rig, chat), Mark::Quiet);

    // The service itself goes away in the middle of a turn.
    rig.send(chat, "steady\nwait never");
    wait_for("the turn", || said(&rig.entries(chat)).ends_with("steady"));
    kill(rig.service_pid());
    let cut = rig.wait_state(chat, ChatState::Interrupted).more;
    assert!(cut.ended_badly && cut.ended_seq > cut.seen_seq, "{cut:?}");
    assert_eq!(mark(&rig, chat), Mark::Failed);
}

#[test]
fn chats_made_from_one_start_seen_and_not_done() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    turn(&rig, chat, "hello", 1);
    rig.wait_state(chat, ChatState::Idle);
    done(&rig, chat, true);
    for request in [
        ChatRequest::Branch { chat, turn: 1 },
        ChatRequest::Side { chat },
    ] {
        let Ok(ChatAnswer::Chat(copy)) = rig.ask(request) else {
            panic!()
        };
        assert_eq!(
            (
                copy.more.ended_seq,
                copy.more.seen_seq,
                copy.more.done_at_ms,
                copy.more.kept_at_ms
            ),
            (None, None, None, None)
        );
    }
    rig.done(ChatRequest::HandOver {
        chat,
        to: Successor {
            agent: "codex".into(),
            account: "system".into(),
            model: None,
            effort: None,
        },
    });
    assert_eq!(rig.chat(chat).more.done_at_ms, None);
    assert_eq!(mark(&rig, chat), Mark::Quiet);
}

#[test]
fn a_chat_saved_before_this_was_kept_is_already_seen() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    turn(&rig, chat, "hello", 1);
    rig.wait_state(chat, ChatState::Idle);
    kill(rig.service_pid());
    let record = rig.folder(chat).join("chat.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    fn forget(value: &mut serde_json::Value) {
        if let Some(object) = value.as_object_mut() {
            for key in [
                "ended_seq",
                "ended_badly",
                "seen_seq",
                "done_at_ms",
                "kept_at_ms",
            ] {
                object.remove(key);
            }
            object.values_mut().for_each(forget);
        }
    }
    forget(&mut saved);
    assert!(!saved.to_string().contains("ended_seq"));
    std::fs::write(&record, saved.to_string()).unwrap();
    assert_eq!(rig.chat(chat).more.ended_seq, None);
    assert_eq!(mark(&rig, chat), Mark::Quiet);
}

#[test]
fn a_request_the_service_doesnt_know_is_refused_and_the_next_one_answered() {
    let rig = Rig::new();
    let chat = rig.new_chat();
    let service = rig.service().unwrap();
    let ask = |request| wire::ask(&service, wire::Ask::Chat(request), Duration::from_secs(10));
    let refused = ask(serde_json::json!({"do": "from_the_future", "chat": chat})).unwrap_err();
    assert!(
        refused.starts_with("The chat service doesn't know this request"),
        "{refused}"
    );
    assert!(ask(serde_json::to_value(ChatRequest::List).unwrap()).is_ok());

    // The host in front of it.
    let raw = std::fs::read(rig.dir.join("host-v1.json")).unwrap();
    let host: ServiceEndpoint = serde_json::from_slice(&raw).unwrap();
    let ask = |token: &str| {
        let stream = Stream::connect(&host.address(), Duration::from_secs(5)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let envelope = serde_json::json!({
            "version": PROTOCOL_VERSION, "token": token, "client_id": "newer",
            "request": {"Chat": {"do": "from_the_future", "chat": chat}},
        });
        write_message(&mut &stream, &envelope).unwrap();
        read_message::<ResponseEnvelope>(&mut &stream)
    };
    assert_eq!(
        ask(&host.token).unwrap().result.unwrap_err(),
        crate::protocol::TOO_OLD
    );
    assert!(ask("wrong").is_err(), "only for those let in");
}
