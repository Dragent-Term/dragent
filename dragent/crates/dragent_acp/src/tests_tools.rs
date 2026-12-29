//! The tools servers an agent is given, and the pictures its tools answer with.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::tests::scripted;
use crate::*;

fn ours() -> ToolsServer {
    ToolsServer {
        name: "dragent".into(),
        command: "/bin/dragent".into(),
        args: vec!["mcp".into()],
        env: vec![("PANE".into(), "7".into())],
        about: Some("Look at your work.".into()),
    }
}

/// An agent that keeps what it was sent; `picky`: it refuses tools servers.
fn agent(picky: bool) -> (AcpChat, Arc<Mutex<Vec<Value>>>) {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = sent.clone();
    let (reader, writer) = scripted(move |message| {
        log.lock().unwrap().push(message.clone());
        let id = message["id"].clone();
        let tools = message["params"]["mcpServers"].as_array().is_some_and(|list| !list.is_empty());
        if picky && tools {
            return vec![json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "no servers"}})];
        }
        vec![json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s", "agentCapabilities": {"loadSession": true}}})]
    });
    (AcpChat::over(reader, writer).with_tools(vec![ours()]), sent)
}

fn servers(sent: &Arc<Mutex<Vec<Value>>>, method: &str) -> Vec<Value> {
    let sent = sent.lock().unwrap();
    sent.iter().filter(|m| m["method"] == method).map(|m| m["params"]["mcpServers"].clone()).collect()
}

#[test]
fn every_conversation_opens_with_our_tools() {
    let given = json!([{"name": "dragent", "command": "/bin/dragent", "args": ["mcp"], "env": [{"name": "PANE", "value": "7"}]}]);
    let folder = std::path::Path::new("/tmp");
    let (chat, sent) = agent(false);
    chat.open(folder, None).unwrap();
    assert_eq!(servers(&sent, "session/new"), [given.clone()]);
    chat.open(folder, Some("s")).unwrap();
    assert_eq!(servers(&sent, "session/load"), [given]);
}

#[test]
fn an_agent_that_refuses_them_still_gets_its_chat() {
    let (chat, sent) = agent(true);
    chat.open(std::path::Path::new("/tmp"), None).unwrap();
    let asked = servers(&sent, "session/new");
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1], json!([]));
}

fn pictures(update: Value) -> Vec<ToolImage> {
    match Update::parse(&update) {
        Update::ToolCall(call) => call.images,
        Update::ToolPatch(patch) => patch.images.unwrap_or_default(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_tools_pictures_are_found_however_the_agent_passes_them_on() {
    let png = ToolImage::Data { media_type: "image/png".into(), data: "aGk=".into() };
    let block = json!({"type": "image", "mimeType": "image/png", "data": "aGk="});
    let update = |more: Value| {
        let mut update = json!({"sessionUpdate": "tool_call_update", "toolCallId": "t", "status": "completed"});
        update.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        update
    };
    let as_shown = json!({"content": [{"type": "content", "content": block}]});
    assert_eq!(pictures(update(as_shown.clone())), [png.clone()]);
    let as_got = json!({"rawOutput": {"content": [{"type": "text", "text": "Saved"}, block]}});
    assert_eq!(pictures(update(as_got.clone())), [png.clone()]);
    let mut both = as_shown;
    both["rawOutput"] = as_got["rawOutput"].clone();
    assert_eq!(pictures(update(both)), [png.clone()], "not twice");
    let attached = json!({"rawOutput": {"attachments": [{"type": "file", "mime": "image/png", "url": "data:image/png;base64,aGk="}]}});
    assert_eq!(pictures(update(attached)), [png]);
    assert_eq!(pictures(update(json!({"rawOutput": {"output": "no picture"}}))), []);
}

fn said(sent: &Arc<Mutex<Vec<Value>>>) -> Vec<usize> {
    let sent = sent.lock().unwrap();
    let prompts = sent.iter().filter(|m| m["method"] == "session/prompt");
    prompts.map(|m| m["params"]["prompt"].as_array().unwrap().len()).collect()
}

#[test]
fn what_there_is_to_say_of_the_tools_is_said_once() {
    let (chat, sent) = agent(false);
    chat.open(std::path::Path::new("/tmp"), None).unwrap();
    let wait = |n: usize| {
        while sent.lock().unwrap().iter().filter(|m| m["method"] == "session/prompt").count() < n {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    for (n, words) in ["/help", "Make it red", "And blue"].into_iter().enumerate() {
        chat.send("s", n as u64, words, &[]).unwrap();
        wait(n + 1);
    }
    assert_eq!(said(&sent), [1, 2, 1]);
}

#[test]
fn full_access_works_where_the_agent_keeps_asking() {
    let (reader, writer) = scripted(|message| {
        let id = message["id"].clone();
        if message["method"] == "session/set_mode" {
            return vec![json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32603, "message": "untrusted folder"}})];
        }
        let modes = json!({"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "yolo", "name": "YOLO"}, {"id": "plan", "name": "Plan"}]});
        vec![json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": "s", "modes": modes}})]
    });
    let chat = AcpChat::over(reader, writer);
    chat.set_option("", &SetVia::Mode, "full").unwrap();
    chat.open(std::path::Path::new("/tmp"), None).unwrap();
    assert!(chat.set_option("s", &SetVia::Mode, "plan").is_err(), "a level that allows less is never taken as set");
}
