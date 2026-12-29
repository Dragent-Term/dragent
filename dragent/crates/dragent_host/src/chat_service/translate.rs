//! From what an agent's driver reports to what a chat saves.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use dragent_acp::{RpcError, StopReason, ToolCall, ToolContent, ToolImage, ToolPatch, Update};

use super::jobs::Jobs;
use super::live::pages::keep_app;
use super::task_tools::TaskTools;
use crate::chat::{ChatEvent, ChatState, ContextPart, FileChange, TaskItem, Tool, ToolStatus, TurnEnd};

/// How long streamed text is gathered before it is saved as one piece.
pub const JOIN_FOR: Duration = Duration::from_millis(50);
/// A piece this long is saved without waiting.
const JOIN_BYTES: usize = 16 * 1024;
/// A tool's input is kept up to this size; bigger ones are whole files,
/// which its changes show anyway.
const MAX_INPUT_BYTES: usize = 64 * 1024;

/// Turns updates into events, joining streamed text on the way.
#[derive(Default)]
pub struct Translator {
    /// Where pictures the agent sends are kept.
    images: std::path::PathBuf,
    held: Option<(ChatEvent, Instant)>,
    /// Tools seen this turn, with the output already passed on.
    tools: HashMap<String, String>,
    /// Those that already have a picture.
    pictured: HashSet<String>,
    /// The files their pictures were copied from.
    copied: HashSet<std::path::PathBuf>,
    /// Numbers replies the agent doesn't name.
    replies: u64,
    in_reply: bool,
    context: Option<(u64, u64, Vec<ContextPart>)>,
    pub jobs: Jobs,
    task_tools: TaskTools,
}

impl Translator {
    pub fn saving_images_in(images: std::path::PathBuf) -> Self {
        Self {
            images,
            ..Self::default()
        }
    }

    /// What `update`, during `turn`, adds to the chat now.
    pub fn update(&mut self, turn: u64, update: Update, now: Instant) -> Vec<ChatEvent> {
        let mut out = Vec::new();
        if !matches!(update, Update::AgentText { .. }) {
            self.in_reply = false;
        }
        match update {
            Update::AgentText { message_id, text } => {
                if !self.in_reply {
                    self.in_reply = true;
                    self.replies += 1;
                }
                let reply = message_id.unwrap_or_else(|| format!("{turn}.{}", self.replies));
                self.push(ChatEvent::Text { reply, text }, now, &mut out);
            }
            // Hidden reasoning arrives as empty pieces.
            Update::Thought { text } if text.is_empty() => {}
            Update::Thought { text } => self.push(ChatEvent::Thought { text }, now, &mut out),
            Update::ToolCall(call) => {
                if let Some(items) = task_list(&call).or_else(|| self.task_tools.called(&call)) {
                    self.push(ChatEvent::Tasks { items }, now, &mut out);
                }
                self.tool(call, now, &mut out)
            }
            Update::ToolPatch(patch) => self.patch(patch, now, &mut out),
            Update::SubagentText { call, text } => {
                self.push(ChatEvent::SubagentText { call, text }, now, &mut out)
            }
            Update::Job(patch) => {
                if let Some(job) = self.jobs.take(patch) {
                    self.push(ChatEvent::Job(job), now, &mut out);
                }
            }
            Update::BackgroundNow(running) => {
                for job in self.jobs.only(&running) {
                    self.push(ChatEvent::Job(job), now, &mut out);
                }
            }
            Update::Proposed(text) => self.push(ChatEvent::Plan { text }, now, &mut out),
            Update::Compacted => self.push(ChatEvent::Compacted, now, &mut out),
            Update::App(app) => match keep_app(&self.folder(), &app.html) {
                Ok(page) => {
                    let event = ChatEvent::App {
                        page,
                        call: app.call,
                        service: app.service,
                        title: app.title,
                        input: app.input,
                        result: app.result,
                    };
                    self.push(event, now, &mut out)
                }
                Err(error) => log::warn!("[chat] couldn't keep a tool's app: {error}"),
            },
            Update::Notice(text) => self.push(ChatEvent::Notice { text }, now, &mut out),
            Update::Plan(entries) => {
                let items = entries
                    .into_iter()
                    .map(|e| TaskItem {
                        text: e.content,
                        status: e.status,
                    })
                    .collect();
                self.push(ChatEvent::Tasks { items }, now, &mut out);
            }
            Update::Suggestion(text) if !text.trim().is_empty() => {
                self.push(ChatEvent::Suggested { text }, now, &mut out)
            }
            Update::Usage { used, size, parts } => {
                let parts: Vec<_> = parts
                    .into_iter()
                    .map(|part| ContextPart {
                        id: part.id,
                        name: part.name,
                        tokens: part.tokens,
                    })
                    .collect();
                let news = Some((used, size, parts.clone()));
                if self.context != news {
                    self.context = news;
                    self.push(ChatEvent::ContextUsed { used, size, parts }, now, &mut out);
                }
            }
            _ => {}
        }
        out
    }

