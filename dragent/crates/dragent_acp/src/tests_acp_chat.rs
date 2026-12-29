use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::tests::scripted;
use crate::*;

/// An agent with OpenCode's modes. "edit" and "run" in a message make it ask
/// for that before it answers; what it was sent is kept.
fn agent(modes: &'static [&'static str]) -> (AcpChat, Arc<Mutex<Vec<Value>>>) {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = sent.clone();
    let mut turn = Value::Null;
    let (reader, writer) = scripted(move |message| {
        log.lock().unwrap().push(message.clone());
        let id = message["id"].clone();
        let done = |id: &Value, result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        let say = |text: &str| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}});
        match message["method"].as_str() {
            Some("initialize") => vec![done(&id, json!({"agentCapabilities": {"loadSession": true, "promptCapabilities": {"image": true}}}))],
            Some("session/new") => {
                let options: Vec<Value> = modes.iter().map(|m| json!({"value": m, "name": m})).collect();
                vec![done(&id, json!({"sessionId": "s", "configOptions": [
                    {"id": "mode", "name": "Mode", "category": "mode", "type": "select", "currentValue": modes[0], "options": options}]}))]
            }
            Some("session/prompt") => {
                let text = message["params"]["prompt"][0]["text"].as_str().unwrap_or_default();
                let kind = match text {
                    "edit" => "edit",
                    "run" => "execute",
                    _ => return vec![say("Hello"), done(&id, json!({"stopReason": "end_turn"}))],
                };
                turn = id;
                vec![json!({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {"sessionId": "s",
                    "toolCall": {"toolCallId": "t", "title": "x", "kind": kind},
                    "options": [{"optionId": "always", "name": "Always", "kind": "allow_always"}, {"optionId": "once", "name": "Allow", "kind": "allow_once"}]}})]
            }
            None if message["id"] == 900 => vec![say("Did it"), done(&turn, json!({"stopReason": "end_turn"}))],
            _ => vec![done(&id, json!({}))],
        }
    });
    (AcpChat::over(reader, writer), sent)
}

fn next(events: &std::sync::mpsc::Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(5)).expect("an event")
}

fn choose(chat: &AcpChat, session: &str, access: &str) -> Result<(), RpcError> {
    chat.set_option(session, &SetVia::Mode, access).map(|_| ())
}

#[test]
fn a_message_is_sent_without_waiting_and_ends_after_its_words() {
    let (chat, sent) = agent(&["build", "plan"]);
    let events = chat.take_events().unwrap();
    let session = chat.open(std::path::Path::new("/tmp"), None).unwrap();
    assert_eq!(session.options.mode.as_ref().unwrap().current, "ask");
    chat.send("s", 7, "hi", &[]).unwrap();
    assert!(matches!(next(&events), Event::Update { update: Update::AgentText { text, .. }, .. } if text == "Hello"));
    assert!(matches!(next(&events), Event::TurnEnded { turn: 7, result: Ok(StopReason::EndTurn), .. }));
    let asked: Vec<String> = sent.lock().unwrap().iter().filter_map(|m| m["method"].as_str().map(str::to_string)).collect();
    assert_eq!(asked, ["initialize", "session/new", "session/prompt"], "its first mode already asks");
}

#[test]
fn each_access_level_asks_about_what_it_should() {
    let (chat, sent) = agent(&["build", "plan"]);
    let events = chat.take_events().unwrap();
    chat.open(std::path::Path::new("/tmp"), None).unwrap();
    let mut turn = 0;
    let mut asks = |access: &str, what: &str| {
        choose(&chat, "s", access).unwrap();
        turn += 1;
        chat.send("s", turn, what, &[]).unwrap();
        let first = next(&events);
        let asked = match &first {
            Event::Permission(request) => {
                chat.answer_permission(&request.request, Some("once")).unwrap();
                next(&events);
                true
            }
            _ => false,
        };
        assert!(matches!(next(&events), Event::TurnEnded { .. }));
        asked
    };
    assert!(asks("ask", "edit") && asks("ask", "run"));
    assert!(!asks("accept_edits", "edit") && asks("accept_edits", "run"));
    assert!(!asks("full", "edit") && !asks("full", "run"));
    assert!(asks("ask", "run"), "lowering it counts at once");
    let sent = sent.lock().unwrap();
    let answers: Vec<&Value> = sent.iter().filter(|m| m["id"] == 900).collect();
    assert!(answers.iter().all(|m| m["result"]["outcome"]["optionId"] == "once"), "never granted for good");
}

