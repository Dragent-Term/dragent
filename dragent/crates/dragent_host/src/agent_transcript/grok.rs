//! Grok Build: `$GROK_HOME/sessions/<encoded cwd>/<id>/`, where
//! `chat_history.jsonl` is the model log and `updates.jsonl` the ACP display
//! log with timestamps and tool statuses.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{
    add, clip, content_text, cursor_query, person_text, safe_id, settle, sorted_dirs, tool_row,
    Extent, Row,
};

pub(super) fn locate(base: &Path, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let sessions = base.join("sessions");
    let mut dirs = vec![sessions.join(id)];
    dirs.extend(
        sorted_dirs(&sessions)
            .into_iter()
            .map(|group| group.join(id)),
    );
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for name in ["chat_history.jsonl", "updates.jsonl"] {
            let path = dir.join(name);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub(super) fn read(path: &Path, extent: Extent) -> io::Result<Vec<Row>> {
    let lines = super::lines_of(path, extent)?;
    if path.file_name().and_then(|n| n.to_str()) == Some("updates.jsonl") {
        return Ok(parse_updates(&lines));
    }
    let updates_path = path.with_file_name("updates.jsonl");
    let updates = if updates_path.is_file() {
        super::lines_of(&updates_path, extent).unwrap_or_default()
    } else {
        Vec::new()
    };
    Ok(parse_chat(&lines, &updates))
}

#[derive(Default)]
struct Timeline {
    user_times: VecDeque<i64>,
    assistant_times: VecDeque<i64>,
    tool_times: HashMap<String, i64>,
    failed: HashSet<String>,
}

fn stamp(value: &Value) -> Option<i64> {
    if let Some(number) = value.as_f64() {
        return Some(if number.abs() < 100_000_000_000.0 {
            (number * 1000.0).round() as i64
        } else {
            number.round() as i64
        });
    }
    value.as_str().and_then(super::rfc3339_millis)
}

fn update_parts(value: &Value) -> Option<(&Value, Option<&Value>, Option<&Value>, Option<i64>)> {
    let params = value.get("params");
    let update = params
        .and_then(|p| p.get("update"))
        .or_else(|| value.get("update"))
        .unwrap_or(value);
    if update.get("sessionUpdate").is_none() {
        return None;
    }
    let params_meta = params.and_then(|p| p.get("_meta"));
    let update_meta = update.get("_meta");
    let at = params_meta
        .and_then(|m| m.get("agentTimestampMs"))
        .and_then(|v| v.as_i64())
        .or_else(|| {
            update_meta
                .and_then(|m| m.get("agentTimestampMs"))
                .and_then(|v| v.as_i64())
        })
        .or_else(|| value.get("timestamp").and_then(stamp));
    Some((update, params_meta, update_meta, at))
}

fn marker(params_meta: Option<&Value>, update_meta: Option<&Value>) -> String {
    params_meta
        .and_then(|m| m.get("promptId"))
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| (!v.is_null()).then(|| v.to_string()))
        })
        .or_else(|| {
            update_meta
                .and_then(|m| m.get("promptIndex"))
                .map(|v| v.to_string())
        })
        .unwrap_or_default()
}

fn timeline_from_updates(lines: &[String]) -> Timeline {
    let mut timeline = Timeline::default();
    let mut last_kind = String::new();
    let mut last_marker = String::new();
    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some((update, params_meta, update_meta, at)) = update_parts(&value) else {
            continue;
        };
        let kind = update
            .get("sessionUpdate")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let marker = marker(params_meta, update_meta);
        let changed = kind != last_kind || marker != last_marker;
        match kind.as_str() {
            "user_message_chunk" => {
                if changed {
                    if let Some(at) = at {
                        timeline.user_times.push_back(at);
                    }
                }
            }
            "agent_message_chunk" => {
                if changed {
                    if let Some(at) = at {
                        timeline.assistant_times.push_back(at);
                    }
                }
            }
            "tool_call" | "tool_call_update" => {
                if let Some(call_id) = update.get("toolCallId").and_then(|v| v.as_str()) {
                    if let Some(at) = at {
                        timeline.tool_times.entry(call_id.to_string()).or_insert(at);
                    }
                    if update.get("status").and_then(|v| v.as_str()) == Some("failed") {
                        timeline.failed.insert(call_id.to_string());
                    }
                }
            }
            _ => {}
        }
        last_kind = kind;
        last_marker = marker;
    }
    timeline
}

