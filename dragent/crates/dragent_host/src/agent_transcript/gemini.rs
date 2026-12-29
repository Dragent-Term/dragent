//! Gemini CLI and Qwen Code: `tmp/<project>/chats/session-….jsonl`.

use super::{add, clip, content_text, person_text, timestamp, tool_row, Row};

/// Gemini CLI (and Qwen Code): `tmp/<project>/chats/session-….jsonl`. Each
/// message is a line (a later line with the same id updates it); a `$set`
/// line can replace the whole list. Older versions wrote one JSON object
/// with a `messages` array.
pub(crate) fn parse_gemini(text: &str) -> Vec<Row> {
    let mut order: Vec<String> = Vec::new();
    let mut messages: std::collections::HashMap<String, serde_json::Value> =
        std::collections::HashMap::new();
    let mut put = |message: &serde_json::Value, order: &mut Vec<String>| {
        let Some(id) = message.get("id").and_then(|v| v.as_str()) else {
            return;
        };
        if !messages.contains_key(id) {
            order.push(id.to_string());
        }
        messages.insert(id.to_string(), message.clone());
    };
    let whole: Option<serde_json::Value> = serde_json::from_str(text).ok();
    if let Some(list) = whole
        .as_ref()
        .and_then(|v| v.get("messages"))
        .and_then(|m| m.as_array())
    {
        for message in list {
            put(message, &mut order);
        }
    } else {
        for line in text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            if let Some(list) = value
                .get("$set")
                .and_then(|s| s.get("messages"))
                .and_then(|m| m.as_array())
            {
                order.clear();
                for message in list {
                    put(message, &mut order);
                }
            } else if value.get("type").is_some() {
                put(&value, &mut order);
            }
        }
    }
    drop(put);
    let mut rows = Vec::new();
    for (index, id) in order.iter().enumerate() {
        let Some(message) = messages.get(id) else {
            continue;
        };
        let at = timestamp(message);
        let text = content_text(message.get("content"));
        match message
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
        {
            "user" => {
                if let Some(text) = person_text(&text) {
                    add(&mut rows, index, "user", text, at);
                }
            }
            "gemini" | "qwen" | "model" | "assistant" => {
                if !text.trim().is_empty() {
                    add(&mut rows, index, "assistant", clip(&text), at);
                }
                for call in message
                    .get("toolCalls")
                    .and_then(|c| c.as_array())
                    .into_iter()
                    .flatten()
                {
                    let name = call
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool")
                        .to_string();
                    let input = call.get("args").cloned().unwrap_or_default();
                    let status = call
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("success");
                    let id = format!("{index}.{}", rows.len());
                    let mut row = tool_row(id, name, &input, timestamp(call).or(at), None);
                    row.running = !matches!(status, "success" | "error" | "cancelled" | "canceled");
                    row.error = matches!(status, "error");
                    rows.push(row);
                }
            }
            _ => {}
        }
    }
    rows
}
