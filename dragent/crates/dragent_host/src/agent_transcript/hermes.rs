//! Hermes Agent: `state.db` under `$HERMES_HOME` (else `~/.hermes`), with
//! `sessions` and `messages` tables; older sessions may be JSONL divert files
//! under `sessions/<id>.jsonl` or JSON snapshots.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{add, clip, content_text, person_text, safe_id, settle, tool_row, Extent, Row};

pub(super) fn home() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        if let Some(dir) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(dir).join("hermes"));
        }
    }
    super::home().map(|home| home.join(".hermes"))
}

pub(super) fn profile_home(dir: &Path) -> PathBuf {
    if cfg!(windows) {
        dir.join("AppData").join("Local").join("hermes")
    } else {
        dir.join(".hermes")
    }
}

pub(super) fn locate(base: &Path, id: &str) -> Option<PathBuf> {
    if !safe_id(id) {
        return None;
    }
    let db = base.join("state.db");
    if db.is_file() {
        return Some(db);
    }
    let sessions = base.join("sessions");
    [
        sessions.join(format!("{id}.jsonl")),
        sessions.join(format!("{id}.json")),
        sessions.join(format!("session_{id}.json")),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

pub(super) fn read(path: &Path, session: Option<&str>, extent: Extent) -> io::Result<Vec<Row>> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if name.ends_with(".jsonl") {
        let lines = super::lines_of(path, extent)?;
        let mut rows = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let Ok(value) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            push_from_value(&mut rows, index, &value);
        }
        return Ok(rows);
    }
    if name.ends_with(".json") {
        let text = std::fs::read_to_string(path)?;
        return Ok(parse_snapshot(&text));
    }
    read_db(path, session.unwrap_or_default(), extent)
}

fn parse_snapshot(text: &str) -> Vec<Row> {
    let Ok(value) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let list = value
        .get("messages")
        .and_then(|v| v.as_array())
        .or_else(|| value.as_array());
    let mut rows = Vec::new();
    for (index, message) in list.into_iter().flatten().enumerate() {
        push_from_value(&mut rows, index, message);
    }
    rows
}

fn hermes_time(value: &Value) -> Option<i64> {
    let stamp = value.get("timestamp")?;
    if let Some(number) = stamp.as_f64() {
        return Some(if number.abs() < 100_000_000_000.0 {
            (number * 1000.0).round() as i64
        } else {
            number.round() as i64
        });
    }
    stamp.as_str().and_then(super::rfc3339_millis)
}

fn hermes_content(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(raw)) => decode_content(raw),
        Some(value) => content_text(Some(value)),
        None => String::new(),
    }
}

fn decode_content(raw: &str) -> String {
    if let Some(json) = raw.strip_prefix("\0json:") {
        if let Ok(value) = serde_json::from_str::<Value>(json) {
            return content_text(Some(&value));
        }
    }
    raw.to_string()
}