    fn tool(&mut self, call: ToolCall, now: Instant, out: &mut Vec<ChatEvent>) {
        let (output, changes) = content(&call.content);
        let (exit_code, done) = (call.exit_code, status(&call.status) == ToolStatus::Done);
        // Told about it before: only what changed is news.
        if self.tools.contains_key(&call.id) {
            let output = self.new_output(&call.id, output);
            let images = self.pictures(&call.id, &call.images, done);
            let status = Some(status(&call.status));
            let title = Some(call.title).filter(|title| !title.is_empty());
            let event = ChatEvent::ToolUpdate {
                id: call.id,
                title,
                status,
                output,
                exit_code,
                changes,
                images,
            };
            return self.push(event, now, out);
        }
        self.tools.insert(call.id.clone(), String::new());
        let (id, pictures) = (call.id.clone(), call.images.clone());
        self.push(ChatEvent::Tool(tool(call)), now, out);
        if let Some(output) = self.new_output(&id, output) {
            self.push(only_output(id.clone(), output), now, out);
        }
        let images = self.pictures(&id, &pictures, done);
        if exit_code.is_some() || !images.is_empty() {
            let mut event = only_output(id, String::new());
            if let ChatEvent::ToolUpdate {
                output,
                exit_code: code,
                images: shown,
                ..
            } = &mut event
            {
                (*output, *code, *shown) = (None, exit_code, images);
            }
            self.push(event, now, out);
        }
    }

    /// The chat's own folder.
    fn folder(&self) -> std::path::PathBuf {
        self.images.parent().map(Into::into).unwrap_or_default()
    }

    /// The pictures of step `id`: those it was given, or, once it is `done`,
    /// those its words name.
    fn pictures(&mut self, id: &str, images: &[ToolImage], done: bool) -> Vec<std::path::PathBuf> {
        // An agent that saves a picture and then opens it shows it once.
        let again = |image: &ToolImage| matches!(image, ToolImage::File(path) if self.copied.contains(std::path::Path::new(path)));
        let fresh: Vec<ToolImage> = images.iter().filter(|image| !again(image)).cloned().collect();
        let mut kept = self.save(&fresh);
        if kept.is_empty() && done && !self.pictured.contains(id) {
            let named = self.tools.get(id).map(|output| super::seen::named_in(output));
            for path in named.unwrap_or_default() {
                if let Ok(copy) = super::seen::keep(&path, &self.images) {
                    kept.push(copy);
                    self.copied.insert(path);
                }
            }
        }
        if !kept.is_empty() {
            self.pictured.insert(id.to_string());
        }
        kept
    }

    /// Keep pictures as files of the chat; the log only names them.
    fn save(&self, images: &[ToolImage]) -> Vec<std::path::PathBuf> {
        images
            .iter()
            .filter_map(|image| match image {
                ToolImage::File(path) => Some(path.into()),
                ToolImage::Data { media_type, data } => save_image(&self.images, media_type, data)
                    .map_err(|error| log::warn!("[chat] couldn't keep a picture: {error}"))
                    .ok(),
            })
            .collect()
    }

