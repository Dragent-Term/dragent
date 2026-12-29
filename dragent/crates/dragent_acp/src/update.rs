//! What the agent reports during a session (`session/update`).

use serde_json::Value;

use crate::jobs::JobPatch;
use crate::options::SessionOptions;

/// Part of a tool call's output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolContent {
    Text(String),
    /// A file change: `old` is `None` for a new file.
    Diff { path: String, old: Option<String>, new: String },
    /// A file change as a unified diff (`+` / `-` lines).
    Patch { path: String, unified: String },
}

/// A picture a tool returned or looked at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolImage {
    /// `data` is base64, as the agent sent it.
    Data { media_type: String, data: String },
    /// A file on this machine.
    File(String),
}

/// A tool call as first reported.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    /// The tool's own name ("Bash", "mcp__github__get_issue"), when known.
    pub name: String,
    pub title: String,
    /// `read`, `edit`, `delete`, `move`, `search`, `execute`, `think`, `fetch`, `other`.
    pub kind: String,
    /// `pending`, `in_progress`, `completed` or `failed`.
    pub status: String,
    /// Files it touches.
    pub locations: Vec<String>,
    pub content: Vec<ToolContent>,
    pub raw_input: Option<Value>,
    /// The tool call of the subagent that made this one.
    pub parent: Option<String>,
    /// A command's exit code, once known.
    pub exit_code: Option<i32>,
    pub images: Vec<ToolImage>,
}

/// A later report on a tool call: only what changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolPatch {
    pub id: String,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub locations: Option<Vec<String>>,
    pub content: Option<Vec<ToolContent>>,
    pub raw_input: Option<Value>,
    /// Output a running command just wrote, to add to what it wrote before.
    pub output_delta: Option<String>,
    pub exit_code: Option<i32>,
    pub images: Option<Vec<ToolImage>>,
}

impl ToolCall {
    /// Apply a later report.
    pub fn apply(&mut self, patch: ToolPatch) {
        if let Some(v) = patch.title {
            self.title = v;
        }
        if let Some(v) = patch.kind {
            self.kind = v;
        }
        if let Some(v) = patch.status {
            self.status = v;
        }
        if let Some(v) = patch.locations {
            self.locations = v;
        }
        if let Some(v) = patch.content {
            self.content = v;
        }
        if patch.raw_input.is_some() {
            self.raw_input = patch.raw_input;
        }
        if let Some(delta) = patch.output_delta {
            match self.content.last_mut() {
                Some(ToolContent::Text(output)) => output.push_str(&delta),
                _ => self.content.push(ToolContent::Text(delta)),
            }
        }
        if patch.exit_code.is_some() {
            self.exit_code = patch.exit_code;
        }
        if let Some(v) = patch.images {
            self.images = v;
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.status.as_str(), "completed" | "failed")
    }
}

/// A small app an MCP tool came with (MCP Apps, SEP-1865): its HTML, and what
/// the tool was called with and answered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolApp {
    /// The tool call it belongs to.
    pub call: String,
    /// The MCP server's name.
    pub service: String,
    /// The tool's own title.
    pub title: String,
    /// The `ui://` resource it was read from.
    pub resource: String,
    /// Its HTML, at most 2 MB.
    pub html: String,
    /// What the tool was called with.
    pub input: Value,
    /// What it answered.
    pub result: Value,
}

/// One entry of the agent's plan (its to-do list).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanEntry {
    pub content: String,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// One kind of thing in the agent's context, and the tokens it takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextPart {
    pub id: String,
    pub name: String,
    pub tokens: u64,
}

/// One `/` command or skill an agent offers, without the slash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentCommand {
    pub name: String,
    pub about: String,
    /// What can be written after it, when known.
    pub hint: Option<String>,
    pub skill: bool,
    /// Where the skill lives, for the agents that need it to run one.
    pub path: Option<String>,
}

