//! Pi and Oh My Pi: `<agent dir>/sessions/<project>/<timestamp>_<id>.jsonl`,
//! a tree of entries linked by `id`/`parentId`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::more::timestamp_any;
use super::{add, clip, person_text, safe_id, settle, sorted_dirs, tool_row, Row};

pub(super) fn locate(base: &Path, id: &str, _omp: bool) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let sessions = std::env::var_os("PI_CODING_AGENT_SESSION_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| base.join("sessions"));
    let suffix = format!("_{id}.jsonl");
    let exact = format!("{id}.jsonl");
    let matches = |path: &Path| {
        if !path.is_file() {
            return false;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if name != exact && !name.ends_with(&suffix) {
            return false;
        }
        session_id(path).is_none_or(|found| found.as_str() == id)
    };
    let mut dirs = vec![sessions.clone()];
    dirs.extend(sorted_dirs(&sessions));
    dirs.into_iter().find_map(|dir| {
        std::fs::read_dir(&dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .find(|path| matches(path))
    })
}

/// The id in the first `{"type":"session",...}` header, skipping a title slot.
fn session_id(path: &Path) -> Option<String> {
    use std::io::BufRead;
    let file = std::fs::File::open(path).ok()?;
    for line in std::io::BufReader::new(file).lines().take(4) {
        let Ok(line) = line else { break };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if value.get("type").and_then(|v| v.as_str()) == Some("session") {
            return value.get("id").and_then(|v| v.as_str()).map(str::to_string);
        }
    }
    None
}

pub(super) fn parse_pi(lines: &[String]) -> Vec<Row> {
    parse_tree(lines, false)
}

pub(super) fn parse_omp(lines: &[String]) -> Vec<Row> {
    parse_tree(lines, true)
}

fn parse_tree(lines: &[String], omp: bool) -> Vec<Row> {
    let entries: Vec<(usize, Value)> = lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            let value = serde_json::from_str::<Value>(line).ok()?;
            let kind = value.get("type").and_then(|v| v.as_str())?;
            (kind != "session" && kind != "title").then_some((index, value))
        })
        .collect();
    if entries.is_empty() {
        return Vec::new();
    }
    let mut ids: HashMap<String, usize> = HashMap::new();
    for (pos, (_, entry)) in entries.iter().enumerate() {
        if let Some(id) = entry.get("id").and_then(|v| v.as_str()) {
            ids.insert(id.to_string(), pos);
        }
    }
    let has_parents = entries
        .iter()
        .any(|(_, entry)| entry.get("parentId").and_then(|v| v.as_str()).is_some());
    let leaf = if omp {
        let last = &entries[entries.len() - 1].1;
        match last.get("activeLeafId") {
            Some(Value::Null) => None,
            Some(Value::String(id)) => ids.get(id).copied().or_else(|| {
                entries
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, (_, entry))| entry.get("activeLeafId").is_none())
                    .map(|(pos, _)| pos)
            }),
            Some(_) => entries
                .iter()
                .enumerate()
                .rev()
                .find(|(_, (_, entry))| entry.get("activeLeafId").is_none())
                .map(|(pos, _)| pos),
            None => Some(entries.len() - 1),
        }
    } else {
        Some(entries.len() - 1)
    };
    let branch: Vec<usize> = if !has_parents {
        (0..entries.len()).collect()
    } else {
        let Some(start) = leaf else {
            return Vec::new();
        };
        let mut path = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut current = Some(start);
        while let Some(pos) = current {
            if !seen.insert(pos) {
                break;
            }
            path.push(pos);
            current = entries[pos]
                .1
                .get("parentId")
                .and_then(|v| v.as_str())
                .and_then(|parent| ids.get(parent).copied());
        }
        path.reverse();
        path
    };
    let mut rows = Vec::new();
    for pos in branch {
        let (index, entry) = &entries[pos];
        let Some(message) = entry.get("message") else {
            continue;
        };
        let role = message
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let at = message
            .get("timestamp")
            .and_then(|v| v.as_i64())
            .or_else(|| timestamp_any(entry))
            .or_else(|| {
                entry
                    .get("timestamp")
                    .and_then(|v| v.as_str())
                    .and_then(super::rfc3339_millis)
            });
        match role {
            "user" => {
                if let Some(text) = person_text(&message_text(message.get("content"))) {
                    add(&mut rows, *index, "user", text, at);
                }
            }
            "assistant" => match message.get("content") {
                Some(Value::String(text)) => {
                    if !text.trim().is_empty() {
                        add(&mut rows, *index, "assistant", clip(text), at);
                    }
                }
                Some(Value::Array(blocks)) => {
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
                                    add(&mut rows, *index, "assistant", clip(text), at);
                                }
                            }
                            "toolCall" | "tool_use" => {
                                let name = block
                                    .get("name")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("tool")
                                    .to_string();
                                let input =
                                    match block.get("arguments").or_else(|| block.get("input")) {
                                        Some(Value::String(text)) => serde_json::from_str(text)
                                            .unwrap_or_else(|_| Value::String(text.clone())),
                                        Some(value) => value.clone(),
                                        None => Value::Null,
                                    };
                                let call =
                                    block.get("id").and_then(|v| v.as_str()).map(str::to_string);
                                let id = format!("{index}.{}", rows.len());
                                rows.push(tool_row(id, name, &input, at, call));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            },
            "toolResult" | "tool_result" => {
                let failed = message.get("isError").and_then(|v| v.as_bool()) == Some(true)
                    || message.get("is_error").and_then(|v| v.as_bool()) == Some(true);
                let call = message
                    .get("toolCallId")
                    .or_else(|| message.get("tool_use_id"))
                    .or_else(|| message.get("tool_call_id"))
                    .and_then(|v| v.as_str());
                settle(&mut rows, call, failed);
            }
            _ => {}
        }
    }
    rows
}