#[test]
fn an_agent_with_no_optional_capabilities_still_opens_and_takes_a_turn() {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = sent.clone();
    let (reader, writer) = scripted(move |message| {
        log.lock().unwrap().push(message.clone());
        let id = message["id"].clone();
        let done = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
        match message["method"].as_str() {
            // No capabilities at all: no loadSession, no images, nothing.
            Some("initialize") => vec![done(json!({"protocolVersion": 1}))],
            // No models, modes or config options either.
            Some("session/new") => vec![done(json!({"sessionId": "fresh"}))],
            Some("session/prompt") => vec![
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "fresh",
                    "update": {"sessionUpdate": "brand_new_kind", "whatever": 1}}}),
                json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "fresh",
                    "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Hello"}}}}),
                done(json!({"stopReason": "end_turn"})),
            ],
            _ => vec![done(json!({}))],
        }
    });
    let chat = AcpChat::over(reader, writer);
    let events = chat.take_events().unwrap();
    // Asked to reopen "old": without loadSession it starts fresh instead,
    // which the chat service sees and retells in words.
    let session = chat.open(std::path::Path::new("/tmp"), Some("old")).unwrap();
    assert_eq!(session.id, "fresh");
    assert!(session.options.model.is_none());
    let asked: Vec<String> = sent
        .lock()
        .unwrap()
        .iter()
        .filter_map(|m| m["method"].as_str().map(str::to_string))
        .collect();
    assert_eq!(asked, ["initialize", "session/new"], "no load was attempted");
    // A picture it cannot take is named in the text, not sent as an image.
    chat.send("fresh", 3, "look", &[std::path::PathBuf::from("/tmp/pic.png")]).unwrap();
    assert!(matches!(next(&events), Event::Update { update: Update::Other(kind), .. } if kind == "brand_new_kind"));
    assert!(matches!(next(&events), Event::Update { update: Update::AgentText { text, .. }, .. } if text == "Hello"));
    assert!(matches!(next(&events), Event::TurnEnded { turn: 3, result: Ok(StopReason::EndTurn), .. }));
    let prompt = sent.lock().unwrap().iter().rev().find(|m| m["method"] == "session/prompt").unwrap().clone();
    let blocks = prompt["params"]["prompt"].as_array().unwrap();
    assert!(blocks.iter().all(|block| block["type"] == "text"), "{blocks:?}");
    assert!(blocks[0]["text"].as_str().unwrap().contains("/tmp/pic.png"));
}

#[test]
fn an_agent_that_starts_out_unasking_is_put_in_the_mode_that_asks() {
    let modes_sent = |sent: &Arc<Mutex<Vec<Value>>>| -> Vec<Value> {
        let sent = sent.lock().unwrap();
        sent.iter().filter_map(|m| m["params"].get("value").cloned()).collect()
    };
    let folder = std::path::Path::new("/tmp");
    let (chat, sent) = agent(&["auto", "approve"]);
    let chat = chat.asking_in(Some("approve"));
    chat.open(folder, None).unwrap();
    assert_eq!(modes_sent(&sent), ["approve"]);

    // Without that mode it would go on unasked: only full access is honest.
    let (chat, _) = agent(&["auto"]);
    let chat = chat.asking_in(Some("approve"));
    assert!(chat.open(folder, None).unwrap_err().message.contains("can't be told to ask"));
    choose(&chat, "", "full").unwrap();
    chat.open(folder, None).unwrap();
}

#[test]
fn plan_is_refused_where_there_is_none() {
    let (chat, _) = agent(&["agent"]);
    choose(&chat, "", "plan").unwrap();
    assert!(chat.open(std::path::Path::new("/tmp"), None).is_err());
    let (chat, sent) = agent(&["https://example.com/modes#agent", "https://example.com/modes#plan"]);
    choose(&chat, "", "plan").unwrap();
    let session = chat.open(std::path::Path::new("/tmp"), None).unwrap();
    assert_eq!(session.options.mode.unwrap().current, "plan");
    let set = sent.lock().unwrap().iter().any(|m| m["params"]["value"] == "https://example.com/modes#plan");
    assert!(set);
}

/// An agent that lets nobody in before `authenticate`, and offers `method`.
fn locked(method: &'static str) -> (AcpChat, Arc<Mutex<Vec<String>>>) {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let mut open = false;
    let (reader, writer) = scripted(move |message| {
        let id = &message["id"];
        let name = message["method"].as_str().unwrap_or_default().to_string();
        log.lock().unwrap().push(name.clone());
        let done = |result: Value| vec![json!({"jsonrpc": "2.0", "id": id, "result": result})];
        match name.as_str() {
            "initialize" => done(json!({"authMethods": [{"id": method, "name": "Sign in"}]})),
            "authenticate" => {
                open = message["params"]["methodId"] == method;
                done(json!({}))
            }
            "session/new" if !open => {
                vec![json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": "Authentication required"}})]
            }
            _ => done(json!({"sessionId": "s"})),
        }
    });
    (AcpChat::over(reader, writer), asked)
}

#[test]
fn a_saved_login_is_used_and_a_browser_never_opens_unasked() {
    let (chat, asked) = locked("cached_token");
    assert_eq!(chat.open(std::path::Path::new("/tmp"), None).unwrap().id, "s");
    assert_eq!(*asked.lock().unwrap(), ["initialize", "session/new", "authenticate", "session/new"]);

    let (chat, asked) = locked("cursor_login");
    let error = chat.open(std::path::Path::new("/tmp"), None).unwrap_err();
    assert!(error.needs_login());
    assert_eq!(*asked.lock().unwrap(), ["initialize", "session/new"]);
}

#[test]
fn a_service_out_of_reach_is_no_missing_sign_in() {
    let error = |message: &str| RpcError { code: -32000, message: message.into() };
    assert!(error("Not allowed yet").needs_login());
    assert!(!error("fetch failed").needs_login());
    assert!(!error("Service unavailable (503)").needs_login());
}