/// A `session/update`.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// A piece of the agent's reply. Pieces with the same message id (or
    /// consecutive pieces, when there is none) make one message.
    AgentText { message_id: Option<String>, text: String },
    /// A piece of the agent's reasoning.
    Thought { text: String },
    /// A piece of one of your messages (replayed when a session is loaded).
    UserText { text: String },
    ToolCall(ToolCall),
    ToolPatch(ToolPatch),
    Plan(Vec<PlanEntry>),
    /// Context used and its size, in tokens, and what fills it when known.
    Usage { used: u64, size: u64, parts: Vec<ContextPart> },
    /// The agent switched mode itself (e.g. after leaving plan mode).
    ModeChanged(String),
    /// The agent's choices changed (a new model list, a new current value).
    OptionsChanged(SessionOptions),
    /// What the person may want to say next, after a turn.
    Suggestion(String),
    /// The slash commands and skills it offers, whole.
    Commands(Vec<AgentCommand>),
    /// Whether it can work faster with the model it has, and does.
    Fast { can: bool, on: bool },
    /// Whether it can split its work among many helpers at once, and does.
    Ultracode { can: bool, on: bool },
    /// What a subagent said, by the call that started it.
    SubagentText { call: String, text: String },
    /// News of a subagent or of work left running in the background.
    Job(JobPatch),
    /// The outside services that can't be used until the person signs in to
    /// them, whole.
    SignIns(Vec<String>),
    /// An app an MCP tool came with, to show under its step.
    App(ToolApp),
    /// Everything still running in the background, by id.
    BackgroundNow(Vec<String>),
    /// A plan it proposes, whole.
    Proposed(String),
    /// It summed up the older part of the conversation to make room.
    Compacted,
    /// A plain line worth showing.
    Notice(String),
    /// Anything this client doesn't read yet, by its kind.
    Other(String),
}

fn text_of(content: &Value) -> Option<String> {
    match content.get("type").and_then(Value::as_str) {
        Some("text") | None => content.get("text").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

fn locations(value: &Value) -> Option<Vec<String>> {
    value.get("locations").and_then(Value::as_array).map(|list| {
        list.iter().filter_map(|l| l.get("path").and_then(Value::as_str).map(str::to_string)).collect()
    })
}

fn tool_content(value: &Value) -> Option<Vec<ToolContent>> {
    value.get("content").and_then(Value::as_array).map(|list| {
        list.iter()
            .filter_map(|item| match item.get("type").and_then(Value::as_str) {
                Some("content") => item.get("content").and_then(text_of).map(ToolContent::Text),
                Some("diff") => Some(ToolContent::Diff {
                    path: item.get("path")?.as_str()?.to_string(),
                    old: item.get("oldText").and_then(Value::as_str).map(str::to_string),
                    new: item.get("newText").and_then(Value::as_str).unwrap_or_default().to_string(),
                }),
                _ => None,
            })
            .collect()
    })
}

/// The pictures in a tool's report. Some agents pass a tool's answer on only
/// as they got it (`rawOutput`), so it is looked through too.
fn images(value: &Value) -> Option<Vec<ToolImage>> {
    let wrapped = value.get("content").and_then(Value::as_array).into_iter().flatten();
    let shown: Vec<ToolImage> = wrapped.filter_map(|item| picture(item.get("content")?)).collect();
    if !shown.is_empty() {
        return Some(shown);
    }
    let mut raw = Vec::new();
    pictures_in(value.get("rawOutput")?, 0, &mut raw);
    (!raw.is_empty()).then_some(raw)
}

/// An MCP picture: base64 `data`, or a `data:` address.
fn picture(block: &Value) -> Option<ToolImage> {
    let media = || string(block, "mimeType").or_else(|| string(block, "mime")).or_else(|| string(block, "media_type"));
    let is_picture = block.get("type").and_then(Value::as_str) == Some("image")
        || media().is_some_and(|media| media.starts_with("image/"));
    if !is_picture {
        return None;
    }
    if let Some(data) = string(block, "data").filter(|data| !data.is_empty()) {
        return Some(ToolImage::Data { media_type: media().unwrap_or_else(|| "image/png".into()), data });
    }
    let source = block.get("source").filter(|source| source.is_object());
    if let Some(source) = source {
        let media_type = string(source, "media_type").unwrap_or_else(|| "image/png".into());
        return Some(ToolImage::Data { media_type, data: string(source, "data")? });
    }
    let address = string(block, "url").or_else(|| string(block, "uri"))?;
    let (head, data) = address.strip_prefix("data:")?.split_once(";base64,")?;
    Some(ToolImage::Data { media_type: head.to_string(), data: data.to_string() })
}

fn pictures_in(value: &Value, depth: usize, out: &mut Vec<ToolImage>) {
    // An answer nests a few levels; a tool's own data may nest any number.
    if depth > 6 || out.len() >= 8 {
        return;
    }
    match value {
        Value::Array(list) => list.iter().for_each(|item| pictures_in(item, depth + 1, out)),
        Value::Object(fields) => match picture(value) {
            Some(found) => out.push(found),
            None => fields.values().for_each(|field| pictures_in(field, depth + 1, out)),
        },
        _ => {}
    }
}

fn string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_string)
}

