//! Claude Code's tools, their results and its permission suggestions, in the
//! chat's words.

use crate::cap::{capped, RESULT_BYTES};
use serde_json::{json, Value};

use crate::update::{ToolCall, ToolContent, ToolImage, ToolPatch};

pub(super) fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// A tool call as Claude Code names and describes it.
pub(super) fn tool_call(id: String, name: &str, input: &Value) -> ToolCall {
    let field = |key: &str| text(input, key);
    let path = field("file_path")
        .or_else(|| field("notebook_path"))
        .or_else(|| field("path"));
    let (kind, title) = match name {
        "Bash" => ("execute", field("command").unwrap_or_default()),
        "Read" => ("read", path.clone().unwrap_or_default()),
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => {
            ("edit", path.clone().unwrap_or_default())
        }
        "Grep" | "Glob" => ("search", field("pattern").unwrap_or_default()),
        "WebFetch" => ("fetch", field("url").unwrap_or_default()),
        "WebSearch" => ("fetch", field("query").unwrap_or_default()),
        "Task" | "Agent" => (
            "other",
            field("description").unwrap_or_else(|| name.to_string()),
        ),
        "Workflow" => ("other", field("name").unwrap_or_default()),
        _ => ("other", name.to_string()),
    };
    let mut content = Vec::new();
    if let Some(path) = &path {
        match name {
            "Edit" => content.push(ToolContent::Diff {
                path: path.clone(),
                old: field("old_string"),
                new: field("new_string").unwrap_or_default(),
            }),
            "Write" => content.push(ToolContent::Diff {
                path: path.clone(),
                old: None,
                new: field("content").unwrap_or_default(),
            }),
            "MultiEdit" => {
                for edit in input
                    .get("edits")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    content.push(ToolContent::Diff {
                        path: path.clone(),
                        old: text(edit, "old_string"),
                        new: text(edit, "new_string").unwrap_or_default(),
                    });
                }
            }
            _ => {}
        }
    }
    ToolCall {
        id,
        name: name.to_string(),
        title: if title.is_empty() {
            name.to_string()
        } else {
            title
        },
        kind: kind.into(),
        status: "in_progress".into(),
        locations: path.into_iter().collect(),
        content,
        raw_input: Some(input.clone()),
        ..ToolCall::default()
    }
}

/// `text` without the notes Claude Code adds for the model.
fn without_reminders(text: &str) -> String {
    const OPEN: &str = "<system-reminder>";
    const CLOSE: &str = "</system-reminder>";
    let mut out = text.to_string();
    while let Some(at) = out.find(OPEN) {
        let end = out[at..].find(CLOSE).map_or(out.len(), |end| at + end + CLOSE.len());
        out.replace_range(at..end, "");
    }
    if out.len() == text.len() {
        return out;
    }
    out.trim_end().to_string()
}

/// A `tool_result` block. A command's output and a failure's are always
/// passed on, and any other result that says something, capped so one tool
/// can't fill the saved log.
pub(super) fn result_patch(block: &Value, is_command: bool) -> ToolPatch {
    let failed = block
        .get("is_error")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let content = block.get("content").unwrap_or(&Value::Null);
    let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
    let output = match content {
        Value::String(s) => s.clone(),
        _ => blocks
            .iter()
            .filter_map(|b| text(b, "text"))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let images: Vec<ToolImage> = blocks
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|b| {
            let source = b.get("source")?;
            Some(ToolImage::Data {
                media_type: text(source, "media_type")?,
                data: text(source, "data")?,
            })
        })
        .collect();
    // A failed command's output opens with "Exit code N".
    let exit_code = failed
        .then(|| {
            output
                .lines()
                .next()?
                .strip_prefix("Exit code ")?
                .trim()
                .parse()
                .ok()
        })
        .flatten();
    let output = without_reminders(&output);
    let worth = failed || is_command || !output.trim().is_empty();
    ToolPatch {
        id: text(block, "tool_use_id").unwrap_or_default(),
        status: Some(if failed { "failed" } else { "completed" }.into()),
        content: (worth && !output.is_empty())
            .then(|| vec![ToolContent::Text(capped(&output, RESULT_BYTES))]),
        exit_code,
        images: (!images.is_empty()).then_some(images),
        ..ToolPatch::default()
    }
}

/// What "Allow for this chat" grants, from the suggestions sent with a
/// question: nothing is saved outside the chat, and a narrow rule is
/// preferred to switching the whole chat's mode.
pub(super) fn for_this_chat(suggestions: Option<&Value>) -> Vec<Value> {
    let all: Vec<&Value> = suggestions
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .collect();
    let kind = |s: &Value| {
        s.get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let allows = |s: &Value| s.get("behavior").and_then(Value::as_str) == Some("allow");
    let has_rule = all.iter().any(|s| kind(s) == "addRules" && allows(s));
    all.into_iter()
        .filter(|s| match kind(s).as_str() {
            "addRules" => allows(s),
            "addDirectories" => true,
            // Never full access: that is chosen in the access menu.
            "setMode" => {
                !has_rule && s.get("mode").and_then(Value::as_str) == Some("acceptEdits")
            }
            _ => false,
        })
        .map(|suggestion| {
            let mut suggestion = suggestion.clone();
            suggestion["destination"] = json!("session");
            suggestion
        })
        .collect()
}

/// A rule as settings files spell it: `Tool` or `Tool(what)`.
pub(super) fn rule_text(rule: &Value) -> Option<String> {
    let tool = text(rule, "toolName")?;
    Some(match text(rule, "ruleContent") {
        Some(content) => format!("{tool}({content})"),
        None => tool,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(content: Value, failed: bool) -> Value {
        json!({
            "type": "tool_result",
            "tool_use_id": "t1",
            "content": content,
            "is_error": failed,
        })
    }

    fn output(patch: &ToolPatch) -> Option<String> {
        match patch.content.as_deref() {
            Some([ToolContent::Text(text)]) => Some(text.clone()),
            _ => None,
        }
    }

    #[test]
    fn a_result_that_says_something_is_passed_on() {
        let patch = result_patch(&result(json!("1\tone\n2\ttwo\n"), false), false);
        assert_eq!(output(&patch).as_deref(), Some("1\tone\n2\ttwo\n"));
        assert_eq!(patch.status.as_deref(), Some("completed"));
        // Notes for the model aren't part of the file.
        let noted = json!("1\tone\n\n<system-reminder>\nBe kind.\n</system-reminder>\n");
        let patch = result_patch(&result(noted, false), false);
        assert_eq!(output(&patch).as_deref(), Some("1\tone"));
        // Nothing to read: nothing kept.
        assert_eq!(output(&result_patch(&result(json!("  "), false), false)), None);
        // A failure keeps its words and its exit code.
        let failed = result_patch(&result(json!("Exit code 2\nboom"), true), true);
        assert_eq!(output(&failed).as_deref(), Some("Exit code 2\nboom"));
        assert_eq!(failed.exit_code, Some(2));
    }

}