    fn patch(&mut self, patch: ToolPatch, now: Instant, out: &mut Vec<ChatEvent>) {
        let (output, changes) = patch.content.as_deref().map(content).unwrap_or_default();
        let output = match patch.output_delta {
            Some(delta) => {
                self.tools
                    .entry(patch.id.clone())
                    .or_default()
                    .push_str(&delta);
                Some(delta)
            }
            None => self.new_output(&patch.id, output),
        };
        let status = patch.status.as_deref().map(status);
        let exit_code = patch.exit_code;
        let done = status == Some(ToolStatus::Done);
        let images = self.pictures(&patch.id, patch.images.as_deref().unwrap_or_default(), done);
        if patch.title.is_none()
            && status.is_none()
            && output.is_none()
            && changes.is_empty()
            && exit_code.is_none()
            && images.is_empty()
        {
            return;
        }
        let event = ChatEvent::ToolUpdate {
            id: patch.id,
            title: patch.title,
            status,
            output,
            exit_code,
            changes,
            images,
        };
        self.push(event, now, out);
    }

    /// Drivers give a tool's output whole each time; the chat adds to what it
    /// has shown.
    fn new_output(&mut self, id: &str, output: Option<String>) -> Option<String> {
        let output = output.filter(|output| !output.is_empty())?;
        let shown = self.tools.entry(id.to_string()).or_default();
        let new = match output.strip_prefix(shown.as_str()) {
            Some(rest) => rest.to_string(),
            None => format!("\n{output}"),
        };
        *shown = output;
        (!new.is_empty()).then_some(new)
    }

    fn push(&mut self, event: ChatEvent, now: Instant, out: &mut Vec<ChatEvent>) {
        if !joins(&event) {
            out.extend(self.flush());
            out.push(event);
            return;
        }
        let joined = self
            .held
            .as_mut()
            .is_some_and(|(held, _)| join(held, &event));
        if !joined {
            out.extend(self.flush());
            self.held = Some((event, now));
        }
        if self.held.as_ref().is_some_and(|(held, _)| complete(held)) {
            out.extend(self.flush());
        }
    }

    /// The text gathered so far.
    pub fn flush(&mut self) -> Option<ChatEvent> {
        self.held.take().map(|(event, _)| event)
    }

    /// How long until gathered text should be saved, when there is any.
    pub fn due_in(&self, now: Instant) -> Option<Duration> {
        self.held
            .as_ref()
            .map(|(_, since)| JOIN_FOR.saturating_sub(now.saturating_duration_since(*since)))
    }

    /// The turn is over: what is left, and forget its tools.
    pub fn finish(&mut self) -> Option<ChatEvent> {
        self.tools.clear();
        self.in_reply = false;
        self.flush()
    }
}

fn only_output(id: String, output: String) -> ChatEvent {
    ChatEvent::ToolUpdate {
        id,
        title: None,
        status: None,
        output: Some(output),
        exit_code: None,
        changes: Vec::new(),
        images: Vec::new(),
    }
}

/// Streamed in small pieces, so worth gathering.
fn joins(event: &ChatEvent) -> bool {
    match event {
        ChatEvent::Text { .. } | ChatEvent::Thought { .. } => true,
        ChatEvent::ToolUpdate {
            title: None,
            status: None,
            output: Some(_),
            exit_code: None,
            changes,
            images,
            ..
        } => changes.is_empty() && images.is_empty(),
        _ => false,
    }
}

/// Add `more` to `held` when both are pieces of the same thing.
fn join(held: &mut ChatEvent, more: &ChatEvent) -> bool {
    match (held, more) {
        (
            ChatEvent::Text { reply, text },
            ChatEvent::Text {
                reply: same,
                text: more,
            },
        ) if reply == same => text.push_str(more),
        (ChatEvent::Thought { text }, ChatEvent::Thought { text: more }) => text.push_str(more),
        (
            ChatEvent::ToolUpdate {
                id,
                output: Some(output),
                ..
            },
            ChatEvent::ToolUpdate {
                id: same,
                output: Some(more),
                ..
            },
        ) if id == same => output.push_str(more),
        _ => return false,
    }
    true
}

