//! The `/` commands and skills each agent offers, and making room on request.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::tests::scripted;
use crate::tests_turns::*;
use crate::*;

fn offered(events: &std::sync::mpsc::Receiver<Event>) -> Vec<AgentCommand> {
    loop {
        match next(events) {
            Event::Update {
                update: Update::Commands(commands),
                ..
            } => return commands,
            Event::Exited => panic!("the agent went away"),
            _ => {}
        }
    }
}

#[test]
fn claude_offers_its_commands_without_the_dropped_ones() {
    let commands = json!([
        {"name": "review", "description": "Review this (project)", "argumentHint": "<file>"},
        {"name": "__hidden", "description": "Not for people"},
        {"name": "clear", "description": "Clear the screen"},
        {"name": "compact", "description": "Sum up"},
        {"name": "model", "description": "Pick a model"},
        {"name": "my-skill", "description": "Mine (user)", "source": "user"},
        {"name": "plugin:foo:tidy", "description": "From a plugin"},
    ]);
    let (claude, events, _) = claude_with_commands(|_, id| Some(vec![result_of(&[id])]), commands);
    let _ = &claude;
    assert_eq!(
        offered(&events),
        vec![
            AgentCommand {
                name: "review".into(),
                about: "Review this".into(),
                hint: Some("<file>".into()),
                skill: false,
                path: None
            },
            AgentCommand {
                name: "my-skill".into(),
                about: "Mine".into(),
                hint: None,
                skill: true,
                path: None
            },
            AgentCommand {
                name: "plugin:foo:tidy".into(),
                about: "From a plugin".into(),
                hint: None,
                skill: true,
                path: None
            },
        ]
    );
}

#[test]
fn claude_makes_room_with_a_compact_turn_of_its_own() {
    let (claude, events, seen) = claude(|text, id| match text {
        "/compact" => Some(vec![
            json!({"type": "system", "subtype": "compact_boundary"}),
            result_of(&[id]),
        ]),
        _ => Some(Vec::new()),
    });
    claude.compact("s", 3).unwrap();
    let (before, turn, result) = until_end(&events);
    assert_eq!((turn, result), (3, Ok(StopReason::EndTurn)));
    assert!(updates(&before).contains(&Update::Compacted), "{before:?}");
    let sent: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|m| m["message"]["content"][0]["text"].as_str().map(str::to_string))
        .collect();
    assert_eq!(sent, ["/compact"]);
}

fn skills_answer() -> Value {
    json!({"data": [{"cwd": "/work", "skills": [
        {"name": "reviewer", "description": "Reviews code", "path": "/skills/reviewer/SKILL.md", "scope": "user", "enabled": true, "pluginId": null},
        {"name": "off", "description": "Turned off", "path": "/skills/off/SKILL.md", "scope": "user", "enabled": false, "pluginId": null},
    ], "errors": []}]})
}

#[test]
fn codex_offers_its_enabled_skills_and_sends_one_as_a_skill() {
    let (codex, events, seen) = codex_with_skills(
        |id, text| {
            Some(match text {
                "wait" => Vec::new(),
                _ => vec![completed(id, "completed")],
            })
        },
        vec![skills_answer()],
    );
    assert_eq!(
        offered(&events),
        vec![AgentCommand {
            name: "reviewer".into(),
            about: "Reviews code".into(),
            hint: None,
            skill: true,
            path: Some("/skills/reviewer/SKILL.md".into()),
        }]
    );
    codex.send("t1", 1, "/reviewer look at this", &[]).unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
    let input = sent(&seen, "turn/start")[0]["input"].clone();
    assert_eq!(
        input,
        json!([
            {"type": "skill", "name": "reviewer", "path": "/skills/reviewer/SKILL.md"},
            {"type": "text", "text": "look at this", "text_elements": []},
        ])
    );

    codex.send("t1", 2, "/reviewerx just words", &[]).unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
    let input = sent(&seen, "turn/start")[1]["input"].clone();
    assert_eq!(
        input,
        json!([{"type": "text", "text": "/reviewerx just words", "text_elements": []}])
    );
}

#[test]
fn codex_asks_for_its_skills_again_when_they_change() {
    let changed = json!({"data": [{"cwd": "/work", "skills": [
        {"name": "new-skill", "description": "Just appeared", "path": "/skills/new/SKILL.md", "scope": "user", "enabled": true, "pluginId": null},
    ], "errors": []}]});
    let (codex, events, _) = codex_with_skills(
        |id, _| {
            Some(vec![
                json!({"method": "skills/changed", "params": {}}),
                completed(id, "completed"),
            ])
        },
        vec![skills_answer(), changed],
    );
    assert_eq!(offered(&events).len(), 1);
    codex.send("t1", 1, "go", &[]).unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
    let again = offered(&events);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].name, "new-skill");
}

