//! Factory Droid: `sessions/<cwd key>/<id>.jsonl` under `~/.factory`
//! (or `$FACTORY_HOME_OVERRIDE/.factory`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::more::timestamp_any;
use super::{add, clip, person_text, safe_id, settle, sorted_dirs, tool_row, Row};

pub(super) fn home() -> Option<PathBuf> {
    let named = |var: &str| {
        std::env::var_os(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(path) = named("FACTORY_HOME_OVERRIDE") {
        if path.file_name().is_some_and(|name| name == ".factory") || path.join("sessions").is_dir()
        {
            return Some(path);
        }
        return Some(path.join(".factory"));
    }
    if let Some(path) = named("FACTORY_HOME") {
        if path.file_name().is_some_and(|name| name == ".factory") || path.join("sessions").is_dir()
        {
            return Some(path);
        }
        return Some(path.join(".factory"));
    }
    super::home().map(|home| home.join(".factory"))
}

pub(super) fn locate(base: &Path, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let sessions = base.join("sessions");
    let name = format!("{id}.jsonl");
    let flat = sessions.join(&name);
    if flat.is_file() {
        return Some(flat);
    }
    sorted_dirs(&sessions).into_iter().find_map(|dir| {
        let path = dir.join(&name);
        path.is_file().then_some(path)
    })
}

pub(super) fn parse(lines: &[String]) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) != Some("message") {
            continue;
        }
        if value.get("hookEventName").is_some() {
            continue;
        }
        let Some(message) = value.get("message") else {
            continue;
        };
        if message.get("hookEventName").is_some() {
            continue;
        }
        if let Some(visibility) = message.get("visibility").and_then(|v| v.as_str()) {
            if !matches!(visibility, "" | "visible") {
                continue;
            }
        }
        let role = message
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let at = timestamp_any(&value).or_else(|| timestamp_any(message));
        let content = message.get("content");
        match (role, content) {
            ("user", Some(Value::String(text))) => {
                if let Some(text) = person_text(text) {
                    add(&mut rows, index, "user", text, at);
                }
            }
            ("user", Some(Value::Array(blocks))) => {
                for block in blocks {
                    match block
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                    {
                        "text" => {
                            let text = block
                                .get("text")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            if let Some(text) = person_text(text) {
                                add(&mut rows, index, "user", text, at);
                            }
                        }
                        "tool_result" => {
                            let error =
                                block.get("is_error").and_then(|v| v.as_bool()) == Some(true);
                            settle(
                                &mut rows,
                                block.get("tool_use_id").and_then(|v| v.as_str()),
                                error,
                            );
                        }
                        _ => {}
                    }
                }
            }
            ("assistant", Some(Value::String(text))) => {
                if !text.trim().is_empty() {
                    add(&mut rows, index, "assistant", clip(text), at);
                }
            }
            ("assistant", Some(Value::Array(blocks))) => {
                for block in blocks {
                    match block
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                    {
                        "text" => {
                            let text = block
                                .get("text")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            if !text.trim().is_empty() {
                                add(&mut rows, index, "assistant", clip(text), at);
                            }
                        }
                        "tool_use" => {
                            let name = block
                                .get("name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("tool")
                                .to_string();
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            let call = block.get("id").and_then(|v| v.as_str()).map(str::to_string);
                            let id = format!("{index}.{}", rows.len());
                            rows.push(tool_row(id, name, &input, at, call));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn droid_sessions_read_as_a_conversation() {
        let rows = parse(&lines(concat!(
            r#"{"type":"session_start","id":"s1","cwd":"/tmp/work"}"#,
            "\n",
            r#"{"type":"message","id":"m1","timestamp":"2026-11-14T10:00:00Z","message":{"role":"user","content":[{"type":"text","text":"Fix it"}]}}"#,
            "\n",
            r#"{"type":"message","id":"m2","timestamp":"2026-11-14T10:00:01Z","message":{"role":"user","visibility":"llm_only","content":[{"type":"text","text":"injected"}]}}"#,
            "\n",
            r#"{"type":"message","id":"m3","timestamp":"2026-11-14T10:00:02Z","message":{"role":"user","hookEventName":"SessionStart","content":[]}}"#,
            "\n",
            r#"{"type":"message","id":"m4","timestamp":"2026-11-14T10:00:03Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"Looking."},{"type":"tool_use","id":"t1","name":"Edit","input":{"file_path":"/x/a.ts","old_string":"a","new_string":"a\nb"}}]}}"#,
            "\n",
            r#"{"type":"message","id":"m5","timestamp":"2026-11-14T10:00:04Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#,
            "\n",
            r#"{"type":"message","id":"m6","timestamp":"2026-11-14T10:00:05Z","message":{"role":"assistant","content":[{"type":"tool_use","id":"t2","name":"Read","input":{"file_path":"/x/b.ts"}}]}}"#,
            "\n",
            r#"{"type":"message","id":"m7","timestamp":"2026-11-14T10:00:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t2","content":"err","is_error":true}]}}"#,
            "\n",
            r#"{"type":"message","id":"m8","timestamp":"2026-11-14T10:00:07Z","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}]}}"#,
            "\n",
            r#"{"type":"message","id":"m9","timestamp":"2026-11-14T10:00:08Z","message":{"role":"assistant","content":"half"#,
        )));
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
                )
            })
            .collect();
        assert_eq!(
            view,
            vec![
                ("user", "Fix it", None, false, None, None, None),
                ("assistant", "Looking.", None, false, None, None, None),
                (
                    "tool",
                    "/x/a.ts",
                    Some("Edit"),
                    false,
                    Some("/x/a.ts"),
                    Some(2),
                    Some(1),
                ),
                (
                    "tool",
                    "/x/b.ts",
                    Some("Read"),
                    true,
                    Some("/x/b.ts"),
                    None,
                    None,
                ),
                ("assistant", "Fixed.", None, false, None, None, None),
            ]
        );
        assert_eq!(rows[0].at, Some(1_794_650_400_000));
    }

    #[test]
    fn droid_sessions_are_found_by_id() {
        let base = std::env::temp_dir().join(format!("transcript-droid-{}", std::process::id()));
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        let dir = base.join("sessions").join("-tmp-work");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("{id}.jsonl"));
        std::fs::write(&file, "{}").unwrap();
        assert_eq!(locate(&base, id), Some(file));
        assert_eq!(locate(&base, "../x"), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
