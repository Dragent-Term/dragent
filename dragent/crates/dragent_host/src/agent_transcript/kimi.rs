//! Kimi Code CLI: `context.jsonl` under its share directory
//! (`KIMI_SHARE_DIR`, else `~/.kimi`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{add, clip, person_text, safe_id, settle, sorted_dirs, tool_row, Row};

pub(super) fn locate(base: &Path, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let sessions = base.join("sessions");
    let flat = format!("{id}.jsonl");
    let direct = [
        sessions.join(id).join("context.jsonl"),
        sessions.join(&flat),
        base.join("imported_sessions")
            .join(id)
            .join("context.jsonl"),
    ];
    if let Some(path) = direct.into_iter().find(|path| path.is_file()) {
        return Some(path);
    }
    sorted_dirs(&sessions).into_iter().find_map(|work_dir| {
        let nested = work_dir.join(id).join("context.jsonl");
        if nested.is_file() {
            return Some(nested);
        }
        let old = work_dir.join(&flat);
        old.is_file().then_some(old)
    })
}

pub(super) fn parse(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let role = value
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if role.starts_with('_') || role == "system" {
            continue;
        }
        match role {
            "user" => {
                let text = content_text(value.get("content"));
                if text.trim_start().starts_with("<system>") {
                    continue;
                }
                if let Some(text) = person_text(&text) {
                    add(&mut rows, index, "user", text, None);
                }
            }
            "assistant" => {
                let text = content_text(value.get("content"));
                if !text.trim().is_empty() {
                    add(&mut rows, index, "assistant", clip(&text), None);
                }
                for call in value
                    .get("tool_calls")
                    .and_then(|v| v.as_array())
                    .into_iter()
                    .flatten()
                {
                    let name = call
                        .pointer("/function/name")
                        .or_else(|| call.get("name"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let arguments = call
                        .pointer("/function/arguments")
                        .or_else(|| call.get("arguments"));
                    let input = match arguments {
                        Some(Value::String(text)) => serde_json::from_str(text)
                            .unwrap_or_else(|_| Value::String(text.clone())),
                        Some(value) => value.clone(),
                        None => Value::Null,
                    };
                    let call_id = call.get("id").and_then(|v| v.as_str()).map(str::to_string);
                    let id = format!("{index}.{}", rows.len());
                    rows.push(tool_row(id, name, &input, None, call_id));
                }
            }
            "tool" => {
                let text = content_text(value.get("content"));
                let error = text.trim_start().starts_with("<system>ERROR:");
                settle(
                    &mut rows,
                    value.get("tool_call_id").and_then(|v| v.as_str()),
                    error,
                );
            }
            _ => {}
        }
    }
    rows
}

fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| match part {
                Value::String(text) => Some(text.as_str()),
                _ => {
                    let kind = part.get("type").and_then(|t| t.as_str()).unwrap_or("text");
                    if kind == "text" {
                        part.get("text").and_then(|t| t.as_str())
                    } else {
                        None
                    }
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn kimi_context_reads_as_a_conversation() {
        let rows = parse(&lines(concat!(
            r#"{"role":"_system_prompt","content":"system"}"#,
            "\n",
            r#"{"role":"_checkpoint","id":0}"#,
            "\n",
            r#"{"role":"user","content":[{"type":"text","text":"Fix the bug"}]}"#,
            "\n",
            r#"{"role":"user","content":"<system>CHECKPOINT 0</system>"}"#,
            "\n",
            r#"{"role":"user","content":[{"type":"text","text":"<system-reminder>x</system-reminder>"}]}"#,
            "\n",
            r#"{"role":"assistant","content":[{"type":"think","think":"hidden"},{"type":"text","text":"Looking."}],"tool_calls":[{"type":"function","id":"c1","function":{"name":"Shell","arguments":"{\"command\":\"npm test\"}"}},{"type":"function","id":"c2","function":{"name":"ReadFile","arguments":"{\"path\":\"/x/a.ts\"}"}}]}"#,
            "\n",
            r#"{"role":"tool","tool_call_id":"c1","content":[{"type":"text","text":"ok"}]}"#,
            "\n",
            r#"{"role":"tool","tool_call_id":"c2","content":[{"type":"text","text":"<system>ERROR: no such file</system>"}]}"#,
            "\n",
            r#"{"role":"assistant","content":"Fixed."}"#,
            "\n",
            r#"{"role":"assistant","content":"half"#,
        )));
        let view: Vec<_> = rows
            .iter()
            .map(|r| (r.role, r.text.as_str(), r.tool.as_deref(), r.error))
            .collect();
        assert_eq!(
            view,
            vec![
                ("user", "Fix the bug", None, false),
                ("assistant", "Looking.", None, false),
                ("tool", "npm test", Some("Shell"), false),
                ("tool", "/x/a.ts", Some("ReadFile"), true),
                ("assistant", "Fixed.", None, false),
            ]
        );
    }

    #[test]
    fn kimi_sessions_are_found_by_id() {
        let base = std::env::temp_dir().join(format!("transcript-kimi-{}", std::process::id()));
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        let dir = base.join("sessions").join("hash").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("context.jsonl");
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(locate(&base, id), Some(file));
        assert_eq!(locate(&base, "../x"), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