fn push_from_value(rows: &mut Vec<Row>, index: usize, value: &Value) {
    let role = value
        .get("role")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let content = hermes_content(value.get("content"));
    let tool_calls = value.get("tool_calls");
    let tool_call_id = value.get("tool_call_id").and_then(|v| v.as_str());
    let disposition = value.get("effect_disposition").and_then(|v| v.as_str());
    let failed_hint = value.get("is_error").and_then(|v| v.as_bool()) == Some(true);
    let at = hermes_time(value);
    push_message(
        rows,
        index,
        role,
        content,
        tool_calls,
        tool_call_id,
        disposition,
        failed_hint,
        at,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_message(
    rows: &mut Vec<Row>,
    index: usize,
    role: &str,
    content: String,
    tool_calls: Option<&Value>,
    tool_call_id: Option<&str>,
    disposition: Option<&str>,
    failed_hint: bool,
    at: Option<i64>,
) {
    match role {
        "user" => {
            if let Some(text) = person_text(&content) {
                add(rows, index, "user", text, at);
            }
        }
        "assistant" => {
            if !content.trim().is_empty() {
                add(rows, index, "assistant", clip(&content), at);
            }
            let calls: Vec<Value> = match tool_calls {
                Some(Value::Array(list)) => list.clone(),
                Some(Value::String(text)) => {
                    serde_json::from_str::<Vec<Value>>(text).unwrap_or_default()
                }
                _ => Vec::new(),
            };
            for call in calls {
                let id = call.get("id").and_then(|v| v.as_str()).map(str::to_string);
                let name = call
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .or_else(|| call.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("tool")
                    .to_string();
                let arguments = call
                    .get("function")
                    .and_then(|f| f.get("arguments"))
                    .or_else(|| call.get("arguments"))
                    .or_else(|| call.get("input"));
                let input = match arguments {
                    Some(Value::String(text)) => {
                        serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
                    }
                    Some(value) => value.clone(),
                    None => Value::Null,
                };
                let row_id = format!("{index}.{}", rows.len());
                rows.push(tool_row(row_id, name, &input, at, id));
            }
        }
        "tool" => {
            let error = failed_hint || failed_tool(&content, disposition);
            settle(rows, tool_call_id, error);
        }
        _ => {}
    }
}

fn failed_tool(content: &str, disposition: Option<&str>) -> bool {
    if disposition == Some("denied") {
        return true;
    }
    let Ok(value) = serde_json::from_str::<Value>(content.trim()) else {
        return false;
    };
    value.get("success").and_then(|v| v.as_bool()) == Some(false)
        || value
            .get("exit_code")
            .and_then(|v| v.as_i64())
            .is_some_and(|code| code != 0)
        || value
            .get("error")
            .is_some_and(|error| !error.is_null() && error != &Value::Bool(false))
        || value
            .get("status")
            .and_then(|v| v.as_str())
            .is_some_and(|status| matches!(status, "error" | "failed" | "denied"))
}

fn read_db(path: &Path, session: &str, extent: Extent) -> io::Result<Vec<Row>> {
    use diesel::prelude::*;
    use diesel::sql_types::{BigInt, Double, Nullable, Text};

    #[derive(QueryableByName)]
    struct Column {
        #[diesel(sql_type = Text)]
        name: String,
    }

    #[derive(QueryableByName)]
    struct Message {
        #[diesel(sql_type = Text)]
        role: String,
        #[diesel(sql_type = Nullable<Text>)]
        content: Option<String>,
        #[diesel(sql_type = Nullable<Text>)]
        tool_call_id: Option<String>,
        #[diesel(sql_type = Nullable<Text>)]
        tool_calls: Option<String>,
        #[diesel(sql_type = Nullable<Double>)]
        timestamp: Option<f64>,
        #[diesel(sql_type = Nullable<Text>)]
        effect_disposition: Option<String>,
    }

    let unavailable = |e: &dyn std::fmt::Display| std::io::Error::other(e.to_string());
    let mut connection =
        diesel::SqliteConnection::establish(&format!("file:{}?mode=ro", super::uri_path(path)))
            .map_err(|e| unavailable(&e))?;
    let columns: Vec<Column> = diesel::sql_query("PRAGMA table_info(messages)")
        .load(&mut connection)
        .map_err(|e| unavailable(&e))?;
    let has_active = columns.iter().any(|c| c.name == "active");
    let has_disposition = columns.iter().any(|c| c.name == "effect_disposition");
    let active = if has_active {
        " AND COALESCE(active, 1) = 1"
    } else {
        ""
    };
    let disposition = if has_disposition {
        "effect_disposition"
    } else {
        "NULL AS effect_disposition"
    };
    let sql = format!(
        "SELECT role, content, tool_call_id, tool_calls, CAST(timestamp AS REAL) AS timestamp, effect_disposition FROM \
         (SELECT id, role, content, tool_call_id, tool_calls, `timestamp`, {disposition} FROM messages \
          WHERE session_id = ?{active} ORDER BY id DESC LIMIT ?) ORDER BY id"
    );
    let limit: i64 = if extent == Extent::Full { -1 } else { 400 };
    let messages: Vec<Message> = diesel::sql_query(sql)
        .bind::<Text, _>(session)
        .bind::<BigInt, _>(limit)
        .load(&mut connection)
        .map_err(|e| unavailable(&e))?;
    let mut rows = Vec::new();
    for (index, message) in messages.iter().enumerate() {
        let tool_calls = message
            .tool_calls
            .as_deref()
            .and_then(|text| serde_json::from_str::<Value>(text).ok());
        let content = message
            .content
            .as_deref()
            .map(decode_content)
            .unwrap_or_default();
        let at = message
            .timestamp
            .map(|seconds| (seconds * 1000.0).round() as i64);
        push_message(
            &mut rows,
            index,
            &message.role,
            content,
            tool_calls.as_ref(),
            message.tool_call_id.as_deref(),
            message.effect_disposition.as_deref(),
            false,
            at,
        );
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn hermes_jsonl_reads_as_a_conversation() {
        let rows = {
            let mut rows = Vec::new();
            for (index, line) in lines(concat!(
                r#"{"role":"session_meta","content":"bookkeeping"}"#,
                "\n",
                r#"{"role":"system","content":"prompt"}"#,
                "\n",
                r#"{"role":"user","content":"Fix it","timestamp":1794650400.0}"#,
                "\n",
                r#"{"role":"assistant","content":"Looking.","tool_calls":[{"id":"c1","type":"function","function":{"name":"terminal","arguments":"{\"command\":\"npm test\"}"}},{"id":"c2","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"/x/a.ts\"}"}}],"timestamp":1794650401.0}"#,
                "\n",
                r#"{"role":"tool","tool_call_id":"c1","content":"ok","timestamp":1794650402.0}"#,
                "\n",
                r#"{"role":"tool","tool_call_id":"c2","content":"{\"success\":false}","timestamp":1794650403.0}"#,
                "\n",
                r#"{"role":"assistant","content":"Fixed.","timestamp":1794650404.0}"#,
                "\n",
                r#"{"role":"user","content":"half"#,
            ))
            .into_iter().enumerate()
            {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                push_from_value(&mut rows, index, &value);
            }
            rows
        };
        let view: Vec<_> = rows
            .iter()
            .map(|r| (r.role, r.text.as_str(), r.tool.as_deref(), r.error, r.at))
            .collect();
        assert_eq!(
            view,
            vec![
                ("user", "Fix it", None, false, Some(1_794_650_400_000)),
                (
                    "assistant",
                    "Looking.",
                    None,
                    false,
                    Some(1_794_650_401_000)
                ),
                (
                    "tool",
                    "npm test",
                    Some("terminal"),
                    false,
                    Some(1_794_650_401_000)
                ),
                (
                    "tool",
                    "/x/a.ts",
                    Some("read_file"),
                    true,
                    Some(1_794_650_401_000)
                ),
                ("assistant", "Fixed.", None, false, Some(1_794_650_404_000)),
            ]
        );
    }

    #[test]
    fn hermes_database_reads_active_messages() {
        use diesel::prelude::*;
        let dir = std::env::temp_dir().join(format!("transcript-hermes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.db");
        let mut connection = SqliteConnection::establish(db.to_str().unwrap()).unwrap();
        diesel::sql_query(
            "CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT, tool_call_id TEXT, tool_calls TEXT, tool_name TEXT, timestamp REAL NOT NULL, active INTEGER DEFAULT 1, effect_disposition TEXT)",
        )
        .execute(&mut connection)
        .unwrap();
        for sql in [
            r#"INSERT INTO messages (session_id, role, content, timestamp, active) VALUES ('s1', 'user', 'Fix it', 1794650400.0, 1)"#,
            r#"INSERT INTO messages (session_id, role, content, tool_calls, timestamp, active) VALUES ('s1', 'assistant', 'Looking.', '[{"id":"c1","type":"function","function":{"name":"terminal","arguments":"{\"command\":\"npm test\"}"}}]', 1794650401.0, 1)"#,
            r#"INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp, active) VALUES ('s1', 'tool', 'ok', 'c1', 'terminal', 1794650402.0, 1)"#,
            r#"INSERT INTO messages (session_id, role, content, tool_calls, timestamp, active) VALUES ('s1', 'assistant', 'Old branch', '[]', 1794650403.0, 0)"#,
            r#"INSERT INTO messages (session_id, role, content, tool_calls, timestamp, active) VALUES ('s1', 'assistant', 'Failed tool', '[{"id":"c2","type":"function","function":{"name":"read_file","arguments":"{\"path\":\"/x/a.ts\"}"}}]', 1794650404.0, 1)"#,
            r#"INSERT INTO messages (session_id, role, content, tool_call_id, tool_name, timestamp, active, effect_disposition) VALUES ('s1', 'tool', 'denied', 'c2', 'read_file', 1794650405.0, 1, 'denied')"#,
            r#"INSERT INTO messages (session_id, role, content, tool_calls, timestamp, active) VALUES ('s2', 'assistant', 'Other session', '[]', 1794650406.0, 1)"#,
        ] {
            diesel::sql_query(sql).execute(&mut connection).unwrap();
        }
        drop(connection);
        let rows = read(&db, Some("s1"), Extent::Full).unwrap();
        let view: Vec<_> = rows
            .iter()
            .map(|r| (r.role, r.text.as_str(), r.tool.as_deref(), r.error))
            .collect();
        assert_eq!(
            view,
            vec![
                ("user", "Fix it", None, false),
                ("assistant", "Looking.", None, false),
                ("tool", "npm test", Some("terminal"), false),
                ("assistant", "Failed tool", None, false),
                ("tool", "/x/a.ts", Some("read_file"), true),
            ]
        );
        assert_eq!(rows[0].at, Some(1_794_650_400_000));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hermes_sessions_are_found_by_id() {
        let base =
            std::env::temp_dir().join(format!("transcript-hermes-found-{}", std::process::id()));
        let id = "20260319_052206_eee156a5";
        let sessions = base.join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let jsonl = sessions.join(format!("{id}.jsonl"));
        std::fs::write(&jsonl, "{}").unwrap();
        assert_eq!(locate(&base, id), Some(jsonl));
        std::fs::write(base.join("state.db"), "").unwrap();
        assert_eq!(locate(&base, id), Some(base.join("state.db")));
        assert_eq!(locate(&base, "../x"), None);
        std::fs::remove_dir_all(&base).ok();
    }
}
