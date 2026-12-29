//! Codex's items as tool calls.

use serde_json::{json, Value};

use crate::cap::{capped, RESULT_BYTES};
use crate::update::{ToolCall, ToolContent, ToolImage, ToolPatch};

pub(super) fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

/// The command as typed: `/bin/zsh -lc ls` is `ls`.
fn command_of(item: &Value) -> String {
    let command = text(item, "command").unwrap_or_default();
    typed_in_shell(&command).unwrap_or(command)
}

/// What a shell was given to run, when `command` is only that.
fn typed_in_shell(command: &str) -> Option<String> {
    let (shell, rest) = ["-lc", "-c", "-Command"]
        .iter()
        .filter_map(|flag| command.split_once(&format!(" {flag} ")))
        .min_by_key(|(shell, _)| shell.len())?;
    let program = shell
        .trim_matches(['\'', '"'])
        .rsplit(['/', '\\'])
        .next()?;
    let program = program.strip_suffix(".exe").unwrap_or(program);
    let shells = ["sh", "bash", "zsh", "dash", "fish", "powershell", "pwsh"];
    if !shells.contains(&program) {
        return None;
    }
    one_word(rest.trim())
}

/// `quoted` as the one word a shell reads it as: a word may change its quotes
/// half way. `None` when it is more than one word, or never closed.
fn one_word(quoted: &str) -> Option<String> {
    let mut word = String::new();
    let mut inside = None;
    let mut chars = quoted.chars();
    while let Some(c) = chars.next() {
        match (inside, c) {
            (None, '\'' | '"') => inside = Some(c),
            (Some(quote), _) if c == quote => inside = None,
            (None, '\\') => word.push(chars.next()?),
            (Some('"'), '\\') => match chars.next()? {
                escaped @ ('"' | '\\' | '$' | '`') => word.push(escaped),
                other => word.extend(['\\', other]),
            },
            (None, _) if c.is_whitespace() => return None,
            _ => word.push(c),
        }
    }
    inside.is_none().then_some(word)
}

/// One file's change as a patch. For a file created or deleted, Codex sends
/// the file's text alone, with nothing saying which lines came or went.
fn patch_of(change: &Value) -> String {
    let diff = text(change, "diff").unwrap_or_default();
    let count = diff.lines().count();
    let (mark, header) = match change.pointer("/kind/type").and_then(Value::as_str) {
        Some("add") => ('+', format!("--- /dev/null\n@@ -0,0 +1,{count} @@\n")),
        Some("delete") => ('-', format!("+++ /dev/null\n@@ -1,{count} +0,0 @@\n")),
        _ => return diff,
    };
    if count == 0 || diff.starts_with("@@ ") || diff.starts_with("--- ") {
        return diff;
    }
    diff.lines().fold(header, |patch, line| format!("{patch}{mark}{line}\n"))
}

fn status_of(item: &Value) -> String {
    match item.get("status").and_then(Value::as_str) {
        Some("inProgress") | None => "in_progress",
        Some("completed") => "completed",
        Some(_) => "failed",
    }
    .to_string()
}

/// A `data:image/png;base64,…` address as a picture.
fn from_data_url(url: &str) -> Option<ToolImage> {
    let (media_type, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    Some(ToolImage::Data {
        media_type: media_type.into(),
        data: data.into(),
    })
}

/// The pictures in an MCP or dynamic tool's result.
fn result_images(item: &Value) -> Vec<ToolImage> {
    let list = |pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let mcp = list("/result/content")
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("image"))
        .filter_map(|c| {
            Some(ToolImage::Data {
                media_type: text(c, "mimeType")?,
                data: text(c, "data")?,
            })
        });
    let dynamic = list("/contentItems").filter_map(|c| from_data_url(&text(c, "imageUrl")?));
    mcp.chain(dynamic).collect()
}