pub(super) fn parse_chat(chat: &[String], updates: &[String]) -> Vec<Row> {
    let mut timeline = timeline_from_updates(updates);
    let mut rows = Vec::new();
    for (index, line) in chat.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let line_at = value.get("timestamp").and_then(stamp);
        match value
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "user" => {
                let synthetic = value.get("synthetic_reason");
                if synthetic.is_some_and(|r| !r.is_null() && r.as_str() != Some("human")) {
                    continue;
                }
                let text = content_text(value.get("content"));
                let Some(text) = cursor_query(&text) else {
                    continue;
                };
                let at = timeline.user_times.pop_front().or(line_at);
                add(&mut rows, index, "user", text, at);
            }
            "assistant" => {
                let text = content_text(value.get("content"));
                if !text.trim().is_empty() {
                    let at = timeline.assistant_times.pop_front().or(line_at);
                    add(&mut rows, index, "assistant", clip(&text), at);
                }
                for call in value
                    .get("tool_calls")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    let name = call
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let input = match call.get("arguments") {
                        Some(Value::String(text)) => serde_json::from_str(text)
                            .unwrap_or_else(|_| Value::String(text.clone())),
                        Some(value) => value.clone(),
                        None => Value::Null,
                    };
                    let call_id = call.get("id").and_then(|v| v.as_str()).map(str::to_string);
                    let call_at = call_id
                        .as_deref()
                        .and_then(|id| timeline.tool_times.get(id).copied())
                        .or(line_at);
                    let row_id = format!("{index}.{}", rows.len());
                    rows.push(tool_row(row_id, name, &input, call_at, call_id));
                }
            }
            "tool_result" => {
                let call_id = value.get("tool_call_id").and_then(|v| v.as_str());
                let failed = value.get("is_error").and_then(|v| v.as_bool()) == Some(true)
                    || value.get("isError").and_then(|v| v.as_bool()) == Some(true)
                    || call_id.is_some_and(|id| timeline.failed.contains(id));
                settle(&mut rows, call_id, failed);
            }
            _ => {}
        }
    }
    for call_id in &timeline.failed {
        settle(&mut rows, Some(call_id.as_str()), true);
    }
    rows
}

fn update_text(update: &Value) -> String {
    match update.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => content_text(Some(&Value::Array(parts.clone()))),
        Some(Value::Object(part)) => part
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn flush_text(
    rows: &mut Vec<Row>,
    role: Option<&'static str>,
    text: &mut String,
    at: Option<i64>,
    index: usize,
) {
    if let Some(role) = role {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            if role == "user" {
                if let Some(text) = person_text(trimmed) {
                    add(rows, index, role, text, at);
                }
            } else {
                add(rows, index, role, clip(trimmed), at);
            }
        }
    }
    text.clear();
}

