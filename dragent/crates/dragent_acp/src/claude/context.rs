//! How full Claude Code's memory is, and with what.

use serde_json::{json, Value};

use crate::update::{ContextPart, Update};

/// Requests of this kind have no waiter: the answer is news.
const MARK: &str = "context-";

/// Ask for it, once a turn is over.
pub(super) fn question(turn: u64) -> Value {
    json!({
        "type": "control_request",
        "request_id": format!("{MARK}{turn}"),
        "request": {"subtype": "get_context_usage", "detail": "summary"},
    })
}

/// The answer to [`question`], when `id` is one of its.
pub(super) fn is_answer(id: &str) -> bool {
    id.starts_with(MARK)
}

pub(super) fn read(answer: &Value) -> Option<Update> {
    let number = |value: &Value, key: &str| value.get(key).and_then(Value::as_u64);
    let size = number(answer, "maxTokens").filter(|size| *size > 0)?;
    let parts = answer
        .get("categories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part.get("kind").and_then(Value::as_str) == Some("used"))
        .filter_map(|part| {
            let name = part.get("name").and_then(Value::as_str)?;
            let id = part.get("id").and_then(Value::as_str).unwrap_or(name);
            Some(ContextPart {
                id: id.to_string(),
                name: name.to_string(),
                tokens: number(part, "tokens").filter(|tokens| *tokens > 0)?,
            })
        })
        .collect();
    Some(Update::Usage { used: number(answer, "totalTokens")?, size, parts })
}

/// What a message of the agent's says of the memory in use when it was
/// written.
pub(super) fn of_message(message: &Value) -> Option<u64> {
    let usage = message.pointer("/message/usage")?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let used = count("input_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens")
        + count("output_tokens");
    (used > 0).then_some(used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_fills_the_memory_and_leaves_out_what_does_not() {
        let answer = json!({
            "categories": [
                {"id": "system_prompt", "name": "System prompt", "tokens": 3598, "kind": "used"},
                {"id": "system_tools_deferred", "name": "System tools (deferred)", "tokens": 22138, "kind": "deferred"},
                {"id": "messages", "name": "Messages", "tokens": 1219, "kind": "used"},
                {"id": "free_space", "name": "Free space", "tokens": 942584, "kind": "free"},
            ],
            "totalTokens": 24416,
            "maxTokens": 1000000,
        });
        let part = |id: &str, name: &str, tokens| ContextPart { id: id.into(), name: name.into(), tokens };
        assert_eq!(
            read(&answer),
            Some(Update::Usage {
                used: 24416,
                size: 1_000_000,
                parts: vec![part("system_prompt", "System prompt", 3598), part("messages", "Messages", 1219)],
            })
        );
        assert_eq!(read(&json!({"subtype": "error"})), None);
    }

    #[test]
    fn a_message_counts_what_was_read_again_too() {
        let message = json!({"message": {"usage": {
            "input_tokens": 10, "cache_read_input_tokens": 900, "cache_creation_input_tokens": 80, "output_tokens": 5
        }}});
        assert_eq!(of_message(&message), Some(995));
        assert_eq!(of_message(&json!({"message": {}})), None);
    }
}