/// Nothing is gained by waiting for more of this.
fn complete(held: &ChatEvent) -> bool {
    match held {
        ChatEvent::Text { text, .. } | ChatEvent::Thought { text } => {
            text.contains("\n\n") || text.len() >= JOIN_BYTES
        }
        ChatEvent::ToolUpdate {
            output: Some(output),
            ..
        } => output.len() >= JOIN_BYTES,
        _ => true,
    }
}

/// Claude Code keeps its task list with a tool of its own.
fn task_list(call: &ToolCall) -> Option<Vec<TaskItem>> {
    if call.name != "TodoWrite" {
        return None;
    }
    let field = |item: &serde_json::Value, key: &str| {
        item.get(key).and_then(|v| v.as_str()).map(str::to_string)
    };
    let todos = call.raw_input.as_ref()?.get("todos")?.as_array()?;
    todos
        .iter()
        .map(|item| {
            Some(TaskItem {
                text: field(item, "content")?,
                status: field(item, "status")?,
            })
        })
        .collect()
}

fn save_image(
    dir: &std::path::Path,
    media_type: &str,
    data: &str,
) -> std::io::Result<std::path::PathBuf> {
    use base64::Engine;
    const MAX_BYTES: usize = 20 * 1024 * 1024;
    let extension = match media_type {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        other => return Err(std::io::Error::other(format!("{other} isn't a picture"))),
    };
    if data.len() / 4 * 3 > MAX_BYTES {
        return Err(std::io::Error::other("it is too big"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(std::io::Error::other)?;
    super::store::private_dir(dir)?;
    let path = dir.join(format!("{}.{extension}", uuid::Uuid::new_v4()));
    super::store::write_private(&path, &bytes)?;
    Ok(path)
}

fn status(text: &str) -> ToolStatus {
    match text {
        "completed" => ToolStatus::Done,
        "failed" | "cancelled" => ToolStatus::Failed,
        "pending" => ToolStatus::Waiting,
        _ => ToolStatus::Running,
    }
}

/// A driver's tool call as the chat describes it.
pub fn tool(call: ToolCall) -> Tool {
    const KINDS: [&str; 8] = [
        "read", "edit", "delete", "move", "search", "execute", "think", "fetch",
    ];
    let (_, changes) = content(&call.content);
    Tool {
        id: call.id,
        title: call.title,
        kind: KINDS
            .iter()
            .find(|kind| **kind == call.kind)
            .unwrap_or(&"other")
            .to_string(),
        status: status(&call.status),
        name: call.name,
        files: call.locations,
        changes,
        parent: call.parent,
        input: call
            .raw_input
            .filter(|input| input.to_string().len() <= MAX_INPUT_BYTES),
    }
}

/// A tool's text output and the files it changed.
fn content(list: &[ToolContent]) -> (Option<String>, Vec<FileChange>) {
    let mut output: Option<String> = None;
    let mut changes = Vec::new();
    for item in list {
        match item {
            ToolContent::Text(text) => match &mut output {
                Some(output) => {
                    output.push('\n');
                    output.push_str(text);
                }
                None => output = Some(text.clone()),
            },
            ToolContent::Diff { path, old, new } => changes.push(FileChange {
                path: path.clone(),
                diff: unified(path, old.as_deref(), new),
            }),
            ToolContent::Patch { path, unified } => changes.push(FileChange {
                path: path.clone(),
                diff: unified.clone(),
            }),
        }
    }
    (output, changes)
}

fn unified(path: &str, old: Option<&str>, new: &str) -> String {
    let before = old.map_or("/dev/null".to_string(), |_| format!("a/{path}"));
    similar::TextDiff::configure()
        .timeout(Duration::from_millis(200))
        .diff_lines(old.unwrap_or_default(), new)
        .unified_diff()
        .context_radius(3)
        .header(&before, &format!("b/{path}"))
        .to_string()
}

/// How a turn that ended with `result` is shown, and how it leaves the chat.
/// `last_words` is what the agent wrote to its error output.
pub fn turn_end(
    result: Result<StopReason, RpcError>,
    last_words: Option<String>,
) -> (TurnEnd, ChatState) {
    let failed = |reason: &str| {
        (
            TurnEnd::Failed {
                reason: reason.into(),
            },
            ChatState::Idle,
        )
    };
    match result {
        Ok(StopReason::EndTurn) => (TurnEnd::Finished, ChatState::Idle),
        Ok(StopReason::Cancelled) => (TurnEnd::Stopped, ChatState::Idle),
        Ok(StopReason::MaxTokens) => failed("The reply reached the agent's length limit."),
        Ok(StopReason::MaxTurnRequests) => {
            failed("The agent reached its limit of steps for one turn.")
        }
        Ok(StopReason::Refusal) => failed("The agent declined to go on."),
        Ok(StopReason::Other(why)) => failed(&format!("The agent stopped: {why}")),
        // The drivers' code for "the agent is gone".
        Err(error) if error.code == -1 => (
            TurnEnd::Interrupted {
                reason: last_words.unwrap_or(error.message),
            },
            ChatState::Interrupted,
        ),
        Err(error) => match usage_limit(&error.message) {
            Some(limit) => (limit, ChatState::Idle),
            None if error.needs_login() => (
                TurnEnd::Failed {
                    reason: error.message,
                },
                ChatState::NeedsSignIn,
            ),
            None => (
                TurnEnd::Failed {
                    reason: error.message,
                },
                ChatState::Idle,
            ),
        },
    }
}

/// The agent's account ran out. Claude Code may add when it resets, as
/// seconds after a `|`.
fn usage_limit(message: &str) -> Option<TurnEnd> {
    let lower = message.to_lowercase();
    let is_limit = lower.contains("usage limit")
        || (lower.contains("limit reached") && !lower.contains("context"))
        || (lower.contains("hit your") && lower.contains("limit"));
    if !is_limit {
        // Said by the service itself: "quota exceeded", "no credit left".
        let error = dragent_acp::plain_error(message);
        return (error.kind == dragent_acp::ErrorKind::Limit).then(|| TurnEnd::LimitReached {
            message: message.trim().to_string(),
            resets_at_ms: super::resets::said_in(message, chrono::Local::now()),
        });
    }
    let (words, resets) = match message.rsplit_once('|') {
        Some((words, at)) => match at.trim().parse::<i64>() {
            Ok(at) => (
                words,
                Some(if at < 1_000_000_000_000 {
                    at * 1000
                } else {
                    at
                }),
            ),
            Err(_) => (message, None),
        },
        None => (message, None),
    };
    let resets = resets.or_else(|| super::resets::said_in(words, chrono::Local::now()));
    Some(TurnEnd::LimitReached {
        message: words.trim().to_string(),
        resets_at_ms: resets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Update {
        Update::AgentText {
            message_id: Some("m".into()),
            text: text.into(),
        }
    }

    fn piece(text: &str) -> ChatEvent {
        ChatEvent::Text {
            reply: "m".into(),
            text: text.into(),
        }
    }

    #[test]
    fn chat_words_are_joined_until_time_a_paragraph_or_another_event() {
        let start = Instant::now();
        let mut translator = Translator::default();
        assert!(translator.update(1, text("one "), start).is_empty());
        assert!(translator
            .update(1, text("two "), start + Duration::from_millis(20))
            .is_empty());
        assert_eq!(
            translator.due_in(start + Duration::from_millis(20)),
            Some(Duration::from_millis(30))
        );
        assert_eq!(
            translator.due_in(start + Duration::from_millis(70)),
            Some(Duration::ZERO)
        );
        assert_eq!(translator.flush(), Some(piece("one two ")));
        assert_eq!(translator.due_in(start), None);
        // A finished paragraph doesn't wait.
        assert_eq!(
            translator.update(1, text("three.\n\n"), start),
            vec![piece("three.\n\n")]
        );
        // Anything else saves the words before it, first.
        assert!(translator.update(1, text("four"), start).is_empty());
        let out = translator.update(1, Update::Usage { used: 1, size: 2, parts: Vec::new() }, start);
        assert_eq!(
            out,
            vec![piece("four"), ChatEvent::ContextUsed { used: 1, size: 2, parts: Vec::new() }]
        );
    }

    #[test]
    fn chat_tool_news_only_carries_what_is_new() {
        let now = Instant::now();
        let mut translator = Translator::default();
        let call = ToolCall {
            id: "t".into(),
            title: "make".into(),
            kind: "execute".into(),
            status: "in_progress".into(),
            ..ToolCall::default()
        };
        let out = translator.update(1, Update::ToolCall(call.clone()), now);
        assert!(matches!(&out[..], [ChatEvent::Tool(tool)] if tool.status == ToolStatus::Running));
        let patch = |output: &str, status: Option<&str>| {
            Update::ToolPatch(ToolPatch {
                id: "t".into(),
                status: status.map(str::to_string),
                content: Some(vec![ToolContent::Text(output.into())]),
                ..ToolPatch::default()
            })
        };
        assert!(translator.update(1, patch("a\n", None), now).is_empty());
        assert!(translator.update(1, patch("a\nb\n", None), now).is_empty());
        let out = translator.update(1, patch("a\nb\nc\n", Some("completed")), now);
        let outputs: Vec<_> = out
            .iter()
            .map(|event| match event {
                ChatEvent::ToolUpdate { output, status, .. } => (output.as_deref(), *status),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            outputs,
            vec![
                (Some("a\nb\n"), None),
                (Some("c\n"), Some(ToolStatus::Done))
            ]
        );
        // The same call again is an update, not a second tool.
        let out = translator.update(1, Update::ToolCall(call), now);
        assert!(matches!(&out[..], [ChatEvent::ToolUpdate { .. }]));
    }

    #[test]
    fn chat_edits_become_unified_diffs() {
        let diff = unified("a.txt", Some("one\ntwo\n"), "one\n2\n");
        assert!(
            diff.contains("--- a/a.txt") && diff.contains("-two\n") && diff.contains("+2\n"),
            "{diff}"
        );
        assert!(unified("b.txt", None, "new\n").starts_with("--- /dev/null"));
    }

    #[test]
    fn chat_turn_ends_say_why() {
        let error = |code, message: &str| {
            Err(RpcError {
                code,
                message: message.into(),
            })
        };
        assert_eq!(
            turn_end(error(-4, "Claude AI usage limit reached|1700000000"), None).0,
            TurnEnd::LimitReached {
                message: "Claude AI usage limit reached".into(),
                resets_at_ms: Some(1_700_000_000_000)
            }
        );
        assert!(matches!(
            turn_end(error(-4, "Context limit reached"), None).0,
            TurnEnd::Failed { .. }
        ));
        let (end, state) = turn_end(
            error(-1, "The agent stopped running."),
            Some("out of memory".into()),
        );
        assert_eq!(
            end,
            TurnEnd::Interrupted {
                reason: "out of memory".into()
            }
        );
        assert_eq!(state, ChatState::Interrupted);
        assert_eq!(
            turn_end(error(-4, "Please run /login"), None).1,
            ChatState::NeedsSignIn
        );
    }

    #[test]
    fn chat_errors_of_a_service_lead_to_their_repair() {
        let end = |message: &str| turn_end(Err(RpcError { code: -32603, message: message.into() }), None);
        let key = r#"{"error":{"message":"{\"error\":{\"code\":400,\"message\":\"API key not valid.\"}}","code":400}}"#;
        assert_eq!(end(key).1, ChatState::NeedsSignIn);
        let quota = r#"{"error":{"code":429,"message":"You exceeded your current quota.","status":"RESOURCE_EXHAUSTED"}}"#;
        assert!(matches!(end(quota).0, TurnEnd::LimitReached { .. }));
        assert_eq!(end("The author isn't known.").1, ChatState::Idle);
    }

    #[test]
    fn chat_a_picture_saved_then_opened_is_shown_once() {
        let dir = std::env::temp_dir().join(format!("chat-once-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("page.png");
        std::fs::write(&file, b"\x89PNG\r\n\x1a\nrest").unwrap();
        let mut t = Translator::saving_images_in(dir.join("images"));
        let mut shown = |id: &str, said: String, images: Vec<ToolImage>| {
            let call = ToolCall { id: id.into(), images, ..Default::default() };
            let patch = ToolPatch {
                id: id.into(),
                status: Some("completed".into()),
                content: Some(vec![ToolContent::Text(said)]),
                ..Default::default()
            };
            let mut out = t.update(1, Update::ToolCall(call), Instant::now());
            out.extend(t.update(1, Update::ToolPatch(patch), Instant::now()));
            let images = |event: &ChatEvent| match event {
                ChatEvent::ToolUpdate { images, .. } => images.len(),
                _ => 0,
            };
            out.iter().map(images).sum::<usize>()
        };
        assert_eq!(shown("a", format!("{}{}", crate::chat::SCREENSHOT_SAVED, file.display()), vec![]), 1);
        assert_eq!(shown("b", String::new(), vec![ToolImage::File(file.display().to_string())]), 0);
        assert_eq!(shown("c", String::new(), vec![ToolImage::File("/tmp/other.png".into())]), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn chat_live_output_is_added_once() {
        let mut t = Translator::default();
        let now = Instant::now();
        let mut out = t.update(
            1,
            Update::ToolCall(ToolCall {
                id: "a".into(),
                ..Default::default()
            }),
            now,
        );
        for delta in ["one\n", "two\n"] {
            let patch = ToolPatch {
                id: "a".into(),
                output_delta: Some(delta.into()),
                ..Default::default()
            };
            out.extend(t.update(1, Update::ToolPatch(patch), now));
        }
        // The whole of it again at the end adds nothing.
        let patch = ToolPatch {
            id: "a".into(),
            status: Some("completed".into()),
            exit_code: Some(0),
            content: Some(vec![ToolContent::Text("one\ntwo\n".into())]),
            ..Default::default()
        };
        out.extend(t.update(1, Update::ToolPatch(patch), now));
        out.extend(t.finish());
        let shown: String = out
            .iter()
            .filter_map(|e| match e {
                ChatEvent::ToolUpdate { output, .. } => output.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(shown, "one\ntwo\n");
        assert!(out.iter().any(|e| matches!(
            e,
            ChatEvent::ToolUpdate {
                exit_code: Some(0),
                ..
            }
        )));
    }

    #[test]
    fn chat_pictures_become_private_files_and_todos_a_task_list() {
        let dir = std::env::temp_dir().join(format!("chat-images-{}", uuid::Uuid::new_v4()));
        let mut t = Translator::saving_images_in(dir.clone());
        let picture = |media_type: &str| ToolImage::Data {
            media_type: media_type.into(),
            data: "aGk=".into(),
        };
        let call = ToolCall {
            id: "a".into(),
            name: "TodoWrite".into(),
            images: vec![picture("image/png"), picture("text/html")],
            raw_input: Some(
                serde_json::json!({"todos": [{"content": "Test it", "status": "pending"}]}),
            ),
            ..Default::default()
        };
        let out = t.update(1, Update::ToolCall(call), Instant::now());
        assert!(matches!(&out[0], ChatEvent::Tasks { items } if items[0].text == "Test it"));
        let images = out
            .iter()
            .find_map(|e| match e {
                ChatEvent::ToolUpdate { images, .. } => Some(images.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(images.len(), 1, "only real pictures are kept");
        assert_eq!(std::fs::read(&images[0]).unwrap(), b"hi");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
