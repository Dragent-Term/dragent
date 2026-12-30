use super::*;
use crate::{Agent, SessionOptions};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

fn choices(ids: &[&str]) -> Vec<Choice> {
    ids.iter().map(|id| Choice { id: id.to_string(), name: id.to_string(), description: None }).collect()
}

#[test]
fn a_long_name_is_read_into_its_parts() {
    let known = choices(&["default", "opus-9", "claude-sonnet-4-6", "grok-4.6", "codex-2", "codex-2-max", "old[effort=high]"]);
    let read = |name: &str| parts(name, &known).map(|p| (p.model, p.effort.unwrap_or_default(), p.fast, p.thinking));
    let is = |model: &str, effort: &str, fast, thinking| Some((model.to_string(), effort.to_string(), fast, thinking));
    assert_eq!(read("auto"), is("default", "", false, false));
    assert_eq!(read("opus-9-low"), is("opus-9", "low", false, false));
    assert_eq!(read("opus-9-thinking-xhigh-fast"), is("opus-9", "xhigh", true, true));
    assert_eq!(read("opus-9-extra-high-fast"), is("opus-9", "xhigh", true, false));
    assert_eq!(read("claude-4.6-sonnet-high-thinking"), is("claude-sonnet-4-6", "high", false, true));
    assert_eq!(read("cursor-grok-4.6-medium"), is("grok-4.6", "medium", false, false));
    // The longest name the agent knows wins over an effort of the same word.
    assert_eq!(read("codex-2-max-high"), is("codex-2-max", "high", false, false));
    assert_eq!(read("old-low"), is("old[effort=high]", "low", false, false));
    assert_eq!(read("opus-9-turbo"), None);
    assert_eq!(read("nothing"), None);
}

/// An agent that takes the model, its effort and its switches one by one.
fn agent(asked: Arc<Mutex<Vec<String>>>) -> Agent {
    let mut now = ["default", "extra-high", "true", "true"].map(str::to_string);
    let (reader, writer) = crate::tests::scripted(move |message: &Value| {
        let (id, value) = (message["params"]["configId"].as_str().unwrap(), message["params"]["value"].as_str().unwrap());
        asked.lock().unwrap().push(format!("{id}={value}"));
        let which = ["model", "effort", "fast", "thinking"].iter().position(|known| *known == id).unwrap();
        now[which] = value.into();
        vec![json!({"jsonrpc": "2.0", "id": message["id"], "result": shown(&now[0], &now[1], &now[2], &now[3])})]
    });
    Agent::over(reader, writer)
}

fn shown(model: &str, effort: &str, fast: &str, thinking: &str) -> Value {
    let list = |values: &[&str]| values.iter().map(|v| json!({"value": v, "name": v})).collect::<Vec<_>>();
    let mut all = vec![json!({"id": "model", "category": "model", "type": "select", "currentValue": model, "options": list(&["default", "opus-9"])})];
    if model != "default" {
        all.push(json!({"id": "thinking", "category": "thought_level", "type": "select", "currentValue": thinking, "options": list(&["false", "true"])}));
        all.push(json!({"id": "effort", "category": "thought_level", "type": "select", "currentValue": effort, "options": list(&["low", "extra-high"])}));
        all.push(json!({"id": "fast", "category": "model_config", "type": "select", "currentValue": fast, "options": list(&["false", "true"])}));
    }
    json!({"configOptions": all})
}

#[test]
fn the_model_its_effort_and_its_speed_are_set_once() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let agent = agent(asked.clone());
    let mut options = SessionOptions::parse(&shown("default", "", "", ""));
    pick_model(&agent, "s1", &mut options, "opus-9-low").unwrap();
    // It is usually fast and thinking, and the name says neither.
    assert_eq!(std::mem::take(&mut *asked.lock().unwrap()), ["model=opus-9", "effort=low", "fast=false", "thinking=false"]);
    assert_eq!(options.effort.as_ref().map(|picker| picker.current.as_str()), Some("low"));
    pick_model(&agent, "s1", &mut options, "opus-9-low").unwrap();
    assert!(asked.lock().unwrap().is_empty());
    pick_model(&agent, "s1", &mut options, "opus-9-xhigh-fast").unwrap();
    assert_eq!(*asked.lock().unwrap(), ["effort=extra-high", "fast=true"]);
}
