use std::sync::Arc;

use dragent_host::chat::{Chat, ChatEvent, ChatState, Field, FieldOption, Form, Tool, ToolStatus};

use super::super::state::{News, Page};
use super::super::tests::entry;
use super::*;

fn chat(events: Vec<ChatEvent>) -> ChatTab {
    let entries = events.into_iter().enumerate();
    let entries = entries.map(|(at, event)| Arc::new(entry(at as u64 + 1, 1, event))).collect();
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", 0);
    tab.take(News::Chat(super::super::tests::chat(ChatState::Working)));
    tab.take(News::Loaded(Page::new("claude", entries, false)));
    tab
}

fn tool(id: &str) -> Tool {
    Tool {
        id: id.into(),
        title: "cargo test".into(),
        kind: "execute".into(),
        status: ToolStatus::Running,
        name: "Bash".into(),
        files: Vec::new(),
        changes: Vec::new(),
        parent: None,
        input: Some(json!({"command": "cargo test"})),
    }
}

fn choices() -> Vec<Choice> {
    let choice = |id: &str, kind: &str| Choice { id: id.into(), name: id.into(), kind: kind.into() };
    vec![choice("always", "allow_always"), choice("yes", "allow_once"), choice("no", "reject_once")]
}

#[test]
fn a_phone_gets_the_conversation_and_what_waits_for_an_answer() {
    let asked = Question { id: "q".into(), tool: Some(tool("t")), choices: choices(), form: None };
    let chat = chat(vec![
        ChatEvent::You { id: Uuid::from_u128(1), text: "Run the tests".into(), files: Vec::new(), steered: false, from: None },
        ChatEvent::TurnStarted,
        ChatEvent::Text { reply: "r".into(), text: "On it.".into() },
        ChatEvent::Tool(tool("t")),
        ChatEvent::Asked(asked.clone()),
    ]);
    let sent = snapshot(&chat);
    let kinds: Vec<&str> = sent.rows.iter().filter_map(|row| row.value["kind"].as_str()).collect();
    assert!(kinds.starts_with(&["user_query", "agent_message"]), "{kinds:?}");
    assert_eq!(kinds.last(), Some(&"approval"));
    let ids: HashSet<u64> = sent.rows.iter().map(|row| row.id).collect();
    assert_eq!(ids.len(), sent.rows.len());
    assert!(ids.iter().all(|id| *id < 1 << 53), "a phone can't hold more");

    let card = &sent.rows.last().unwrap().value;
    assert_eq!(card["command"], "cargo test");
    let name = Uuid::parse_str(card["ref"].as_str().unwrap()).unwrap();
    let (found, _) = question_named(&chat, name).unwrap();
    assert_eq!(found.id, "q");
    assert_eq!(choice(found, &["allow_once", "allow_always"]).unwrap().id, "yes");
    assert_eq!(choice(found, &["reject_once", "reject_always"]).unwrap().id, "no");
    assert!(question_named(&chat, Uuid::from_u128(9)).is_none());
}

#[test]
fn a_form_is_asked_one_part_at_a_time_and_a_password_never_goes_to_the_phone() {
    let option = |label: &str| FieldOption { value: label.into(), label: label.into(), about: String::new() };
    let colour = Field {
        id: "colour".into(),
        title: "Colour".into(),
        question: "Which one?".into(),
        options: vec![option("Red"), option("Blue")],
        required: true,
        ..Field::default()
    };
    let key = Field { id: "key".into(), question: "The key?".into(), secret: true, required: true, ..Field::default() };
    let form = Form { fields: vec![colour, key], ..Form::default() };
    let question = Question { id: "q".into(), tool: None, choices: Vec::new(), form: Some(form) };
    let mut chat = chat(vec![ChatEvent::TurnStarted, ChatEvent::Asked(question)]);
    let last = |chat: &ChatTab| snapshot(chat).rows.last().unwrap().value.clone();
    let first = last(&chat);
    assert_eq!((first["kind"].as_str(), first["index"].as_u64(), first["count"].as_u64()), (Some("question"), Some(0), Some(2)));
    assert_eq!(first["options"], json!(["Red", "Blue"]));
    assert_eq!(first["custom"], false);
    chat.fill(|form, filling| {
        filling.pick(form, 1);
        filling.at = 1;
        filling.write(form, "sk-secret");
    });
    let second = last(&chat);
    assert_eq!(second["kind"], "system_note");
    assert!(!second.to_string().contains("sk-secret"));
}

#[test]
fn what_waits_its_turn_can_be_taken_back_from_the_phone() {
    let id = Uuid::from_u128(7);
    let mut held = chat(vec![ChatEvent::TurnStarted]);
    held.change_waiting(|chat: &mut Chat| {
        chat.waiting.push(Waiting { id, text: "And the docs".into(), files: Vec::new(), from: None })
    });
    let sent = snapshot(&held);
    let row = &sent.rows.last().unwrap().value;
    assert_eq!((row["kind"].as_str(), row["ref"].as_str()), (Some("queued"), Some(id.to_string().as_str())));
}

#[test]
fn a_failure_with_nothing_more_to_say_is_still_a_failure_on_the_phone() {
    let stopped = |can_continue| ChatCard::Stopped {
        title: "Claude Code needs you to sign in".into(),
        detail: String::new(),
        can_continue,
    };
    let chat = chat(Vec::new());
    assert_eq!(card(&stopped(false), &chat)["kind"], "error");
    assert_eq!(card(&stopped(true), &chat)["kind"], "turn_end");
}