#[test]
fn codex_makes_room_and_ends_the_turn_once() {
    let (codex, events, seen) = codex(|id, text| {
        Some(match text {
            "wait" => Vec::new(),
            _ => vec![completed(id, "completed")],
        })
    });
    codex.compact("t1", 5).unwrap();
    let (before, turn, result) = until_end(&events);
    assert_eq!((turn, result), (5, Ok(StopReason::EndTurn)));
    assert_eq!(
        updates(&before)
            .iter()
            .filter(|update| **update == Update::Compacted)
            .count(),
        1,
        "{before:?}"
    );
    assert_eq!(ends_quiet(&events), 0);
    assert_eq!(
        sent(&seen, "thread/compact/start"),
        [json!({"threadId": "t1"})]
    );

    codex.send("t1", 6, "wait", &[]).unwrap();
    assert!(codex.compact("t1", 7).is_err(), "not while a turn runs");
}

fn ends_quiet(events: &std::sync::mpsc::Receiver<Event>) -> usize {
    quiet(events)
        .iter()
        .filter(|event| matches!(event, Event::TurnEnded { .. }))
        .count()
}

#[test]
fn an_acp_update_keeps_the_commands_hint() {
    let update = Update::parse(&json!({
        "sessionUpdate": "available_commands_update",
        "availableCommands": [
            {"name": "compact", "description": "Sum up", "input": {"hint": "<everything>"}},
            {"name": "review", "description": "Look"},
        ],
    }));
    assert_eq!(
        update,
        Update::Commands(vec![
            AgentCommand {
                name: "compact".into(),
                about: "Sum up".into(),
                hint: Some("<everything>".into()),
                skill: false,
                path: None
            },
            AgentCommand {
                name: "review".into(),
                about: "Look".into(),
                hint: None,
                skill: false,
                path: None
            },
        ])
    );
}

/// An ACP agent that offers `compact` only when `lists` says so.
fn acp_agent(lists: bool) -> (AcpChat, Arc<Mutex<Vec<Value>>>) {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = sent.clone();
    let (reader, writer) = scripted(move |message| {
        log.lock().unwrap().push(message.clone());
        let id = message["id"].clone();
        let done =
            |id: &Value, result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        let update = |update: Value| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s", "update": update}});
        match message["method"].as_str() {
            Some("initialize") => vec![done(&id, json!({"agentCapabilities": {}}))],
            Some("session/new") => {
                let mut replies = vec![done(&id, json!({"sessionId": "s"}))];
                let mut commands = vec![json!({"name": "review", "description": "Look"})];
                if lists {
                    commands.push(json!({"name": "compact", "description": "Sum up"}));
                }
                replies.push(update(json!({"sessionUpdate": "available_commands_update", "availableCommands": commands})));
                replies
            }
            Some("session/prompt") => vec![
                update(
                    json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Done"}}),
                ),
                done(&id, json!({"stopReason": "end_turn"})),
            ],
            _ => vec![done(&id, json!({}))],
        }
    });
    (AcpChat::over(reader, writer), sent)
}

#[test]
fn an_acp_agent_makes_room_only_when_it_lists_compact() {
    for lists in [true, false] {
        let (chat, sent) = acp_agent(lists);
        let events = chat.take_events().unwrap();
        chat.open(std::path::Path::new("/tmp"), None).unwrap();
        let _ = offered(&events);
        let made = chat.compact("s", 1);
        if lists {
            made.unwrap();
            assert!(
                matches!(next(&events), Event::Update { update: Update::AgentText { text, .. }, .. } if text == "Done")
            );
            assert!(matches!(
                next(&events),
                Event::TurnEnded {
                    turn: 1,
                    result: Ok(StopReason::EndTurn),
                    ..
                }
            ));
            let prompts: Vec<Value> = sent
                .lock()
                .unwrap()
                .iter()
                .filter(|m| m["method"] == "session/prompt")
                .cloned()
                .collect();
            assert_eq!(prompts[0]["params"]["prompt"][0]["text"], "/compact");
        } else {
            assert!(made.is_err());
            assert!(
                sent.lock()
                    .unwrap()
                    .iter()
                    .all(|m| m["method"] != "session/prompt"),
                "nothing was sent"
            );
        }
    }
}
