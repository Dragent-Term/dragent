//! Fast mode against scripted agents: what each driver asks for, and what
//! it reports back when the model, the opt-in or a cooldown changes it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::tests::scripted;
use crate::*;

fn drain(events: &std::sync::mpsc::Receiver<Event>) -> Vec<Event> {
    let mut out = Vec::new();
    while let Ok(event) = events.recv_timeout(Duration::from_millis(250)) {
        out.push(event);
    }
    out
}

fn fast_news(events: &[Event]) -> Vec<(bool, bool)> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Update {
                update: Update::Fast { can, on },
                ..
            } => Some((*can, *on)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_acp_agent_has_no_fast_mode() {
    let (reader, writer) = scripted(|_| Vec::new());
    let agent = Agent::over(reader, writer);
    assert!(agent.set_fast("s1", true).is_err());
    let (reader, writer) = scripted(|_| Vec::new());
    let agent = AcpChat::over(reader, writer);
    assert!(agent.set_fast("s1", true).is_err());
}

#[test]
fn claude_applies_the_flag_and_reports_a_cooldown() {
    let asked = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (reader, writer) = scripted({
        let asked = asked.clone();
        move |m| match m["type"].as_str() {
            Some("control_request") => {
                let id = m["request_id"].clone();
                let ok = |response: Value| json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}});
                match m["request"]["subtype"].as_str() {
                    Some("initialize") => vec![ok(json!({
                        "models": [
                            {"value": "default", "displayName": "Default", "supportsFastMode": true},
                            {"value": "plain", "displayName": "Plain", "supportsFastMode": false},
                        ],
                        "fast_mode_state": "off",
                        "fast_mode_disabled_reason": "sdk_opt_in_required",
                    }))],
                    Some("apply_flag_settings") => {
                        asked.lock().unwrap().push(m["request"].clone());
                        vec![ok(json!({}))]
                    }
                    Some("set_model") => vec![ok(json!({}))],
                    _ => vec![ok(json!({}))],
                }
            }
            Some("user") => {
                let text = m["message"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or_default();
                if text.contains("cool") {
                    vec![
                        json!({"type": "result", "subtype": "success", "is_error": false, "fast_mode_state": "off"}),
                    ]
                } else {
                    vec![json!({"type": "result", "subtype": "success", "is_error": false})]
                }
            }
            _ => vec![],
        }
    });
    let claude = Claude::over(reader, writer);
    let events = claude.take_events().unwrap();
    let session = claude.open(std::path::Path::new("/tmp"), None).unwrap();
    assert_eq!(
        fast_news(&drain(&events)),
        vec![(true, false)],
        "the opt-in reason can be cleared"
    );

    claude.set_fast(&session.id, true).unwrap();
    let flags: Vec<Value> = asked.lock().unwrap().clone();
    assert_eq!(
        flags,
        vec![json!({"subtype": "apply_flag_settings", "settings": {"fastMode": true}})]
    );
    assert_eq!(fast_news(&drain(&events)), vec![(true, true)]);

    assert_eq!(
        claude.prompt(&session.id, "cool down please").unwrap(),
        StopReason::EndTurn
    );
    assert_eq!(
        fast_news(&drain(&events)),
        vec![(true, false)],
        "a cooldown turns it off by itself"
    );

    claude.set_fast(&session.id, false).unwrap();
    let flags: Vec<Value> = asked.lock().unwrap().clone();
    assert_eq!(flags.len(), 2);
    assert_eq!(
        flags[1],
        json!({"subtype": "apply_flag_settings", "settings": {"fastMode": false}})
    );
    assert_eq!(fast_news(&drain(&events)), vec![(true, false)]);

    claude
        .set_option(&session.id, &SetVia::Model, "plain")
        .unwrap();
    assert_eq!(
        fast_news(&drain(&events)),
        vec![(false, false)],
        "a model without fast mode reports it"
    );
    assert!(claude.set_fast(&session.id, true).is_err());
    assert_eq!(
        asked.lock().unwrap().len(),
        2,
        "nothing is asked for a model that can't"
    );
}

#[test]
fn codex_asks_for_its_fast_tier_each_turn_and_the_standard_one_again() {
    let turns = Arc::new(Mutex::new(Vec::<Value>::new()));
    let (reader, writer) = scripted({
        let turns = turns.clone();
        move |m| {
            let id = m["id"].clone();
            let answer = |result: Value| json!({"id": id, "result": result});
            match m["method"].as_str() {
                Some("initialize") => vec![answer(json!({}))],
                Some("model/list") => vec![answer(json!({"data": [
                    {"id": "gpt-a", "displayName": "GPT A", "hidden": false,
                     "supportedReasoningEfforts": [{"reasoningEffort": "low"}], "defaultReasoningEffort": "low",
                     "serviceTiers": [{"id": "default", "name": "Default", "description": ""}, {"id": "fast", "name": "Fast", "description": ""}],
                     "defaultServiceTier": "default"},
                    {"id": "gpt-b", "displayName": "GPT B", "hidden": false,
                     "supportedReasoningEfforts": [{"reasoningEffort": "low"}], "defaultReasoningEffort": "low",
                     "serviceTiers": [{"id": "default", "name": "Default", "description": ""}],
                     "defaultServiceTier": "default"},
                ]}))],
                Some("thread/start") => vec![answer(
                    json!({"thread": {"id": "t1"}, "model": "gpt-a", "serviceTier": null}),
                )],
                Some("turn/start") => {
                    turns.lock().unwrap().push(m["params"].clone());
                    vec![
                        answer(json!({"turn": {"id": "u1", "status": "inProgress"}})),
                        json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "u1", "status": "completed"}}}),
                    ]
                }
                _ => vec![],
            }
        }
    });
    let codex = Codex::over(reader, writer);
    let events = codex.take_events().unwrap();
    let session = codex.open(std::path::Path::new("/tmp"), None).unwrap();
    assert_eq!(fast_news(&drain(&events)), vec![(true, false)]);

    codex.set_fast(&session.id, true).unwrap();
    assert_eq!(
        codex.prompt(&session.id, "hi").unwrap(),
        StopReason::EndTurn
    );
    codex.set_fast(&session.id, false).unwrap();
    assert_eq!(
        codex.prompt(&session.id, "hi again").unwrap(),
        StopReason::EndTurn
    );
    let seen: Vec<Value> = turns.lock().unwrap().clone();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0]["serviceTierForTurn"], "fast");
    assert_eq!(
        seen[1]["serviceTierForTurn"], "default",
        "the standard tier goes back"
    );
    assert!(fast_news(&drain(&events)).contains(&(true, true)));

    codex
        .set_option(&session.id, &SetVia::Model, "gpt-b")
        .unwrap();
    assert_eq!(
        fast_news(&drain(&events)).last(),
        Some(&(false, false)),
        "the other model can't"
    );
    assert!(codex.set_fast(&session.id, true).is_err());
}
