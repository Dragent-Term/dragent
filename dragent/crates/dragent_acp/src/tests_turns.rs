//! Turns that don't block: `send`, `steer`, stopping, files, effort, access
//! and what is reported, against scripted agents speaking recorded shapes.

use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::tests::{ChannelReader, ChannelWriter};
use crate::*;

pub(crate) type Seen = Arc<Mutex<Vec<Value>>>;

/// An agent that answers each line with `script`'s, or exits on `None`. Also
/// returns every line it was sent.
fn agent(
    mut script: impl FnMut(&Value) -> Option<Vec<Value>> + Send + 'static,
) -> (BufReader<ChannelReader>, ChannelWriter, Seen) {
    let (to_agent, from_client) = mpsc::channel::<Vec<u8>>();
    let (to_client, from_agent) = mpsc::channel::<Vec<u8>>();
    let seen = Seen::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        let mut pending = Vec::new();
        while let Ok(bytes) = from_client.recv() {
            pending.extend(bytes);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let message: Value = serde_json::from_slice(&line).unwrap();
                log.lock().unwrap().push(message.clone());
                let Some(replies) = script(&message) else {
                    return;
                };
                for reply in replies {
                    let mut out = serde_json::to_vec(&reply).unwrap();
                    out.push(b'\n');
                    let _ = to_client.send(out);
                }
            }
        }
    });
    (
        BufReader::new(ChannelReader {
            rx: from_agent,
            buffer: Vec::new(),
        }),
        ChannelWriter(to_agent),
        seen,
    )
}

pub(crate) fn next(events: &Receiver<Event>) -> Event {
    events
        .recv_timeout(Duration::from_secs(3))
        .expect("an event")
}

pub(crate) fn quiet(events: &Receiver<Event>) -> Vec<Event> {
    std::iter::from_fn(|| events.recv_timeout(Duration::from_millis(200)).ok()).collect()
}

/// Everything up to and including the next turn's end.
pub(crate) fn until_end(events: &Receiver<Event>) -> (Vec<Event>, u64, Result<StopReason, RpcError>) {
    let mut before = Vec::new();
    loop {
        match next(events) {
            Event::TurnEnded { turn, result, .. } => return (before, turn, result),
            other => before.push(other),
        }
    }
}

fn ends(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::TurnEnded { .. }))
        .count()
}

pub(crate) fn updates(events: &[Event]) -> Vec<Update> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Update { update, .. } => Some(update.clone()),
            _ => None,
        })
        .collect()
}

/// A folder of this test's own.
pub(crate) fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dragent-acp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// ── Claude Code ───────────────────────────────────────────────────────────

fn state_of(id: &str, state: &str) -> Value {
    json!({"type": "command_lifecycle", "command_uuid": id, "state": state})
}

pub(crate) fn result_of(ids: &[&str]) -> Value {
    json!({"type": "result", "subtype": "success", "is_error": false, "user_message_uuids": ids})
}

fn aborted(ids: &[&str]) -> Value {
    json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "user_message_uuids": ids})
}

pub(crate) fn reply(text: &str) -> Value {
    json!({"type": "assistant", "message": {"id": text, "content": [{"type": "text", "text": text}]}})
}

/// Answers the control channel itself and hands each message of ours (its id
/// and first text) to `turn`.
pub(crate) fn claude(
    turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
) -> (Arc<Claude>, Receiver<Event>, Seen) {
    claude_with(turn, None)
}

/// As [`claude`], with `commands` in `initialize`'s answer.
pub(crate) fn claude_with_commands(
    turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
    commands: Value,
) -> (Arc<Claude>, Receiver<Event>, Seen) {
    claude_with(turn, Some(commands))
}

fn claude_with(
    mut turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
    commands: Option<Value>,
) -> (Arc<Claude>, Receiver<Event>, Seen) {
    let mut ids: Vec<String> = Vec::new();
    let (reader, writer, seen) = agent(move |m| match m["type"].as_str() {
        Some("control_request") => {
            let mut answer = json!({"models": [{"value": "default", "displayName": "Default"}], "current_permission_mode": "default"});
            if let Some(commands) = &commands {
                answer["commands"] = commands.clone();
            }
            let ok = json!({"type": "control_response", "response": {"subtype": "success", "request_id": m["request_id"], "response": answer}});
            let mut replies = vec![ok];
            if m["request"]["subtype"] == "interrupt" {
                replies.extend(turn("interrupt", ids.last().map_or("", String::as_str))?);
            }
            Some(replies)
        }
        Some("user") => {
            let id = m["uuid"].as_str().unwrap().to_string();
            ids.push(id.clone());
            turn(
                m["message"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or_default(),
                &id,
            )
        }
        _ => turn("answer", ""),
    });
    let claude = Arc::new(Claude::over(reader, writer));
    let events = claude.take_events().unwrap();
    claude.open(std::path::Path::new("/tmp"), None).unwrap();
    (claude, events, seen)
}

#[test]
fn claude_send_returns_at_once_and_ends_once() {
    let (claude, events, _) = claude(|_, id| {
        Some(vec![
            state_of(id, "queued"),
            state_of(id, "started"),
            reply("done"),
            result_of(&[id]),
            state_of(id, "completed"),
        ])
    });
    claude.send("s", 7, "hi", &[]).unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (7, Ok(StopReason::EndTurn)));
    assert_eq!(ends(&quiet(&events)), 0);
}