impl Update {
    /// Read the `update` object of a `session/update` notification.
    pub fn parse(update: &Value) -> Update {
        let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or_default();
        let content_text = || update.get("content").and_then(text_of).unwrap_or_default();
        match kind {
            "agent_message_chunk" => Update::AgentText { message_id: string(update, "messageId"), text: content_text() },
            "agent_thought_chunk" => Update::Thought { text: content_text() },
            "user_message_chunk" => Update::UserText { text: content_text() },
            "tool_call" => Update::ToolCall(ToolCall {
                name: String::new(),
                id: string(update, "toolCallId").unwrap_or_default(),
                title: string(update, "title").unwrap_or_default(),
                kind: string(update, "kind").unwrap_or_else(|| "other".into()),
                status: string(update, "status").unwrap_or_else(|| "pending".into()),
                locations: locations(update).unwrap_or_default(),
                content: tool_content(update).unwrap_or_default(),
                raw_input: update.get("rawInput").cloned(),
                images: images(update).unwrap_or_default(),
                ..ToolCall::default()
            }),
            "tool_call_update" => Update::ToolPatch(ToolPatch {
                id: string(update, "toolCallId").unwrap_or_default(),
                title: string(update, "title"),
                kind: string(update, "kind"),
                status: string(update, "status"),
                locations: locations(update),
                content: tool_content(update),
                raw_input: update.get("rawInput").cloned(),
                images: images(update),
                ..ToolPatch::default()
            }),
            "plan" => Update::Plan(
                update
                    .get("entries")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|e| PlanEntry {
                        content: string(e, "content").unwrap_or_default(),
                        status: string(e, "status").unwrap_or_else(|| "pending".into()),
                    })
                    .collect(),
            ),
            "usage_update" => Update::Usage {
                used: update.get("used").and_then(Value::as_u64).unwrap_or(0),
                size: update.get("size").and_then(Value::as_u64).unwrap_or(0),
                parts: Vec::new(),
            },
            "current_mode_update" => Update::ModeChanged(string(update, "currentModeId").unwrap_or_default()),
            "config_option_update" => Update::OptionsChanged(SessionOptions::parse(update)),
            "available_commands_update" => Update::Commands(
                update
                    .get("availableCommands")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        Some(AgentCommand {
                            name: string(c, "name")?,
                            about: string(c, "description").unwrap_or_default(),
                            hint: string(c, "hint").or_else(|| c.pointer("/input/hint").and_then(Value::as_str).map(str::to_string)),
                            skill: false,
                            path: None,
                        })
                    })
                    .collect(),
            ),
            other => Update::Other(other.to_string()),
        }
    }
}