fn message_text(content: Option<&Value>) -> String {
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
    fn pi_sessions_follow_the_newest_leaf() {
        let rows = parse_pi(&lines(concat!(
            r#"{"type":"session","version":3,"id":"s1","timestamp":"2026-11-14T10:00:00.000Z","cwd":"/x"}"#,
            "\n",
            r#"{"type":"message","id":"a","parentId":null,"timestamp":"2026-11-14T10:00:01.000Z","message":{"role":"system","content":"prompt"}}"#,
            "\n",
            r#"{"type":"message","id":"b","parentId":"a","timestamp":"2026-11-14T10:00:02.000Z","message":{"role":"user","content":"Fix it","timestamp":1794650402000}}"#,
            "\n",
            r#"{"type":"message","id":"c","parentId":"b","timestamp":"2026-11-14T10:00:03.000Z","message":{"role":"user","content":"Abandoned","timestamp":1794650403000}}"#,
            "\n",
            r#"{"type":"message","id":"d","parentId":"c","timestamp":"2026-11-14T10:00:04.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Old answer"}],"timestamp":1794650404000}}"#,
            "\n",
            r#"{"type":"message","id":"e","parentId":"b","timestamp":"2026-11-14T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"Looking."},{"type":"toolCall","id":"t1","name":"edit","arguments":{"path":"src/a.ts","edits":[{"oldText":"a","newText":"a\nb"}]}},{"type":"toolCall","id":"t2","name":"bash","arguments":{"command":"npm test"}}],"stopReason":"toolUse","timestamp":1794650405000}}"#,
            "\n",
            r#"{"type":"message","id":"f","parentId":"e","timestamp":"2026-11-14T10:00:06.000Z","message":{"role":"toolResult","toolCallId":"t1","toolName":"edit","content":[{"type":"text","text":"ok"}],"isError":false,"timestamp":1794650406000}}"#,
            "\n",
            r#"{"type":"message","id":"g","parentId":"f","timestamp":"2026-11-14T10:00:07.000Z","message":{"role":"toolResult","toolCallId":"t2","toolName":"bash","content":[{"type":"text","text":"fail"}],"isError":true,"timestamp":1794650407000}}"#,
            "\n",
            r#"{"type":"message","id":"h","parentId":"g","timestamp":"2026-11-14T10:00:08.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}],"stopReason":"stop","timestamp":1794650408000}}"#,
            "\n",
            r#"{"type":"message","id":"i","parentId":"h","timestamp":"2026-11-14T10:00:09.000Z","message":{"role":"assistant","content":"half"#,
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
                    Some(1_794_650_402_000)
                ),
                (
                    "assistant",
                    "Looking.",
                    None,
                    false,
                    None,
                    None,
                    None,
                    Some(1_794_650_405_000)
                ),
                (
                    "tool",
                    "src/a.ts",
                    Some("edit"),
                    false,
                    Some("src/a.ts"),
                    Some(2),
                    Some(1),
                    Some(1_794_650_405_000)
                ),
                (
                    "tool",
                    "npm test",
                    Some("bash"),
                    true,
                    None,
                    None,
                    None,
                    Some(1_794_650_405_000)
                ),
                (
                    "assistant",
                    "Fixed.",
                    None,
                    false,
                    None,
                    None,
                    None,
                    Some(1_794_650_408_000)
                ),
            ]
        );
    }

    #[test]
    fn omp_sessions_follow_their_active_leaf() {
        let rows = parse_omp(&lines(concat!(
            r#"{"type":"title","v":1,"title":"t","pad":"   "}"#,
            "\n",
            r#"{"type":"session","version":3,"id":"s1","timestamp":"2026-11-14T10:00:00.000Z","cwd":"/x"}"#,
            "\n",
            r#"{"type":"message","id":"a","parentId":null,"timestamp":"2026-11-14T10:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"Fix it"}],"timestamp":1794650401000}}"#,
            "\n",
            r#"{"type":"message","id":"b","parentId":"a","timestamp":"2026-11-14T10:00:02.000Z","message":{"role":"assistant","content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"Looking."},{"type":"toolCall","id":"t1","name":"edit","arguments":{"path":"src/a.ts","edits":[{"oldText":"a","newText":"a\nb"}]}},{"type":"toolCall","id":"t2","name":"bash","arguments":{"command":"npm test"}}],"timestamp":1794650402000}}"#,
            "\n",
            r#"{"type":"message","id":"c","parentId":"b","timestamp":"2026-11-14T10:00:03.000Z","message":{"role":"toolResult","toolCallId":"t1","toolName":"edit","content":[{"type":"text","text":"ok"}],"isError":false,"timestamp":1794650403000}}"#,
            "\n",
            r#"{"type":"message","id":"d","parentId":"c","timestamp":"2026-11-14T10:00:04.000Z","message":{"role":"toolResult","toolCallId":"t2","toolName":"bash","content":[{"type":"text","text":"fail"}],"isError":true,"timestamp":1794650404000}}"#,
            "\n",
            r#"{"type":"message","id":"e","parentId":"d","timestamp":"2026-11-14T10:00:05.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Main reply"}],"timestamp":1794650405000}}"#,
            "\n",
            r#"{"type":"message","id":"f","parentId":"a","timestamp":"2026-11-14T10:00:06.000Z","message":{"role":"user","content":[{"type":"text","text":"Side branch"}],"timestamp":1794650406000}}"#,
            "\n",
            r#"{"type":"message","id":"g","parentId":"f","timestamp":"2026-11-14T10:00:07.000Z","message":{"role":"assistant","content":[{"type":"text","text":"Side answer"}],"timestamp":1794650407000}}"#,
            "\n",
            r#"{"type":"usage","id":"h","parentId":"g","timestamp":"2026-11-14T10:00:08.000Z","activeLeafId":"e","kind":"cache_warm"}"#,
            "\n",
            r#"{"type":"message","id":"i","parentId":"h","timestamp":"2026-11-14T10:00:09.000Z","message":{"role":"assistant","content":"half"#,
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
                    "src/a.ts",
                    Some("edit"),
                    false,
                    Some("src/a.ts"),
                    Some(2),
                    Some(1)
                ),
                ("tool", "npm test", Some("bash"), true, None, None, None),
                ("assistant", "Main reply", None, false, None, None, None),
            ]
        );
        assert_eq!(rows[0].at, Some(1_794_650_401_000));
    }

    #[test]
    fn pi_and_omp_sessions_are_found_by_id() {
        let base = std::env::temp_dir().join(format!("transcript-pi-{}", std::process::id()));
        let id = "0190a8f2-7c1e-7d11-9b1c-4d0c2c7f2a51";
        let dir = base.join("sessions").join("--tmp-x--");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("2026-11-14T10-00-00-000Z_{id}.jsonl"));
        let header = format!(
            r#"{{"type":"session","version":3,"id":"{id}","timestamp":"2026-11-14T10:00:00.000Z","cwd":"/x"}}"#
        );
        std::fs::write(
            &file,
            format!(
                "{}\n{}\n",
                r#"{"type":"title","v":1,"title":"t","pad":"   "}"#, header
            ),
        )
        .unwrap();
        assert_eq!(locate(&base, id, false), Some(file.clone()));
        assert_eq!(locate(&base, id, true), Some(file));
        assert_eq!(locate(&base, "../x", false), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
