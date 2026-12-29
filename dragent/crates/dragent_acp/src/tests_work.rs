//! Subagents, background work, turns an agent begins itself, its questions
//! and its plans, in the shapes both agents were seen to write.

use std::time::Duration;

use serde_json::{json, Value};

use crate::tests_turns::*;
use crate::*;

fn question(tool: &str, input: Value) -> Value {
    json!({"type": "control_request", "request_id": "p1", "request": {"subtype": "can_use_tool", "tool_name": tool,
        "input": input, "tool_use_id": "c1", "requires_user_interaction": true}})
}

fn asked(events: &std::sync::mpsc::Receiver<Event>) -> PermissionRequest {
    loop {
        if let Event::Permission(request) = next(events) {
            return request;
        }
    }
}

fn last(seen: &Seen) -> Value {
    std::thread::sleep(Duration::from_millis(100));
    seen.lock().unwrap().last().cloned().unwrap()
}

#[test]
fn claude_going_on_after_background_work_is_a_turn_of_its_own() {
    let (claude, events, _) = claude(|text, id| match text {
        "answer" => Some(Vec::new()),
        "interrupt" => Some(vec![json!({"type": "result", "subtype": "error_during_execution", "is_error": true})]),
        "stop" => Some(vec![result_of(&[id]), reply("again")]),
        _ => Some(vec![
            reply("first"),
            result_of(&[id]),
            json!({"type": "system", "subtype": "task_notification", "task_id": "b1", "status": "completed", "summary": "It ended"}),
            reply("It finished."),
            json!({"type": "result", "subtype": "success", "origin": {"kind": "task-notification"}}),
        ]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let (_, turn, _) = until_end(&events);
    assert_eq!(turn, 1);
    let after = quiet(&events);
    let kinds: Vec<&str> = after
        .iter()
        .map(|e| match e {
            Event::OwnTurnStarted { .. } => "began",
            Event::OwnTurnEnded { result: Ok(StopReason::EndTurn), .. } => "ended",
            Event::Update { update: Update::Job(_), .. } => "job",
            Event::Update { update: Update::AgentText { .. }, .. } => "text",
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(kinds, ["job", "began", "text", "ended"]);

    // Stopping one reads as stopped, not as an error.
    claude.send("s", 2, "stop", &[]).unwrap();
    until_end(&events);
    quiet(&events);
    claude.cancel("s").unwrap();
    assert!(matches!(next(&events), Event::OwnTurnEnded { result: Ok(StopReason::Cancelled), .. }));
}

#[test]
fn claude_subagents_say_what_they_do_and_on_which_model() {
    let from_subagent = |content: Value| json!({"type": "assistant", "parent_tool_use_id": "c1", "message": {"id": "m", "model": "claude-haiku-5-5", "content": [content]}});
    let (claude, events, seen) = claude(move |text, id| match text {
        "answer" => Some(Vec::new()),
        _ => Some(vec![
            from_subagent(json!({"type": "tool_use", "id": "c2", "name": "Read", "input": {"file_path": "a"}})),
            from_subagent(json!({"type": "text", "text": "It says hello."})),
            result_of(&[id]),
        ]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let (before, _, _) = until_end(&events);
    let news = updates(&before);
    let models: Vec<&str> = news.iter().filter_map(|u| match u {
        Update::Job(job) => job.model.as_deref(),
        _ => None,
    }).collect();
    assert_eq!(models, ["Haiku 5.5"], "said once");
    assert!(news.contains(&Update::SubagentText { call: "c1".into(), text: "It says hello.".into() }));
    assert!(news.iter().any(|u| matches!(u, Update::ToolCall(c) if c.parent.as_deref() == Some("c1"))));
    assert!(!news.iter().any(|u| matches!(u, Update::AgentText { .. })), "not the agent's own words");

    claude.stop_job("s", "b7").unwrap();
    let stop = seen.lock().unwrap().iter().any(|m| m["request"] == json!({"subtype": "stop_task", "task_id": "b7"}));
    assert!(stop);
}

#[test]
fn claude_takes_answers_to_its_own_questions() {
    let input = json!({"questions": [{"question": "Which?", "header": "Pick", "multiSelect": false, "options": [{"label": "A", "description": ""}]}]});
    let sent = input.clone();
    let (claude, events, seen) = claude(move |text, _| match text {
        "answer" => Some(Vec::new()),
        _ => Some(vec![question("AskUserQuestion", sent.clone())]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let request = asked(&events);
    assert_eq!(request.form.unwrap().fields[0].options[0].label, "A");
    claude.answer_form(&request.request, Some(&Answers::from([("Which?".into(), vec!["A".into()])]))).unwrap();
    let answer = last(&seen)["response"]["response"].clone();
    assert_eq!((&answer["behavior"], &answer["updatedInput"]["answers"]), (&json!("allow"), &json!({"Which?": "A"})));
    assert_eq!(answer["updatedInput"]["questions"], input["questions"]);
}

#[test]
fn claude_a_plan_is_approved_with_or_without_edits_or_kept() {
    for (choice, behavior, mode) in [("allow", "allow", None), ("approve_edits", "allow", Some("acceptEdits")), ("keep_planning", "deny", None)] {
        let (claude, events, seen) = claude(|text, _| match text {
            "answer" => Some(Vec::new()),
            _ => Some(vec![question("ExitPlanMode", json!({"plan": "1. Do it"}))]),
        });
        claude.send("s", 1, "go", &[]).unwrap();
        let request = asked(&events);
        assert_eq!(request.options.len(), 3);
        claude.answer_permission(&request.request, Some(choice)).unwrap();
        let answer = last(&seen)["response"]["response"].clone();
        assert_eq!(answer["behavior"], behavior, "{choice}");
        assert_eq!(answer.pointer("/updatedPermissions/0/mode").and_then(Value::as_str), mode, "{choice}");
        assert!(answer.get("interrupt").is_none(), "it goes on planning");
    }
}

#[test]
fn claude_a_server_that_wants_a_page_opened_is_answered_in_its_words() {
    let (claude, events, seen) = claude(|text, _| match text {
        "answer" => Some(Vec::new()),
        _ => Some(vec![json!({"type": "control_request", "request_id": "e1", "request": {"subtype": "elicitation",
            "mcp_server_name": "Linear", "message": "Sign in", "mode": "url", "url": "https://linear.app/x"}})]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let request = asked(&events);
    let form = request.form.unwrap();
    assert_eq!((form.from.as_deref(), form.url.as_deref()), (Some("Linear"), Some("https://linear.app/x")));
    claude.answer_form(&request.request, None).unwrap();
    assert_eq!(last(&seen)["response"]["response"], json!({"action": "decline"}));
}

#[test]
fn codex_subagents_have_their_own_words_and_can_be_stopped() {
    let started = |thread: &str| json!({"method": "turn/started", "params": {"threadId": thread, "turn": {"id": "k1"}}});
    let (codex, events, seen) = codex(move |_, _| {
        Some(vec![
            item("item/started", "t1", json!({"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "prompt": "Look", "receiverThreadIds": ["t9"], "status": "inProgress"})),
            started("t9"),
            item("item/started", "t9", json!({"type": "commandExecution", "id": "c2", "command": "/bin/zsh -lc ls", "status": "inProgress"})),
            item("item/completed", "t9", json!({"type": "agentMessage", "id": "m1", "text": "Two files."})),
        ])
    });
    codex.send("t1", 1, "go", &[]).unwrap();
    let news = updates(&quiet(&events));
    assert!(news.contains(&Update::SubagentText { call: "c1".into(), text: "Two files.".into() }));
    assert!(news.iter().any(|u| matches!(u, Update::Job(job) if job.doing.as_deref() == Some("ls") && job.id.as_deref() == Some("t9"))));
    codex.stop_job("t1", "t9").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(sent(&seen, "turn/interrupt"), [json!({"threadId": "t9", "turnId": "k1"})]);
    assert!(codex.stop_job("t1", "t8").is_err());
}

#[test]
fn codex_stop_ends_the_commands_of_that_turn_only() {
    let command = |method: &str, id: &str, turn: &str, process: &str| {
        json!({"method": method, "params": {"threadId": "t1", "turnId": turn,
            "item": {"type": "commandExecution", "id": id, "command": "x", "processId": process, "status": "inProgress"}}})
    };
    let (codex, events, seen) = codex(move |_, _| {
        Some(vec![
            json!({"method": "turn/started", "params": {"threadId": "t1", "turn": {"id": "u1"}}}),
            command("item/started", "server", "u0", "10"),
            command("item/started", "over", "u1", "11"),
            command("item/completed", "over", "u1", "11"),
            command("item/started", "now", "u1", "12"),
        ])
    });
    codex.send("t1", 1, "go", &[]).unwrap();
    quiet(&events);
    codex.cancel("t1").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(sent(&seen, "turn/interrupt").len(), 1);
    let ended = sent(&seen, "thread/backgroundTerminals/terminate");
    assert_eq!(ended, [json!({"threadId": "t1", "processId": "12"})]);
}

#[test]
fn codex_asks_questions_and_for_wider_limits() {
    let (codex, events, seen) = codex(|_, _| {
        Some(vec![
            json!({"id": 41, "method": "item/tool/requestUserInput", "params": {"threadId": "t1", "turnId": "u1", "itemId": "q", "isBlocking": true,
                "questions": [{"id": "db", "header": "Database", "question": "Which?", "options": [{"label": "Postgres", "description": ""}]}]}}),
            json!({"id": 42, "method": "item/permissions/requestApproval", "params": {"threadId": "t1", "turnId": "u1", "itemId": "p", "reason": "use the network",
                "permissions": {"network": {"enabled": true}}}}),
        ])
    });
    codex.send("t1", 1, "go", &[]).unwrap();
    let (first, second) = (asked(&events), asked(&events));
    codex.answer_form(&first.request, Some(&Answers::from([("db".into(), vec!["Postgres".into()])]))).unwrap();
    assert_eq!(last(&seen), json!({"id": 41, "result": {"answers": {"db": {"answers": ["Postgres"]}}}}));
    assert_eq!(second.tool.title, "use the network");
    codex.answer_permission(&second.request, Some("decline")).unwrap();
    assert_eq!(last(&seen), json!({"id": 42, "result": {"permissions": {}, "scope": "turn"}}));
}
