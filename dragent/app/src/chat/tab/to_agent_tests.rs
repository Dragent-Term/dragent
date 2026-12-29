use std::collections::HashSet;
use std::sync::Arc;

use dragent_host::chat::{to_subagent, ChatEvent, ChatRequest, ChatState, Tool, ToolStatus, TurnEnd, Waiting};
use uuid::Uuid;

use super::super::state::{ChatTab, News, Order, Page};
use super::super::tests::{chat, entry, reply, you};
use super::*;
use crate::chat::layout::Line;

fn task() -> ChatEvent {
    ChatEvent::Tool(Tool {
        id: "a1".into(),
        title: String::new(),
        kind: "think".into(),
        status: ToolStatus::Running,
        name: "Task".into(),
        files: Vec::new(),
        changes: Vec::new(),
        parent: None,
        input: Some(serde_json::json!({"description": "Look around", "prompt": "Find the bug"})),
    })
}

fn opened(state: ChatState) -> ChatTab {
    let said = ChatEvent::SubagentText { call: "a1".into(), text: "It is in the login.".into() };
    let ended = ChatEvent::TurnEnded { end: TurnEnd::Finished };
    let entries = vec![entry(1, 1, you(1, "Go")), entry(2, 1, task()), entry(3, 1, said), entry(4, 1, reply("r", "Found it.")), entry(5, 1, ended)];
    let mut tab = ChatTab::reopened(Uuid::from_u128(1), "claude", 0);
    tab.take(News::Chat(chat(state)));
    tab.take(News::Loaded(Page::new("claude", entries.into_iter().map(Arc::new).collect(), false)));
    tab.view_agent(Some("a1".into()));
    tab
}

fn on_page(tab: &ChatTab) -> Vec<String> {
    let lines = tab.shown().lines(&HashSet::new(), false);
    lines
        .iter()
        .filter_map(|line| match line {
            Line::You { text, .. } => Some(format!("you: {text}")),
            Line::Reply { text, .. } => Some(format!("it: {text}")),
            _ => None,
        })
        .collect()
}

#[test]
fn a_message_to_a_subagent_goes_through_the_agent_and_shows_on_its_page() {
    let mut tab = opened(ChatState::Idle);
    let text = message(tab.viewing().unwrap(), "claude", "claude", "Also the tests?");
    let orders = tab.send(Uuid::from_u128(9), text.clone(), Vec::new(), false, 0);
    let Some(Order::Ask(ChatRequest::Send { text: sent, .. })) = orders.first() else { panic!() };
    assert!(sent.contains("that same subagent") && to_subagent(sent).is_some());
    let before = ["you: Find the bug", "it: It is in the login."].map(str::to_string);
    assert_eq!(on_page(&tab), [&before[..], &["you: Also the tests?".to_string()]].concat());

    // Said once it is in the log, and answered there.
    let answer = ChatEvent::SubagentText { call: "a1".into(), text: "They pass.".into() };
    let entries = vec![entry(6, 2, you(9, &text)), entry(7, 2, answer)];
    tab.take(News::Entries(entries));
    let after = ["you: Also the tests?", "it: They pass."].map(str::to_string);
    assert_eq!(on_page(&tab), [before, after].concat());
    assert!(tab.viewing().unwrap().running());
    // The conversation says who it went to; it isn't a message to go back to.
    let told = tab.conversation().rows().iter().any(|row| {
        matches!(row, Entry::You { text, note: Some(crate::chat::layout::YouNote::ToAgent { call, title, .. }), .. }
            if text == "Also the tests?" && call == "a1" && title == "Look around")
    });
    assert!(told);
    assert_eq!(tab.said(), ["Go"]);
}

#[test]
fn one_that_waits_shows_in_the_persons_words_in_both_places() {
    let mut tab = opened(ChatState::Working);
    let text = message(tab.viewing().unwrap(), "claude", "claude", "Also the tests?");
    let mut busy = chat(ChatState::Working);
    busy.waiting = vec![Waiting { id: Uuid::from_u128(9), text, files: Vec::new(), from: None }];
    tab.take(News::Chat(busy));
    assert_eq!(on_page(&tab).last().unwrap(), "you: Also the tests?");
    assert_eq!(tab.chat_for_box().unwrap().waiting[0].text, "Also the tests?");
}

#[test]
fn another_agents_subagent_is_told_of_not_reached() {
    let tab = opened(ChatState::Idle);
    let text = message(tab.viewing().unwrap(), "claude", "codex", "Go on");
    assert!(text.contains("Start a subagent of your own"));
    assert!(text.contains("Find the bug") && text.contains("It is in the login."));
}