#[test]
fn claude_says_what_could_be_said_next() {
    let (claude, events, seen) = claude(|_, id| {
        Some(vec![
            reply("done"),
            result_of(&[id]),
            json!({"type": "prompt_suggestion", "suggestion": "add a test"}),
        ])
    });
    assert_eq!(seen.lock().unwrap()[0]["request"]["promptSuggestions"], true);
    claude.send("s", 1, "hi", &[]).unwrap();
    until_end(&events).2.unwrap();
    let after = updates(&quiet(&events));
    assert!(after.contains(&Update::Suggestion("add a test".into())), "{after:?}");
}

#[test]
fn claude_refuses_a_second_send_while_a_turn_runs() {
    let (claude, _events, seen) = claude(|_, id| Some(vec![state_of(id, "started")]));
    claude.send("s", 1, "wait", &[]).unwrap();
    assert!(claude.send("s", 2, "too soon", &[]).is_err());
    assert!(claude.prompt("s", "also too soon").is_err());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        seen.lock()
            .unwrap()
            .iter()
            .filter(|m| m["type"] == "user")
            .count(),
        1
    );
}

#[test]
fn claude_a_late_result_never_ends_the_next_turn() {
    let mut first = String::new();
    let (claude, events, seen) = claude(move |text, id| match text {
        "one" => {
            first = id.to_string();
            Some(vec![state_of(id, "started")])
        }
        "two" => Some(vec![
            // The stopped turn's result again, one that names no message, and
            // one Claude Code started itself after background work.
            aborted(&[&first]),
            json!({"type": "result", "subtype": "error_during_execution", "is_error": true, "user_message_uuids": []}),
            state_of(id, "started"),
            json!({"type": "result", "subtype": "success", "is_error": false, "origin": {"kind": "task-notification"}}),
            reply("still going"),
        ]),
        _ => Some(vec![aborted(&[id])]),
    });
    claude.send("s", 1, "one", &[]).unwrap();
    claude.cancel("s").unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (1, Ok(StopReason::Cancelled)));
    claude.send("s", 2, "two", &[]).unwrap();
    let after = quiet(&events);
    assert_eq!(ends(&after), 0, "{after:?}");
    assert!(claude.send("s", 3, "no", &[]).is_err(), "turn 2 still runs");
    claude.cancel("s").unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (2, Ok(StopReason::Cancelled)));
    let stop = seen
        .lock()
        .unwrap()
        .iter()
        .find(|m| m["request"]["subtype"] == "interrupt")
        .cloned()
        .unwrap();
    assert_eq!(
        stop["request"]["cancel_queued"], true,
        "a stop leaves nothing queued"
    );
}

#[test]
fn claude_a_stop_before_the_turn_began_still_ends_it() {
    let (claude, events, _) = claude(|text, id| match text {
        "interrupt" => Some(vec![state_of(id, "cancelled")]),
        _ => Some(vec![state_of(id, "queued")]),
    });
    claude.send("s", 1, "one", &[]).unwrap();
    claude.cancel("s").unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::Cancelled));
}

#[test]
fn claude_exiting_mid_turn_ends_the_turn_once() {
    let (claude, events, _) =
        claude(|text, id| (text != "die").then(|| vec![state_of(id, "started")]));
    claude.send("s", 1, "die", &[]).unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!(turn, 1);
    assert!(result.is_err());
    assert!(matches!(next(&events), Event::Exited));
    assert!(claude.send("s", 2, "anyone?", &[]).is_err());
    assert!(claude.prompt("s", "anyone?").is_err());
    assert_eq!(ends(&quiet(&events)), 0);
}

#[test]
fn claude_steering_joins_the_running_turn() {
    let mut first = String::new();
    let (claude, events, seen) = claude(move |text, id| match text {
        "start" => {
            first = id.to_string();
            Some(vec![state_of(id, "queued"), state_of(id, "started")])
        }
        _ => Some(vec![
            state_of(id, "queued"),
            state_of(id, "started"),
            state_of(id, "completed"),
            result_of(&[&first, id]),
        ]),
    });
    claude.send("s", 1, "start", &[]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(claude.steer("s", 2, "wrong turn").is_err());
    claude.steer("s", 1, "and this").unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
    assert!(claude.steer("s", 1, "too late").is_err());
    let sent: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m["type"] == "user")
        .cloned()
        .collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["message"]["content"][0]["text"], "and this");
}