/// The words of an MCP or dynamic tool's result, capped.
fn result_text(item: &Value) -> Option<String> {
    let list = |pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let mut parts: Vec<String> = Vec::new();
    for c in list("/result/content") {
        if c.get("type").and_then(Value::as_str) == Some("text") {
            parts.extend(text(c, "text"));
        }
    }
    for c in list("/contentItems") {
        parts.extend(text(c, "text"));
    }
    if parts.is_empty() {
        if let Some(structured) = item.pointer("/result/structuredContent") {
            parts.push(
                serde_json::to_string_pretty(structured).unwrap_or_else(|_| structured.to_string()),
            );
        }
    }
    if parts.is_empty() {
        if let Some(error) = item.get("error") {
            parts.extend(
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .or_else(|| error.as_str())
                    .map(str::to_string),
            );
        }
    }
    let joined = parts.join("\n");
    (!joined.trim().is_empty()).then(|| capped(&joined, RESULT_BYTES))
}

/// A Codex item that is a step, as a tool call.
pub(super) fn tool_call(item: &Value) -> Option<ToolCall> {
    let id = text(item, "id")?;
    let status = status_of(item);
    Some(match item.get("type")?.as_str()? {
        "commandExecution" => {
            let command = command_of(item);
            ToolCall {
                id,
                title: command.clone(),
                kind: "execute".into(),
                status,
                content: text(item, "aggregatedOutput")
                    .filter(|o| !o.is_empty())
                    .map(|o| ToolContent::Text(capped(&o, RESULT_BYTES)))
                    .into_iter()
                    .collect(),
                raw_input: Some(json!({"command": command})),
                exit_code: item
                    .get("exitCode")
                    .and_then(Value::as_i64)
                    .map(|code| code as i32),
                ..ToolCall::default()
            }
        }
        "fileChange" => {
            let changes: Vec<&Value> = item
                .get("changes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .collect();
            let paths: Vec<String> = changes.iter().filter_map(|c| text(c, "path")).collect();
            let deleting = !changes.is_empty()
                && changes
                    .iter()
                    .all(|c| c.pointer("/kind/type").and_then(Value::as_str) == Some("delete"));
            ToolCall {
                id,
                title: paths
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Edit files".into()),
                kind: if deleting { "delete" } else { "edit" }.into(),
                status,
                locations: paths,
                content: changes
                    .iter()
                    .filter_map(|c| {
                        Some(ToolContent::Patch {
                            path: text(c, "path")?,
                            unified: patch_of(c),
                        })
                    })
                    .collect(),
                ..ToolCall::default()
            }
        }
        "mcpToolCall" => ToolCall {
            name: format!(
                "mcp__{}__{}",
                text(item, "server").unwrap_or_default(),
                text(item, "tool").unwrap_or_default()
            ),
            id,
            title: format!(
                "{} · {}",
                text(item, "server").unwrap_or_default(),
                text(item, "tool").unwrap_or_default()
            ),
            kind: "other".into(),
            status,
            content: result_text(item).map(ToolContent::Text).into_iter().collect(),
            raw_input: item.get("arguments").cloned(),
            images: result_images(item),
            ..ToolCall::default()
        },
        "dynamicToolCall" => ToolCall {
            id,
            title: text(item, "tool").unwrap_or_default(),
            kind: "other".into(),
            status,
            content: result_text(item).map(ToolContent::Text).into_iter().collect(),
            raw_input: item.get("arguments").cloned(),
            images: result_images(item),
            ..ToolCall::default()
        },
        "webSearch" => ToolCall {
            id,
            title: text(item, "query").unwrap_or_else(|| "Web search".into()),
            kind: "fetch".into(),
            // A search item is reported once it is done.
            status: "completed".into(),
            raw_input: Some(json!({"query": text(item, "query")})),
            ..ToolCall::default()
        },
        "imageView" => {
            let path = text(item, "path")?;
            ToolCall {
                id,
                title: path.clone(),
                kind: "read".into(),
                status: "completed".into(),
                locations: vec![path.clone()],
                images: vec![ToolImage::File(path)],
                ..ToolCall::default()
            }
        }
        // Starting a subagent; its own steps point back at this call.
        "collabAgentToolCall" if text(item, "tool").as_deref() == Some("spawnAgent") => {
            let prompt = text(item, "prompt").unwrap_or_default();
            ToolCall {
                id,
                title: prompt
                    .lines()
                    .next()
                    .filter(|l| !l.is_empty())
                    .unwrap_or("Subagent")
                    .to_string(),
                kind: "other".into(),
                status,
                raw_input: Some(json!({"prompt": prompt})),
                ..ToolCall::default()
            }
        }
        _ => return None,
    })
}

/// What a finished item changes about its call.
pub(super) fn finished(call: ToolCall) -> ToolPatch {
    ToolPatch {
        id: call.id,
        status: Some(call.status),
        title: Some(call.title),
        locations: (!call.locations.is_empty()).then_some(call.locations),
        content: (!call.content.is_empty()).then_some(call.content),
        exit_code: call.exit_code,
        images: (!call.images.is_empty()).then_some(call.images),
        ..ToolPatch::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_mcp_call_keeps_its_input_and_words() {
        let item = json!({
            "id": "c1",
            "type": "mcpToolCall",
            "server": "github",
            "tool": "get_issue",
            "status": "completed",
            "arguments": { "number": 12 },
            "result": { "content": [{ "type": "text", "text": "{\"title\": \"Bug\"}" }] }
        });
        let call = tool_call(&item).expect("a call");
        assert_eq!(call.name, "mcp__github__get_issue");
        assert_eq!(call.raw_input, Some(json!({ "number": 12 })));
        assert_eq!(
            call.content,
            vec![ToolContent::Text("{\"title\": \"Bug\"}".into())]
        );
    }

    #[test]
    fn a_command_reads_as_it_was_typed() {
        let typed = |command: &str| command_of(&json!({ "command": command }));
        for (given, read) in [
            ("/bin/zsh -lc ls", "ls"),
            ("/bin/zsh -lc 'npm test -- -c a'", "npm test -- -c a"),
            (r#"bash -lc "echo 'hi' \"\$HOME\"""#, r#"echo 'hi' "$HOME""#),
            (r#"/bin/zsh -lc "rg -g '"'!*.env'"' | head""#, "rg -g '!*.env' | head"),
            ("/bin/zsh -lc 'echo \"a\"'", "echo \"a\""),
            // Not a shell, or more than it was given.
            ("python3 -c 'print(1)'", "python3 -c 'print(1)'"),
            ("/bin/zsh -lc ls /tmp", "/bin/zsh -lc ls /tmp"),
            ("/bin/zsh -lc 'ls", "/bin/zsh -lc 'ls"),
        ] {
            assert_eq!(typed(given), read);
        }
    }

    #[test]
    fn a_long_command_output_is_cut_in_the_middle() {
        let item = json!({
            "id": "c2",
            "type": "commandExecution",
            "status": "completed",
            "command": "seq 1 60000",
            "aggregatedOutput": (1..=60_000).map(|i| format!("{i}\n")).collect::<String>(),
        });
        let call = tool_call(&item).expect("a call");
        let Some(ToolContent::Text(text)) = call.content.first() else {
            panic!("text");
        };
        assert!(text.len() <= RESULT_BYTES);
        assert!(text.starts_with("1\n"));
        assert!(text.ends_with("60000\n"));
        assert!(text.contains("lines left out"));
    }

    #[test]
    fn a_created_or_deleted_file_counts_its_lines() {
        let patch = |kind: &str, diff: &str| patch_of(&json!({"path": "/p/a", "kind": {"type": kind}, "diff": diff}));
        assert_eq!(patch("add", "a\n\n+b\n"), "--- /dev/null\n@@ -0,0 +1,3 @@\n+a\n+\n++b\n");
        assert_eq!(patch("delete", "a\n"), "+++ /dev/null\n@@ -1,1 +0,0 @@\n-a\n");
        let changed = "@@ -1 +1 @@\n-a\n+b\n";
        assert_eq!((patch("update", changed), patch("add", "")), (changed.to_string(), String::new()));
    }
}
