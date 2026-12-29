//! An MCP tool's app in the conversation.

use super::*;

fn chat() -> Conversation {
    Conversation::new("Codex")
}

fn at(chat: &mut Conversation, seq: u64, event: ChatEvent) {
    chat.apply(&Event {
        seq,
        at_ms: seq as i64 * 1_000,
        turn: 1,
        event,
    });
}

fn tool(id: &str, name: &str, title: &str) -> ChatEvent {
    ChatEvent::Tool(Tool {
        id: id.into(),
        title: title.into(),
        kind: "other".into(),
        status: ToolStatus::Running,
        name: name.into(),
        files: Vec::new(),
        changes: Vec::new(),
        parent: None,
        input: None,
    })
}

fn app(call: &str) -> ChatEvent {
    ChatEvent::App {
        page: uuid::Uuid::from_u128(1 << 100),
        call: call.into(),
        service: "maps".into(),
        title: "route".into(),
        input: serde_json::json!({"from": "a"}),
        result: serde_json::json!({"ok": true}),
    }
}

/// What the conversation has, in order: steps by id, and page blocks.
fn order(chat: &Conversation) -> Vec<String> {
    let mut out = Vec::new();
    for line in chat.lines(&HashSet::new(), true) {
        match line {
            Line::Run { steps, .. } => {
                out.extend(steps.into_iter().map(|step| format!("step:{}", step.id)))
            }
            Line::Step { step, .. } => out.push(format!("step:{}", step.id)),
            Line::Card {
                card: ChatCard::Page(page),
                ..
            } => out.push(format!("page:{}:{}", page.title, page.app.is_some())),
            _ => {}
        }
    }
    out
}

#[test]
fn an_app_stands_under_its_tool_and_before_the_next_one() {
    let mut chat = chat();
    at(&mut chat, 1, tool("c1", "mcp__maps__route", "maps · route"));
    at(&mut chat, 2, app("c1"));
    at(&mut chat, 3, tool("c2", "Bash", "ls"));
    let seen = order(&chat);
    let page = seen
        .iter()
        .position(|row| row.starts_with("page:"))
        .expect("a page block");
    assert_eq!(seen[page], "page:maps · route:true");
    assert!(seen[..page].iter().any(|row| row == "step:tool:c1"));
    assert!(seen[page + 1..].iter().any(|row| row == "step:tool:c2"));
}

#[test]
fn a_tool_without_an_app_is_unchanged() {
    let mut chat = chat();
    at(&mut chat, 1, tool("c1", "Bash", "ls"));
    let seen = order(&chat);
    assert!(seen.iter().any(|row| row == "step:tool:c1"));
    assert!(!seen.iter().any(|row| row.starts_with("page:")), "{seen:?}");
}

#[test]
fn an_app_read_late_goes_under_its_step_and_leaves_the_reply_whole() {
    let mut chat = chat();
    let words = |text: &str| ChatEvent::Text { reply: "r1".into(), text: text.into() };
    at(&mut chat, 1, tool("c1", "mcp__maps__route", "maps · route"));
    at(&mut chat, 2, words("It is "));
    at(&mut chat, 3, app("c1"));
    at(&mut chat, 4, words("near."));
    let lines = chat.lines(&HashSet::new(), true);
    let page = lines.iter().position(|line| matches!(line, Line::Card { card: ChatCard::Page(_), .. }));
    let replies: Vec<_> = lines.iter().enumerate().filter(|(_, line)| matches!(line, Line::Reply { .. })).collect();
    assert_eq!(replies.len(), 1, "one reply, not cut in two");
    assert!(page.expect("the app") < replies[0].0);
}

#[test]
fn each_call_has_a_block_of_its_own() {
    let mut chat = chat();
    for (seq, call) in [(1, "c1"), (3, "c2")] {
        at(&mut chat, seq, tool(call, "mcp__maps__route", "maps · route"));
        at(&mut chat, seq + 1, app(call));
    }
    let pages = chat.pages();
    assert_eq!(pages.len(), 2);
    assert_ne!(pages[0].id, pages[1].id);
    let read = |at: usize| pages[at].app.as_ref().map(|app| app.page);
    assert_eq!(read(0), read(1), "one page is kept for both");
}

#[test]
fn an_app_without_its_step_is_not_shown() {
    let mut chat = chat();
    at(&mut chat, 1, tool("a1", "Agent", "Look around"));
    let ChatEvent::Tool(inner) = tool("c1", "mcp__maps__route", "maps · route") else { unreachable!() };
    at(&mut chat, 2, ChatEvent::Tool(Tool { parent: Some("a1".into()), ..inner }));
    at(&mut chat, 3, app("c1"));
    at(&mut chat, 4, app("gone"));
    assert!(chat.pages().is_empty());
}