pub(super) fn parse_updates(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut pending_role: Option<&'static str> = None;
    let mut pending_text = String::new();
    let mut pending_marker = String::new();
    let mut pending_at: Option<i64> = None;
    let mut pending_index = 0;
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some((update, params_meta, update_meta, at)) = update_parts(&value) else {
            continue;
        };
        let kind = update
            .get("sessionUpdate")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        match kind {
            "user_message_chunk" | "agent_message_chunk" => {
                let role = if kind == "user_message_chunk" {
                    "user"
                } else {
                    "assistant"
                };
                let marker = marker(params_meta, update_meta);
                let text = update_text(update);
                if pending_role == Some(role) && pending_marker == marker {
                    pending_text.push_str(&text);
                } else {
                    flush_text(
                        &mut rows,
                        pending_role,
                        &mut pending_text,
                        pending_at,
                        pending_index,
                    );
                    pending_role = Some(role);
                    pending_marker = marker;
                    pending_at = at;
                    pending_index = index;
                    pending_text = text;
                }
            }
            "tool_call" => {
                flush_text(
                    &mut rows,
                    pending_role,
                    &mut pending_text,
                    pending_at,
                    pending_index,
                );
                pending_role = None;
                pending_marker.clear();
                let name = update
                    .get("_meta")
                    .and_then(|m| m.get("x.ai/tool"))
                    .and_then(|t| t.get("name"))
                    .and_then(|v| v.as_str())
                    .or_else(|| update.get("title").and_then(|v| v.as_str()))
                    .unwrap_or("tool")
                    .to_string();
                let input = update
                    .get("rawInput")
                    .or_else(|| update.get("input"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let call = update
                    .get("toolCallId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let id = format!("{index}.{}", rows.len());
                rows.push(tool_row(id, name, &input, at, call));
            }
            "tool_call_update" => {
                let call_id = update.get("toolCallId").and_then(|v| v.as_str());
                let status = update
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default();
                if matches!(status, "completed" | "failed" | "cancelled") {
                    settle(&mut rows, call_id, status == "failed");
                }
            }
            _ => {}
        }
    }
    flush_text(
        &mut rows,
        pending_role,
        &mut pending_text,
        pending_at,
        pending_index,
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn grok_chat_reads_as_a_conversation() {
        let chat = lines(concat!(
            r#"{"type":"system","content":"prompt"}"#,
            "\n",
            r#"{"type":"user","synthetic_reason":"project_instructions","content":[{"type":"text","text":"<user_info>ctx</user_info>"}]}"#,
            "\n",
            r#"{"type":"user","content":[{"type":"text","text":"<user_query>Fix it</user_query>"}]}"#,
            "\n",
            r#"{"type":"reasoning","summary":[{"type":"summary_text","text":"hidden"}]}"#,
            "\n",
            r#"{"type":"assistant","content":"Looking.","tool_calls":[{"id":"c1","name":"search_replace","arguments":"{\"file_path\":\"/x/a.ts\",\"old_string\":\"a\",\"new_string\":\"a\\nb\"}"},{"id":"c2","name":"run_terminal_command","arguments":"{\"command\":\"npm test\"}"}]}"#,
            "\n",
            r#"{"type":"tool_result","tool_call_id":"c1","content":"ok"}"#,
            "\n",
            r#"{"type":"tool_result","tool_call_id":"c2","content":"fail"}"#,
            "\n",
            r#"{"type":"assistant","content":"Fixed."}"#,
            "\n",
            r#"{"type":"assistant","content":"half"#,
        ));
        let updates = lines(concat!(
            r#"{"timestamp":1794650400,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Fix it"}},"_meta":{"agentTimestampMs":1794650400000}}}"#,
            "\n",
            r#"{"timestamp":1794650401,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking."}},"_meta":{"agentTimestampMs":1794650401000}}}"#,
            "\n",
            r#"{"timestamp":1794650402,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Edit","rawInput":{"file_path":"/x/a.ts"}},"_meta":{"agentTimestampMs":1794650402000}}}"#,
            "\n",
            r#"{"timestamp":1794650403,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"c2","status":"failed","rawOutput":"fail"},"_meta":{"agentTimestampMs":1794650403000}}}"#,
            "\n",
            r#"{"timestamp":1794650404,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Fixed."}},"_meta":{"agentTimestampMs":1794650404000}}}"#,
        ));
        let rows = parse_chat(&chat, &updates);
        let view: Vec<_> = rows
            .iter()
            .map(|r| {
                (
                    r.role,
                    r.text.as_str(),
                    r.tool.as_deref(),
                    r.error,
                    r.path.as_deref(),
                    r.added,
                    r.removed,
                    r.at,
                )
            })
            .collect();
        assert_eq!(
            view,
            vec![
                (
                    "user",
                    "Fix it",
                    None,
                    false,
                    None,
                    None,
                    None,
                    Some(1_794_650_400_000)
                ),
                (
                    "assistant",
                    "Looking.",
                    None,
                    false,
                    None,
                    None,
                    None,
                    Some(1_794_650_401_000)
                ),
                (
                    "tool",
                    "/x/a.ts",
                    Some("search_replace"),
                    false,
                    Some("/x/a.ts"),
                    Some(2),
                    Some(1),
                    Some(1_794_650_402_000)
                ),
                (
                    "tool",
                    "npm test",
                    Some("run_terminal_command"),
                    true,
                    None,
                    None,
                    None,
                    Some(1_794_650_403_000)
                ),
                (
                    "assistant",
                    "Fixed.",
                    None,
                    false,
                    None,
                    None,
                    None,
                    Some(1_794_650_404_000)
                ),
            ]
        );
    }

    #[test]
    fn grok_updates_alone_read_as_a_conversation() {
        let rows = parse_updates(&lines(concat!(
            r#"{"timestamp":1794650400,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"user_message_chunk","content":{"type":"text","text":"Fix it"}},"_meta":{"agentTimestampMs":1794650400000}}}"#,
            "\n",
            r#"{"timestamp":1794650401,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Looking."}},"_meta":{"agentTimestampMs":1794650401000}}}"#,
            "\n",
            r#"{"timestamp":1794650402,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Bash","rawInput":{"command":"ls"}},"_meta":{"agentTimestampMs":1794650402000}}}"#,
            "\n",
            r#"{"timestamp":1794650403,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"tool_call_update","toolCallId":"c1","status":"failed"},"_meta":{"agentTimestampMs":1794650403000}}}"#,
            "\n",
            r#"{"timestamp":1794650404,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"hidden"}},"_meta":{"agentTimestampMs":1794650404000}}}"#,
            "\n",
            r#"{"timestamp":1794650405,"method":"session/update","params":{"sessionId":"s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Done."}},"_meta":{"agentTimestampMs":1794650405000}}}"#,
            "\n",
            r#"{"timestamp":1794650406,"method":"session/update","params":{"sessionId":"s","update":"#,
        )));
        let view: Vec<_> = rows
            .iter()
            .map(|r| (r.role, r.text.as_str(), r.tool.as_deref(), r.error))
            .collect();
        assert_eq!(
            view,
            vec![
                ("user", "Fix it", None, false),
                ("assistant", "Looking.", None, false),
                ("tool", "ls", Some("Bash"), true),
                ("assistant", "Done.", None, false),
            ]
        );
    }

    #[test]
    fn grok_sessions_are_found_by_id() {
        let base = std::env::temp_dir().join(format!("transcript-grok-{}", std::process::id()));
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        let dir = base.join("sessions").join("-tmp-work").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let chat = dir.join("chat_history.jsonl");
        std::fs::write(&chat, "{}").unwrap();
        assert_eq!(locate(&base, id), Some(chat));
        std::fs::remove_file(dir.join("chat_history.jsonl")).unwrap();
        let updates = dir.join("updates.jsonl");
        std::fs::write(&updates, "{}").unwrap();
        assert_eq!(locate(&base, id), Some(updates));
        assert_eq!(locate(&base, "../x"), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
