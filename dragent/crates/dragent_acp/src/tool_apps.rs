//! What reading a tool's app (MCP Apps, SEP-1865) takes with any agent.

use serde_json::{json, Value};

/// The most HTML one app may have, as for a page.
pub const MAX_BYTES: usize = 2 * 1024 * 1024;
/// A tool's input and its result are each handed over only up to this size:
/// they are saved with the chat.
const MAX_PART: usize = 256 * 1024;

/// The `ui://` resource a tool's `_meta` declares, under either key.
pub fn resource_of(tool: &Value) -> Option<String> {
    let meta = tool.get("_meta")?;
    let resource = meta
        .pointer("/ui/resourceUri")
        .and_then(Value::as_str)
        .or_else(|| meta.get("ui/resourceUri").and_then(Value::as_str))?;
    resource.starts_with("ui://").then(|| resource.to_string())
}

/// The HTML in the answer to reading a resource, at most [`MAX_BYTES`].
pub fn html(answer: &Value) -> Option<String> {
    let contents = answer.get("contents").and_then(Value::as_array)?;
    let mut html = String::new();
    for item in contents {
        let words = match item.get("text").and_then(Value::as_str) {
            Some(words) => words.to_string(),
            None => base64_text(item.get("blob").and_then(Value::as_str)?)?,
        };
        if !html.is_empty() {
            html.push('\n');
        }
        html.push_str(&words);
        if html.len() > MAX_BYTES {
            return None;
        }
    }
    (!html.trim().is_empty()).then_some(html)
}

fn base64_text(data: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    String::from_utf8(bytes).ok()
}

fn fits(value: &Value) -> bool {
    value.to_string().len() <= MAX_PART
}

/// What the tool was called with, as an app expects it: always an object.
pub fn arguments(input: Value) -> Value {
    if input.is_object() && fits(&input) {
        input
    } else {
        json!({})
    }
}

/// What a tool answered, as an app expects it: an MCP `CallToolResult`.
/// `content` is its blocks, or plain words.
pub fn result(content: &Value, structured: Option<&Value>, failed: bool) -> Value {
    let content = match content {
        Value::Array(_) => content.clone(),
        Value::String(words) => json!([{"type": "text", "text": words}]),
        _ => json!([]),
    };
    let mut result = json!({"content": content});
    if let Some(structured) = structured.filter(|value| value.is_object()) {
        result["structuredContent"] = structured.clone();
    }
    if failed {
        result["isError"] = true.into();
    }
    if fits(&result) {
        result
    } else {
        json!({"content": [{"type": "text", "text": "The result is too large to show here."}]})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_the_html_up_to_two_megabytes() {
        let answer = json!({"contents": [
            {"uri": "ui://a", "mimeType": "text/html", "text": "<p>one</p>"},
            {"uri": "ui://a", "text": "<p>two</p>"}
        ]});
        assert_eq!(html(&answer), Some("<p>one</p>\n<p>two</p>".into()));
        // A binary item is read when it is text.
        let blob = |data: &str| json!({"contents": [{"uri": "ui://a", "blob": data}]});
        assert_eq!(html(&blob("PGgxPk5pPC9oMT4=")), Some("<h1>Ni</h1>".into()));
        assert_eq!(html(&blob("//8=")), None);
        assert_eq!(html(&json!({"contents": []})), None);
        assert_eq!(html(&json!({"error": "no"})), None);
        let huge = "x".repeat(MAX_BYTES + 1);
        assert_eq!(html(&json!({"contents": [{"uri": "ui://a", "text": huge}]})), None);
    }

    #[test]
    fn a_result_is_always_a_tool_result() {
        let words = json!([{"type": "text", "text": "ok"}]);
        assert_eq!(result(&json!("ok"), None, false), json!({"content": words}));
        assert_eq!(
            result(&words, Some(&json!({"a": 1})), true),
            json!({"content": words, "structuredContent": {"a": 1}, "isError": true})
        );
        assert_eq!(result(&Value::Null, Some(&Value::Null), false), json!({"content": []}));
        let huge = result(&json!("x".repeat(MAX_PART + 1)), None, false);
        assert_eq!(huge["content"][0]["text"], "The result is too large to show here.");
        assert_eq!(arguments(Value::Null), json!({}));
        assert_eq!(arguments(json!({"a": 1})), json!({"a": 1}));
    }
}