#[test]
fn claude_a_steer_that_missed_the_turn_is_still_part_of_it() {
    let mut first = String::new();
    let (claude, events, _) = claude(move |text, id| match text {
        "start" => {
            first = id.to_string();
            Some(vec![state_of(id, "started")])
        }
        _ => Some(vec![
            state_of(id, "queued"),
            result_of(&[&first]),
            state_of(id, "started"),
            reply("late answer"),
            result_of(&[id]),
        ]),
    });
    claude.send("s", 1, "start", &[]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    claude.steer("s", 1, "and this").unwrap();
    let (before, turn, _) = until_end(&events);
    assert_eq!(turn, 1);
    assert!(updates(&before)
        .iter()
        .any(|u| matches!(u, Update::AgentText { text, .. } if text == "late answer")));
    assert_eq!(ends(&quiet(&events)), 0);
}

#[test]
fn claude_steering_needs_a_version_that_names_messages() {
    let (claude, _events, _) = claude(|_, _| Some(Vec::new()));
    claude.send("s", 1, "start", &[]).unwrap();
    assert!(claude.steer("s", 1, "and this").is_err());
}

fn ask(suggestions: Value) -> Value {
    json!({"type": "control_request", "request_id": "p1", "request": {"subtype": "can_use_tool", "tool_name": "Bash",
        "input": {"command": "touch a"}, "tool_use_id": "c1", "permission_suggestions": suggestions}})
}

#[test]
fn claude_allow_for_this_chat_returns_the_suggestions() {
    let (claude, events, seen) = claude(|text, _| match text {
        "answer" => Some(Vec::new()),
        _ => Some(vec![ask(json!([
            {"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "touch a"}], "behavior": "allow", "destination": "localSettings"},
            {"type": "addDirectories", "directories": ["/work"], "destination": "session"},
            {"type": "setMode", "mode": "acceptEdits", "destination": "session"}
        ]))]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let Event::Permission(request) = next(&events) else {
        panic!("a question")
    };
    let kinds: Vec<&str> = request.options.iter().map(|o| o.kind.as_str()).collect();
    assert_eq!(kinds, ["allow_once", "allow_always", "reject_once"]);
    claude
        .answer_permission(&request.request, Some("allow_always"))
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let answer = seen.lock().unwrap().last().cloned().unwrap();
    let answer = &answer["response"]["response"];
    assert_eq!(answer["behavior"], "allow");
    let granted = answer["updatedPermissions"].as_array().unwrap();
    // The narrow rule makes switching the whole chat's mode unneeded, and
    // nothing is saved into the project.
    assert_eq!(
        granted
            .iter()
            .map(|g| g["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["addRules", "addDirectories"]
    );
    assert!(granted.iter().all(|g| g["destination"] == "session"));
}

#[test]
fn claude_allow_for_this_chat_never_means_full_access() {
    let mode = |mode: &str| json!([{"type": "setMode", "mode": mode, "destination": "session"}]);
    let granted = |s: Value| crate::claude::granted_for_chat(&s);
    assert!(granted(mode("bypassPermissions")).is_empty());
    assert!(granted(mode("dontAsk")).is_empty());
    assert_eq!(granted(mode("acceptEdits")).len(), 1);
}

#[test]
fn claude_offers_no_allow_for_this_chat_without_suggestions() {
    let (claude, events, _) = claude(|_, _| Some(vec![ask(Value::Null)]));
    claude.send("s", 1, "go", &[]).unwrap();
    let Event::Permission(request) = next(&events) else {
        panic!("a question")
    };
    assert_eq!(
        request
            .options
            .iter()
            .map(|o| o.id.as_str())
            .collect::<Vec<_>>(),
        ["allow", "deny"]
    );
}

#[test]
fn claude_a_suggested_mode_is_taken_and_shown() {
    let (claude, events, _) = claude(|text, _| match text {
        "answer" => Some(Vec::new()),
        _ => Some(vec![ask(
            json!([{"type": "setMode", "mode": "acceptEdits", "destination": "session"}]),
        )]),
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let Event::Permission(request) = next(&events) else {
        panic!("a question")
    };
    claude
        .answer_permission(&request.request, Some("allow_always"))
        .unwrap();
    assert!(updates(&quiet(&events)).contains(&Update::ModeChanged("accept_edits".into())));
}

#[test]
fn claude_sends_images_inline_and_names_other_files() {
    let dir = folder("claude-files");
    let (image, notes) = (dir.join("shot.PNG"), dir.join("notes.txt"));
    std::fs::write(&image, b"png!").unwrap();
    std::fs::write(&notes, b"notes").unwrap();
    let (claude, _events, seen) = claude(|_, _| Some(Vec::new()));
    assert!(claude
        .send("s", 1, "look", &[dir.join("gone.png")])
        .is_err());
    claude
        .send("s", 1, "look", &[image, notes.clone()])
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let content = seen.lock().unwrap().last().cloned().unwrap()["message"]["content"].clone();
    assert_eq!(
        content[0]["text"],
        format!("look\n\nAttached files:\n{}", notes.display())
    );
    assert_eq!(
        content[1],
        json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "cG5nIQ=="}})
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn claude_reports_exit_codes_subagents_and_pictures() {
    let (claude, events, _) = claude(|_, id| {
        let used = |id: &str, name: &str, parent: Value| {
            json!({"type": "assistant", "parent_tool_use_id": parent, "message": {"id": "m", "content": [
                {"type": "text", "text": "subagent chatter"},
                {"type": "tool_use", "id": id, "name": name, "input": {"command": "false"}}]}})
        };
        let got = |id: &str, content: Value, failed: bool| json!({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": content, "is_error": failed}]}});
        Some(vec![
            used("c1", "Bash", json!("task-1")),
            got("c1", json!("Exit code 3\nboom"), true),
            used("c2", "Bash", json!("task-1")),
            got("c2", json!("fine"), false),
            got(
                "s1",
                json!([{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA=="}}]),
                false,
            ),
            result_of(&[id]),
        ])
    });
    claude.send("s", 1, "go", &[]).unwrap();
    let mut seen = updates(&until_end(&events).0);
    // The subagent's own words and model are told of apart from its tools.
    seen.retain(|u| !matches!(u, Update::SubagentText { .. } | Update::Job(_)));
    assert!(
        !seen.iter().any(|u| matches!(u, Update::AgentText { .. })),
        "a subagent's words aren't the reply"
    );
    assert!(matches!(&seen[0], Update::ToolCall(call) if call.parent.as_deref() == Some("task-1")));
    assert!(matches!(&seen[1], Update::ToolPatch(p) if p.exit_code == Some(3)));
    assert!(
        matches!(&seen[3], Update::ToolPatch(p) if p.content == Some(vec![ToolContent::Text("fine".into())]))
    );
    let picture = ToolImage::Data {
        media_type: "image/png".into(),
        data: "AA==".into(),
    };
    assert!(matches!(&seen[4], Update::ToolPatch(p) if p.images == Some(vec![picture.clone()])));
}

/// A process that records how it was launched, offers effort levels and
/// finishes every turn at once.
#[cfg(unix)]
pub(crate) fn launchable(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let (script, log) = (dir.join("claude"), dir.join("launches"));
    std::fs::write(
        &script,
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$LOG"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"request_id":"\([^"]*\)".*/\1/')
  ok() { printf '{"type":"control_response","response":{"subtype":"success","request_id":"%s","response":%s}}\n' "$id" "$1"; }
  case "$line" in
    *'"subtype":"initialize"'*)
      ok '{"models":[{"value":"default","displayName":"Default","supportedEffortLevels":["low","high"]}],"current_permission_mode":"default"}';;
    *'"subtype":"get_settings"'*) ok '{"applied":{"effort":"low"}}';;
    *'"type":"user"'*) printf '{"type":"result","subtype":"success","is_error":false}\n';;
  esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script, log)
}

#[test]
#[cfg(unix)]
fn claude_effort_and_access_are_applied_on_the_same_conversation() {
    let dir = folder("claude-launch");
    let (script, log) = launchable(&dir);
    let env = [("LOG".to_string(), log.display().to_string())];
    let claude = Claude::spawn(&script, &[], &env);
    let events = claude.take_events().unwrap();
    let launches = || {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        claude.set_option("", &SetVia::Mode, "ask").unwrap(),
        None,
        "kept for the launch"
    );
    let session = claude.open(&dir, None).unwrap();
    let effort = session.options.effort.unwrap();
    assert_eq!(effort.current, "low", "the level in use");
    assert_eq!(
        effort
            .choices
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["low", "high"]
    );
    assert_eq!(session.options.mode.unwrap().current, "ask");
    assert!(launches()[0].contains("--permission-mode default"));
    assert!(!launches()[0].contains("--effort"));

    assert!(claude.set_option(&session.id, &effort.via, "huge").is_err());
    let options = claude
        .set_option(&session.id, &effort.via, "high")
        .unwrap()
        .unwrap();
    assert_eq!(options.effort.unwrap().current, "high");
    claude.send(&session.id, 1, "one", &[]).unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
    // Nothing was said before, so there was nothing to resume yet.
    let second = launches()[1].clone();
    assert!(
        second.contains("--effort high")
            && second.contains(&format!("--session-id {}", session.id)),
        "{second}"
    );

    for (turn, level, mode) in [
        (2, "plan", "plan"),
        (3, "accept_edits", "acceptEdits"),
        (4, "full", "bypassPermissions"),
    ] {
        claude
            .set_option(&session.id, &SetVia::Mode, level)
            .unwrap();
        claude.send(&session.id, turn, "next", &[]).unwrap();
        assert_eq!(until_end(&events).2, Ok(StopReason::EndTurn));
        let last = launches().pop().unwrap();
        assert!(
            last.contains(&format!("--permission-mode {mode}")),
            "{last}"
        );
        assert!(
            last.contains(&format!("--resume {}", session.id)) && last.contains("--effort high"),
            "{last}"
        );
    }
    let count = launches().len();
    claude
        .set_option(&session.id, &SetVia::Mode, "full")
        .unwrap();
    claude.send(&session.id, 5, "same", &[]).unwrap();
    assert!(until_end(&events).2.is_ok());
    assert_eq!(launches().len(), count, "nothing changed, no restart");

    // What "Allow for this chat" granted survives a restart.
    let granted = json!({"request_id": "x", "input": {}, "suggestions":
        [{"type": "addRules", "behavior": "allow", "rules": [{"toolName": "Bash", "ruleContent": "touch a"}]}]});
    claude
        .answer_permission(&granted, Some("allow_always"))
        .unwrap();
    claude
        .set_option(&session.id, &SetVia::Mode, "ask")
        .unwrap();
    claude.send(&session.id, 6, "again", &[]).unwrap();
    assert!(until_end(&events).2.is_ok());
    assert!(launches()
        .pop()
        .unwrap()
        .contains(r#""allow":["Bash(touch a)"]"#));
    assert!(
        !quiet(&events).iter().any(|e| matches!(e, Event::Exited)),
        "a restart isn't the agent stopping"
    );
    claude.shutdown();
    std::fs::remove_dir_all(&dir).ok();
}

// ── Codex ─────────────────────────────────────────────────────────────────

pub(crate) fn completed(turn: &str, status: &str) -> Value {
    json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": turn, "status": status}}})
}

pub(crate) fn item(method: &str, thread: &str, item: Value) -> Value {
    json!({"method": method, "params": {"threadId": thread, "turnId": "u1", "item": item}})
}

/// Turns are numbered u1, u2…; `turn` gets each one's id and its first input
/// text and returns what follows the answer to `turn/start`.
pub(crate) fn codex(
    turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
) -> (Arc<Codex>, Receiver<Event>, Seen) {
    codex_with(turn, None)
}

/// As [`codex`], answering each `skills/list` with the next of `skills`.
pub(crate) fn codex_with_skills(
    turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
    skills: Vec<Value>,
) -> (Arc<Codex>, Receiver<Event>, Seen) {
    codex_with(turn, Some(skills.into_iter().collect()))
}

fn codex_with(
    mut turn: impl FnMut(&str, &str) -> Option<Vec<Value>> + Send + 'static,
    mut skills: Option<std::collections::VecDeque<Value>>,
) -> (Arc<Codex>, Receiver<Event>, Seen) {
    let mut turns = 0;
    let (reader, writer, seen) = agent(move |m| {
        let answer = |result: Value| json!({"id": m["id"], "result": result});
        match m["method"].as_str() {
            Some("initialize") => Some(vec![answer(json!({}))]),
            Some("model/list") => Some(vec![answer(json!({"data": []}))]),
            Some("skills/list") => match skills.as_mut() {
                Some(queue) => {
                    let result = queue.pop_front().unwrap_or_else(|| json!({"data": []}));
                    Some(vec![answer(result)])
                }
                None => Some(Vec::new()),
            },
            Some("thread/compact/start") => Some(vec![
                answer(json!({})),
                json!({"method": "turn/started", "params": {"threadId": "t1", "turn": {"id": "cu1"}}}),
                json!({"method": "item/completed", "params": {"threadId": "t1", "turnId": "cu1", "item": {"type": "contextCompaction", "id": "k1"}}}),
                json!({"method": "thread/compacted", "params": {"threadId": "t1", "turnId": "cu1"}}),
                json!({"method": "turn/completed", "params": {"threadId": "t1", "turn": {"id": "cu1", "status": "completed"}}}),
            ]),
            Some("thread/start") => {
                Some(vec![answer(json!({"thread": {"id": "t1"}, "model": "m"}))])
            }
            Some("thread/fork") => {
                Some(vec![answer(json!({"thread": {"id": "t2"}, "model": "m"}))])
            }
            Some("turn/start") => {
                turns += 1;
                let id = format!("u{turns}");
                let after = turn(
                    &id,
                    m["params"]["input"][0]["text"].as_str().unwrap_or_default(),
                )?;
                let mut replies = vec![answer(json!({"turn": {"id": id}}))];
                replies.extend(after);
                // The turn's end can come before the answer that names it.
                if m["params"]["input"][0]["text"] == "early" {
                    replies.rotate_left(1);
                }
                Some(replies)
            }
            Some("turn/interrupt") => Some(vec![
                answer(json!({})),
                completed(m["params"]["turnId"].as_str().unwrap(), "interrupted"),
            ]),
            Some("thread/sample") => Some(vec![answer(json!({"responseId": "r", "sourceTurnId": m["params"]["expectedTurnId"], "text": "run the tests"}))]),
            Some("turn/steer") => Some(vec![
                answer(json!({"turnId": "u1"})),
                completed("u1", "completed"),
            ]),
            _ => Some(Vec::new()),
        }
    });
    let codex = Arc::new(Codex::over(reader, writer));
    let events = codex.take_events().unwrap();
    codex.open(std::path::Path::new("/work"), None).unwrap();
    (codex, events, seen)
}

pub(crate) fn sent(seen: &Seen, method: &str) -> Vec<Value> {
    seen.lock()
        .unwrap()
        .iter()
        .filter(|m| m["method"] == method)
        .map(|m| m["params"].clone())
        .collect()
}

#[test]
fn codex_send_ends_once_and_refuses_a_second() {
    let (codex, events, _) = codex(|id, text| {
        Some(if text == "wait" {
            Vec::new()
        } else {
            vec![completed(id, "completed"), completed(id, "completed")]
        })
    });
    codex.send("t1", 4, "hi", &[]).unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (4, Ok(StopReason::EndTurn)));
    assert_eq!(ends(&quiet(&events)), 0);
    codex.send("t1", 5, "wait", &[]).unwrap();
    assert!(codex.send("t1", 6, "too soon", &[]).is_err());
    assert!(codex.prompt("t1", "too soon").is_err());
}

#[test]
fn codex_a_late_completion_never_ends_the_next_turn() {
    let (codex, events, _) = codex(|id, _| {
        Some(match id {
            "u2" => vec![completed("u1", "completed")],
            _ => Vec::new(),
        })
    });
    codex.send("t1", 1, "one", &[]).unwrap();
    codex.cancel("t1").unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (1, Ok(StopReason::Cancelled)));
    codex.send("t1", 2, "two", &[]).unwrap();
    assert_eq!(ends(&quiet(&events)), 0);
    codex.cancel("t1").unwrap();
    assert_eq!(until_end(&events).1, 2);
}

#[test]
fn codex_a_turn_done_before_its_start_is_answered_still_ends() {
    let (codex, events, _) = codex(|id, _| {
        Some(vec![
            completed("another", "failed"),
            completed(id, "completed"),
        ])
    });
    codex.send("t1", 1, "early", &[]).unwrap();
    let (_, turn, result) = until_end(&events);
    assert_eq!((turn, result), (1, Ok(StopReason::EndTurn)));
}

#[test]
fn claude_a_stop_that_drops_a_queued_steer_reads_as_stopped() {
    let mut first = String::new();
    let (claude, events, _) = claude(move |text, id| match text {
        "start" => {
            first = id.to_string();
            Some(vec![state_of(id, "started")])
        }
        "interrupt" => Some(vec![state_of(id, "cancelled")]),
        _ => Some(vec![state_of(id, "queued"), result_of(&[&first])]),
    });
    claude.send("s", 1, "start", &[]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    claude.steer("s", 1, "and this").unwrap();
    assert_eq!(ends(&quiet(&events)), 0);
    claude.cancel("s").unwrap();
    assert_eq!(until_end(&events).2, Ok(StopReason::Cancelled));
}

#[test]
fn codex_exiting_mid_turn_ends_the_turn_once() {
    let (codex, events, _) = codex(|_, text| (text != "die").then(Vec::new));
    // Either the send fails or the turn ends, never both.
    let sent = codex.send("t1", 1, "die", &[]);
    let after = quiet(&events);
    assert_eq!(ends(&after) + usize::from(sent.is_err()), 1, "{after:?}");
    assert!(after.iter().any(|e| matches!(e, Event::Exited)));
    assert!(codex.send("t1", 2, "anyone?", &[]).is_err());
    assert_eq!(ends(&quiet(&events)), 0);
}

#[test]
fn codex_exiting_after_accepting_the_turn_ends_it() {
    let (codex, events, _) = codex(|_, text| (text != "die").then(Vec::new));
    codex.send("t1", 1, "go", &[]).unwrap();
    // The fake exits when the second thread asks for a turn.
    let _ = codex.send("t2", 9, "die", &[]);
    let after = quiet(&events);
    let of_first = after
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::TurnEnded {
                    turn: 1,
                    result: Err(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(of_first, 1, "{after:?}");
}

#[test]
fn codex_steers_the_running_turn() {
    let (codex, events, seen) = codex(|_, _| Some(Vec::new()));
    codex.send("t1", 1, "start", &[]).unwrap();
    assert!(codex.steer("t1", 2, "wrong turn").is_err());
    codex.steer("t1", 1, "and this").unwrap();
    assert_eq!(until_end(&events).1, 1);
    let steer = &sent(&seen, "turn/steer")[0];
    assert_eq!(
        (&steer["expectedTurnId"], &steer["input"][0]["text"]),
        (&json!("u1"), &json!("and this"))
    );
    assert!(codex.steer("t1", 1, "too late").is_err());
}

#[test]
fn codex_sends_images_as_local_images_and_names_other_files() {
    let (codex, _events, seen) = codex(|_, _| Some(Vec::new()));
    codex
        .send(
            "t1",
            1,
            "look",
            &["/p/shot.jpg".into(), "/p/notes.txt".into()],
        )
        .unwrap();
    let input = sent(&seen, "turn/start")[0]["input"].clone();
    assert_eq!(input[0]["text"], "look\n\nAttached files:\n/p/notes.txt");
    assert_eq!(
        input[1],
        json!({"type": "localImage", "path": "/p/shot.jpg"})
    );
}

#[test]
fn codex_access_travels_with_each_turn() {
    let (codex, events, seen) = codex(|id, _| Some(vec![completed(id, "completed")]));
    codex.send("t1", 1, "as configured", &[]).unwrap();
    assert!(until_end(&events).2.is_ok());
    for (turn, level) in [(2, "plan"), (3, "ask"), (4, "accept_edits"), (5, "full")] {
        let options = codex
            .set_option("t1", &SetVia::Mode, level)
            .unwrap()
            .unwrap();
        assert_eq!(options.mode.unwrap().current, level);
        codex.send("t1", turn, "go", &[]).unwrap();
        assert!(until_end(&events).2.is_ok());
    }
    let turns = sent(&seen, "turn/start");
    assert!(turns[0].get("approvalPolicy").is_none() && turns[0].get("sandboxPolicy").is_none());
    let asked: Vec<(&str, &str)> = turns[1..]
        .iter()
        .map(|t| {
            (
                t["approvalPolicy"].as_str().unwrap(),
                t["sandboxPolicy"]["type"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        asked,
        [
            ("never", "readOnly"),
            ("untrusted", "workspaceWrite"),
            ("untrusted", "workspaceWrite"),
            ("never", "dangerFullAccess")
        ]
    );
}

#[test]
fn codex_accepting_edits_allows_only_the_folders_files() {
    let change = |id: &str, path: &str| {
        let changes = json!([{"path": path, "kind": {"type": "update"}, "diff": "+a\n"}]);
        vec![
            item(
                "item/started",
                "t1",
                json!({"type": "fileChange", "id": id, "status": "inProgress", "changes": changes}),
            ),
            json!({"id": id, "method": "item/fileChange/requestApproval", "params": {"threadId": "t1", "turnId": "u1", "itemId": id}}),
        ]
    };
    let (codex, events, seen) = codex(move |_, _| {
        Some(
            [
                change("in", "/work/a.rs"),
                change("out", "/etc/hosts"),
                change("up", "/work/../etc/hosts"),
            ]
            .concat(),
        )
    });
    codex
        .set_option("t1", &SetVia::Mode, "accept_edits")
        .unwrap();
    codex.send("t1", 1, "edit", &[]).unwrap();
    let asked: Vec<String> = quiet(&events)
        .into_iter()
        .filter_map(|e| match e {
            Event::Permission(request) => Some(request.tool.id),
            _ => None,
        })
        .collect();
    assert_eq!(asked, ["out", "up"]);
    let answers: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|m| m["result"]["decision"] == "accept")
        .cloned()
        .collect();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0]["id"], "in");
}

#[test]
fn codex_reports_live_output_exit_codes_subagents_and_pictures() {
    let (codex, events, _) = codex(|id, _| {
        let command = |status: &str, code: Value| json!({"type": "commandExecution", "id": "c1", "command": "ls", "status": status, "exitCode": code});
        let delta = |text: &str| json!({"method": "item/commandExecution/outputDelta", "params": {"threadId": "t1", "turnId": "u1", "itemId": "c1", "delta": text}});
        Some(vec![
            item("item/started", "t1", command("inProgress", Value::Null)),
            delta("a\n"),
            delta("b\n"),
            item("item/completed", "t1", command("failed", json!(2))),
            item(
                "item/completed",
                "t1",
                json!({"type": "collabAgentToolCall", "id": "spawn", "tool": "spawnAgent", "status": "completed",
                "prompt": "look around", "senderThreadId": "t1", "receiverThreadIds": ["child"], "agentsStates": {}}),
            ),
            json!({"method": "item/agentMessage/delta", "params": {"threadId": "child", "turnId": "c", "itemId": "m", "delta": "child chatter"}}),
            item(
                "item/started",
                "child",
                json!({"type": "mcpToolCall", "id": "k", "server": "s", "tool": "shot", "status": "completed",
                "result": {"content": [{"type": "image", "data": "AA==", "mimeType": "image/png"}]}}),
            ),
            completed("child-turn", "completed").as_object().map(|m| {
                let mut m = m.clone();
                m["params"]["threadId"] = json!("child");
                Value::Object(m)
            })?,
            completed(id, "completed"),
        ])
    });
    codex.send("t1", 1, "go", &[]).unwrap();
    let (before, turn, _) = until_end(&events);
    assert_eq!(turn, 1);
    assert!(before
        .iter()
        .all(|e| matches!(e, Event::Update { session_id, .. } if session_id == "t1")));
    let seen = updates(&before);
    assert!(!seen.iter().any(|u| matches!(u, Update::AgentText { .. })));
    let mut call = ToolCall::default();
    for update in &seen {
        match update {
            Update::ToolCall(first) if first.id == "c1" => call = first.clone(),
            Update::ToolPatch(patch) if patch.id == "c1" && patch.output_delta.is_some() => {
                call.apply(patch.clone())
            }
            _ => {}
        }
    }
    assert_eq!(call.content, vec![ToolContent::Text("a\nb\n".into())]);
    assert!(seen
        .iter()
        .any(|u| matches!(u, Update::ToolPatch(p) if p.exit_code == Some(2))));
    let child = seen.iter().find_map(|u| match u {
        Update::ToolCall(call) if call.id == "k" => Some(call.clone()),
        _ => None,
    });
    let child = child.expect("the subagent's step");
    assert_eq!(child.parent.as_deref(), Some("spawn"));
    assert_eq!(
        child.images,
        vec![ToolImage::Data {
            media_type: "image/png".into(),
            data: "AA==".into()
        }]
    );
}

/// Real Claude Code, two tiny messages on its cheapest model: `cargo test -p
/// dragent_acp a_real_claude_chat -- --ignored --nocapture`.
#[test]
#[ignore]
fn a_real_claude_chat_sends_asks_and_stops() {
    let dir = folder("live-chat");
    let agent = crate::start("claude", std::path::Path::new("claude"), &[], &dir, &[]).unwrap();
    let events = agent.take_events().unwrap();
    agent.set_option("", &SetVia::Model, "haiku").unwrap();
    agent.set_option("", &SetVia::Mode, "ask").unwrap();
    let session = agent.open(&dir, None).unwrap();
    println!("models {:?}", session.options.model.map(|p| p.choices.len()));

    let wait = |deadline: u64, stop_at_question: bool| {
        let until = std::time::Instant::now() + Duration::from_secs(deadline);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            match events.recv_timeout(left).expect("the turn never ended") {
                Event::Update { update, .. } => println!("{update:?}"),
                Event::Permission(request) => {
                    println!("asks: {} {:?}", request.tool.title, request.options);
                    if stop_at_question {
                        agent.cancel(&session.id).unwrap();
                    } else {
                        let allow = request.options.iter().find(|o| o.kind == "allow_once").unwrap();
                        agent.answer_permission(&request.request, Some(&allow.id)).unwrap();
                    }
                }
                Event::TurnEnded { turn, result, .. } => return (turn, result),
                Event::Exited => panic!("it exited: {:?}", agent.error_output()),
                other => println!("{other:?}"),
            }
        }
    };
    let ask = "Create the file note.txt containing exactly: hi. Use the Write tool, then say done.";
    agent.send(&session.id, 1, ask, &[]).unwrap();
    assert_eq!(wait(120, false), (1, Ok(StopReason::EndTurn)));
    assert_eq!(std::fs::read_to_string(dir.join("note.txt")).unwrap().trim(), "hi");

    let again = "Create the file second.txt containing: no. Use the Write tool.";
    agent.send(&session.id, 2, again, &[]).unwrap();
    assert_eq!(wait(120, true), (2, Ok(StopReason::Cancelled)));
    assert!(!dir.join("second.txt").exists());
    agent.shutdown();
}

#[test]
fn codex_is_asked_what_could_be_said_next_after_a_turn_that_ended() {
    let (codex, events, seen) = codex(|id, text| Some(vec![completed(id, if text == "stop" { "interrupted" } else { "completed" })]));
    codex.send("t1", 1, "hi", &[]).unwrap();
    until_end(&events).2.unwrap();
    quiet(&events);
    assert!(sent(&seen, "thread/sample").is_empty(), "not when it is switched off");
    codex.ask_what_is_next();
    codex.send("t1", 2, "stop", &[]).unwrap();
    until_end(&events).2.unwrap();
    quiet(&events);
    assert!(sent(&seen, "thread/sample").is_empty(), "a stopped turn has no next");
    codex.send("t1", 3, "hi", &[]).unwrap();
    until_end(&events).2.unwrap();
    let after = updates(&quiet(&events));
    assert!(after.contains(&Update::Suggestion("run the tests".into())), "{after:?}");
    let asked = sent(&seen, "thread/sample");
    assert_eq!((asked.len(), asked[0]["expectedTurnId"].as_str()), (1, Some("u3")));
}
