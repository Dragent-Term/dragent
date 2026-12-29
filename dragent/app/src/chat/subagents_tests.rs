use serde_json::json;

use super::*;
use crate::chat::layout::Entry;

fn log(events: Vec<ChatEvent>) -> Conversation {
    let entries: Vec<Event> = events
        .into_iter()
        .enumerate()
        .map(|(at, event)| Event { seq: at as u64 + 1, at_ms: at as i64 * 1_000, turn: 1, event })
        .collect();
    Conversation::from_entries("Claude Code", &entries)
}

fn tool(id: &str, name: &str, parent: Option<&str>, input: serde_json::Value) -> ChatEvent {
    ChatEvent::Tool(Tool {
        id: id.into(),
        title: String::new(),
        kind: if name == "Task" { "think" } else { "read" }.into(),
        status: ToolStatus::Running,
        name: name.into(),
        files: Vec::new(),
        changes: Vec::new(),
        parent: parent.map(str::to_string),
        input: Some(input),
    })
}

fn task(id: &str, parent: Option<&str>) -> ChatEvent {
    let input = json!({"description": "Look around", "prompt": "Find the bug", "subagent_type": "Explore"});
    tool(id, "Task", parent, input)
}

fn job(id: &str, call: &str, background: bool, state: JobState) -> ChatEvent {
    ChatEvent::Job(Job {
        id: id.into(),
        call: Some(call.into()),
        kind: JobKind::Agent,
        title: "Look around".into(),
        doing: Some("Reading".into()),
        role: None,
        model: Some("Haiku 5.5".into()),
        tokens: 10,
        steps: 1,
        background,
        state,
        started_ms: 0,
        ended_ms: None,
        summary: None,
        phases: Vec::new(),
    })
}

fn said(call: &str, text: &str) -> ChatEvent {
    ChatEvent::SubagentText { call: call.into(), text: text.into() }
}

fn rows(agent: &Subagent) -> Vec<String> {
    let rows = agent.conversation().rows().iter().map(|row| match row {
        Entry::You { text, .. } => format!("you:{text}"),
        Entry::Reply { text, .. } => format!("reply:{text}"),
        Entry::Step { step, .. } => format!("step:{}", step.id),
        Entry::Card { .. } => "card".into(),
        Entry::End { .. } => "end".into(),
        Entry::Woke { .. } => "woke".into(),
    });
    rows.collect()
}

#[test]
fn each_subagent_has_a_conversation_of_its_own() {
    let chat = log(vec![
        ChatEvent::TurnStarted,
        task("a", None),
        task("b", None),
        tool("r1", "Read", Some("a"), json!({"file_path": "x.rs"})),
        said("b", "Nothing here"),
        task("inner", Some("a")),
        tool("r2", "Read", Some("inner"), json!({"file_path": "y.rs"})),
        said("a", "Found it"),
        job("j", "a", false, JobState::Done),
    ]);
    let agents = chat.subagents();
    let a = agents.of_step("tool:a").unwrap();
    assert_eq!(rows(a), ["you:Find the bug", "step:tool:r1", "step:tool:inner", "reply:Found it", "end"]);
    assert_eq!((a.title.as_str(), a.about(), a.running()), ("Look around", vec!["Explore", "Haiku 5.5"], false));
    assert_eq!(rows(agents.get("b").unwrap()), ["you:Find the bug", "reply:Nothing here"]);
    assert!(agents.get("b").unwrap().running());
    assert_eq!(rows(agents.get("inner").unwrap()), ["you:Find the bug", "step:tool:r2"]);
    // The chat itself shows the two it started, and none of their words.
    let own = chat.rows().iter().filter(|row| matches!(row, Entry::Step { .. })).count();
    assert_eq!((own, chat.rows().len()), (2, 2));
}

#[test]
fn only_background_agents_outlive_the_turn() {
    let chat = log(vec![
        ChatEvent::TurnStarted,
        task("a", None),
        task("b", None),
        job("j", "b", true, JobState::Running),
        ChatEvent::TurnEnded { end: TurnEnd::Stopped },
        said("b", "Still at it"),
    ]);
    let agents = chat.subagents();
    assert!(!agents.get("a").unwrap().running());
    let b = agents.get("b").unwrap();
    assert!(b.running() && b.doing() == Some("Reading") && b.job() == Some("j"));
    assert_eq!(chat.background().len(), 1);
}

#[test]
fn an_agent_that_goes_on_later_continues_its_conversation() {
    let chat = log(vec![
        ChatEvent::TurnStarted,
        task("a", None),
        job("j", "a", true, JobState::Running),
        job("j", "a", true, JobState::Done),
        said("a", "Last words"),
        job("j", "a", true, JobState::Running),
        said("a", "And more"),
        job("j", "a", true, JobState::Failed),
    ]);
    let a = chat.subagents().get("a").unwrap();
    assert_eq!(rows(a), ["you:Find the bug", "end", "reply:Last words", "reply:And more", "card"]);
    assert_eq!(a.state(), JobState::Failed);
    assert!(chat.background().is_empty());
}

#[test]
fn a_chat_without_news_of_jobs_still_ends_its_agents() {
    let done = ChatEvent::ToolUpdate {
        id: "a".into(),
        title: None,
        status: Some(ToolStatus::Done),
        output: None,
        exit_code: None,
        changes: Vec::new(),
        images: Vec::new(),
    };
    let chat = log(vec![ChatEvent::TurnStarted, task("a", None), done]);
    assert_eq!(chat.subagents().get("a").unwrap().state(), JobState::Done);
}

#[test]
fn a_workflow_stands_where_its_tool_was_called() {
    let mut call = task("w", None);
    let ChatEvent::Tool(tool) = &mut call else { panic!() };
    tool.name = "Workflow".into();
    let mut news = job("j", "w", true, JobState::Running);
    let ChatEvent::Job(held) = &mut news else { panic!() };
    held.kind = JobKind::Workflow;
    let chat = log(vec![ChatEvent::TurnStarted, call, news]);
    let agents = chat.subagents();
    assert!(agents.of_step("tool:w").is_none(), "it has no conversation of its own");
    assert_eq!(agents.workflow_of("tool:w").map(|job| job.id.as_str()), Some("j"));
    assert!(agents.workflow_of("tool:other").is_none());
    assert_eq!(chat.background().len(), 1);
}

#[test]
fn subagents_stay_with_whoever_sent_them_out() {
    let over = |from: &str, to: &str| ChatEvent::HandedOver { from: from.into(), to: to.into(), more: None };
    let chat = log(vec![
        ChatEvent::TurnStarted,
        task("a", None),
        said("a", "Half way"),
        ChatEvent::TurnEnded { end: TurnEnd::Failed { reason: "The limit is reached".into() } },
        over("claude", "codex"),
        ChatEvent::TurnStarted,
        task("b", None),
        ChatEvent::TurnEnded { end: TurnEnd::Finished },
        over("codex", "opencode"),
        task("c", None),
    ]);
    let whose = |call: &str| chat.subagents().get(call).unwrap().whose("opencode").to_string();
    assert_eq!([whose("a"), whose("b"), whose("c")], ["claude", "codex", "opencode"]);
    let a = chat.subagents().get("a").unwrap();
    assert_eq!((a.state(), rows(a)), (JobState::Stopped, ["you:Find the bug", "reply:Half way", "card"].map(String::from).to_vec()));
}
