//! What Claude Code writes, line by line.

use std::collections::HashSet;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use serde_json::{json, Value};

use super::{context, fast, services};
use super::tools::{for_this_chat, result_patch, text, tool_call};
use super::turn::{End, Turn, Waiter};
use super::work;
use super::{write_line, Output, Settings, Waiters, APPROVE_AND_EDIT, KEEP_PLANNING};
use crate::access::Access;
use crate::ask;
use crate::jobs::JobPatch;
use crate::rpc::{Event, PermissionOption, PermissionRequest, RpcError};
use crate::update::{ToolCall, Update};

/// What the reader shares with the driver.
#[derive(Default)]
pub(super) struct Shared {
    pub session: String,
    /// The reply message being streamed, and messages whose text streamed.
    message: Option<String>,
    streamed: HashSet<String>,
    pub turn: Option<Turn>,
    /// It is on a turn it began itself, after background work finished.
    pub own_turn: bool,
    pub own_stopped: bool,
    /// Subagents whose model is known, by their call.
    models: HashSet<String>,
    /// The process ended: nothing more will be answered.
    pub dead: bool,
    /// It says how far each message of ours got.
    pub reports_ids: bool,
    /// The conversation has a message, so it can be resumed.
    pub saved: bool,
    /// The conversation this one is a copy of, up to a message of it.
    pub copy_of: Option<(String, Option<String>)>,
    /// The agent's last whole message.
    pub point: Option<String>,
    /// Ids of command calls, whose output is passed on.
    commands: HashSet<String>,
    pub settings: Settings,
    /// The permission mode it is in now.
    pub mode: String,
    /// Settings changed that only take effect at launch.
    pub stale: bool,
    /// How much its context holds, once it said so.
    room: Option<u64>,
    /// Turns after which it was asked how full its context is.
    asked: u64,
    /// Services that wait for a sign-in.
    pub sign_ins: Vec<String>,
    /// The chosen model offers fast mode, it is on, and why it may not.
    pub fast_state: fast::State,
    /// The chosen model can work in Ultracode.
    pub can_ultracode: bool,
    /// The apps MCP tools come with, and what is known of them.
    pub apps: super::apps::Apps,
}

impl Shared {
    /// How to start the process on this conversation.
    pub fn conversation_args(&self) -> Vec<String> {
        let own = self.session.clone();
        // A copy exists once it has a message of its own.
        match &self.copy_of {
            _ if self.saved => vec!["--resume".into(), own],
            Some((session, at)) => {
                let mut args = vec!["--resume".into(), session.clone()];
                if let Some(at) = at {
                    args.extend(["--resume-session-at".into(), at.clone()]);
                }
                args.extend(["--fork-session".into(), "--session-id".into(), own]);
                args
            }
            None => vec!["--session-id".into(), own],
        }
    }

    /// Tell whoever waits how the running turn ended.
    pub fn finish(&mut self, end: End, events: &mpsc::Sender<Event>) {
        match self.turn.take().map(|turn| turn.waiter) {
            Some(Waiter::Call(waiter)) => {
                let _ = waiter.send(end);
            }
            Some(Waiter::Event(turn)) => {
                let _ = events.send(Event::TurnEnded {
                    session_id: self.session.clone(),
                    turn,
                    result: end,
                });
            }
            None => {}
        }
    }

    /// Note the permission mode it is in; the chat's word for it when it changed.
    pub fn take_mode(&mut self, mode: &str) -> Option<String> {
        if self.mode == mode {
            return None;
        }
        let first = self.mode.is_empty();
        self.mode = mode.to_string();
        let access = Access::from_claude_mode(mode);
        // The agent switched by itself (leaving plan mode): keep it that way.
        if !first && self.settings.access.is_some() && access.is_some() {
            self.settings.access = access;
        }
        (!first).then(|| access.map_or_else(|| mode.to_string(), |a| a.id().to_string()))
    }
}

pub(super) struct Reader {
    /// This connection, and the newest one: a replaced connection is ignored.
    pub connection: u64,
    pub newest: Arc<AtomicU64>,
    /// A session is open: until then a start that fails is `open`'s error,
    /// not the agent stopping.
    pub opened: Arc<AtomicBool>,
    pub out: Output,
    pub waiters: Waiters,
    pub shared: Arc<Mutex<Shared>>,
    pub events: mpsc::Sender<Event>,
}

impl Reader {
    fn session(&self) -> String {
        self.shared
            .lock()
            .map(|s| s.session.clone())
            .unwrap_or_default()
    }

    fn update(&self, update: Update) {
        let _ = self.events.send(Event::Update {
            session_id: self.session(),
            update,
        });
    }

    fn handle(&self, message: Value) {
        // Fast news can ride on any message: a cooldown turns it off there.
        if message.get("fast_mode_state").is_some() || message.get("fast_mode_disabled_reason").is_some() {
            let news = self.shared.lock().ok().and_then(|mut shared| fast::take(&message, &mut shared.fast_state));
            if let Some(update) = news {
                self.update(update);
            }
        }
        // A message of a subagent, run by one of the tool calls.
        let parent = text(&message, "parent_tool_use_id");
        match message
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "control_response" => {
                let response = message.get("response").cloned().unwrap_or(Value::Null);
                let Some(id) = text(&response, "request_id") else {
                    return;
                };
                if context::is_answer(&id) {
                    let news = response.get("response").and_then(context::read);
                    if let Some(Update::Usage { size, .. }) = &news {
                        if let Ok(mut shared) = self.shared.lock() {
                            shared.room = Some(*size);
                        }
                    }
                    return news.into_iter().for_each(|news| self.update(news));
                }
                if services::is_answer(&id) {
                    let answer = response.get("response").cloned().unwrap_or(Value::Null);
                    let Some(now) = services::read(&answer) else { return };
                    let news = self.shared.lock().is_ok_and(|mut shared| {
                        shared.apps.learn(&answer);
                        let news = shared.sign_ins != now;
                        shared.sign_ins = now.clone();
                        news
                    });
                    if news {
                        self.update(Update::SignIns(now));
                    }
                    return;
                }
                let Some(waiter) = self.waiters.lock().ok().and_then(|mut w| w.remove(&id)) else {
                    return;
                };
                let answer = if response.get("subtype").and_then(Value::as_str) == Some("error") {
                    Err(RpcError::other(
                        text(&response, "error").unwrap_or_else(|| "Claude Code refused.".into()),
                    ))
                } else {
                    Ok(response.get("response").cloned().unwrap_or(Value::Null))
                };
                let _ = waiter.send(answer);
            }
            "control_request" => self.asked(&message),
            "system" => {
                if let Some(news) = work::news(&message) {
                    self.update(news);
                    return;
                }
                let Some(mode) = text(&message, "permissionMode") else {
                    return;
                };
                let changed = self.shared.lock().ok().and_then(|mut s| s.take_mode(&mode));
                if let Some(mode) = changed {
                    self.update(Update::ModeChanged(mode));
                }
            }
            "prompt_suggestion" => {
                if let Some(words) = text(&message, "suggestion") {
                    self.update(Update::Suggestion(words));
                }
            }
            "command_lifecycle" => {
                let (Some(id), Some(state)) =
                    (text(&message, "command_uuid"), text(&message, "state"))
                else {
                    return;
                };
                let Ok(mut shared) = self.shared.lock() else {
                    return;
                };
                shared.reports_ids = true;
                if let Some(end) = shared
                    .turn
                    .as_mut()
                    .and_then(|t| t.message_state(&id, &state))
                {
                    shared.finish(end, &self.events);
                }
            }
            "stream_event" if parent.is_none() => {
                self.note_own_turn();
                self.streamed(&message)
            }
            "assistant" => {
                if let Some(call) = &parent {
                    self.subagent_said(call, &message);
                } else {
                    self.note_own_turn();
                    if let (Some(id), Ok(mut shared)) = (text(&message, "uuid"), self.shared.lock())
                    {
                        shared.point = Some(id);
                    }
                    let room = self.shared.lock().ok().and_then(|s| s.room);
                    if let (Some(size), Some(used)) = (room, context::of_message(&message)) {
                        self.update(Update::Usage { used, size, parts: Vec::new() });
                    }
                }
                let id = message
                    .pointer("/message/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let streamed = id
                    .as_ref()
                    .is_some_and(|id| self.shared.lock().is_ok_and(|s| s.streamed.contains(id)));
                for block in message
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") if !streamed && parent.is_none() => {
                            self.update(Update::AgentText {
                                message_id: id.clone(),
                                text: text(block, "text").unwrap_or_default(),
                            })
                        }
                        Some("tool_use") => {
                            let name = text(block, "name").unwrap_or_default();
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            let id = text(block, "id").unwrap_or_default();
                            let mut call = tool_call(id.clone(), &name, &input);
                            call.parent = parent.clone();
                            if name == "Bash" {
                                if let Ok(mut shared) = self.shared.lock() {
                                    shared.commands.insert(call.id.clone());
                                }
                            }
                            if let Ok(mut shared) = self.shared.lock() {
                                shared.apps.calling(&id, &name, &input);
                            }
                            self.update(Update::ToolCall(call));
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                for block in message
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let id = text(block, "tool_use_id").unwrap_or_default();
                    let is_command = self.shared.lock().is_ok_and(|mut s| s.commands.remove(&id));
                    self.update(Update::ToolPatch(result_patch(block, is_command)));
                    let structured = message
                        .pointer("/mcp_meta/structuredContent")
                        .or_else(|| message.pointer("/tool_use_result/structuredContent"));
                    let failed = block.get("is_error").and_then(Value::as_bool).unwrap_or(false);
                    let content = block.get("content").unwrap_or(&Value::Null);
                    let read = self.shared.lock().ok().and_then(|mut shared| {
                        shared.apps.called(&id, crate::tool_apps::result(content, structured, failed))
                    });
                    if let Some(read) = read {
                        let session = self.session();
                        super::apps::ask(&self.out, &self.waiters, self.events.clone(), session, read);
                    }
                }
            }
            "result" => {
                let Ok(mut shared) = self.shared.lock() else {
                    return;
                };
                shared.message = None;
                shared.asked += 1;
                // An agent too old to know the question answers with an error.
                let _ = write_line(&self.out, &context::question(shared.asked));
                let _ = write_line(&self.out, &services::question(shared.asked));
                if shared.turn.is_none() && std::mem::take(&mut shared.own_turn) {
                    let mut own = Turn::new(Waiter::Event(0), String::new());
                    own.stopped = std::mem::take(&mut shared.own_stopped);
                    let _ = self.events.send(Event::OwnTurnEnded {
                        session_id: shared.session.clone(),
                        result: own.end_of(&message),
                    });
                    return;
                }
                let reports_ids = shared.reports_ids;
                if let Some(end) = shared
                    .turn
                    .as_mut()
                    .and_then(|t| t.result(&message, reports_ids))
                {
                    shared.finish(end, &self.events);
                }
            }
            _ => {}
        }
    }

    /// It works although nothing was sent: background work finished.
    fn note_own_turn(&self) {
        let Ok(mut shared) = self.shared.lock() else {
            return;
        };
        if shared.turn.is_none() && !shared.own_turn {
            shared.own_turn = true;
            shared.own_stopped = false;
            let _ = self.events.send(Event::OwnTurnStarted {
                session_id: shared.session.clone(),
            });
        }
    }

    /// A whole message of the subagent started by `call`; its tool calls are
    /// read with everyone's.
    fn subagent_said(&self, call: &str, message: &Value) {
        let model = message.pointer("/message/model").and_then(Value::as_str);
        let news = model.filter(|m| !m.starts_with('<')).filter(|_| {
            self.shared
                .lock()
                .is_ok_and(|mut s| s.models.insert(call.to_string()))
        });
        if let Some(model) = news {
            self.update(Update::Job(JobPatch {
                call: Some(call.to_string()),
                model: Some(work::model_name(model)),
                ..JobPatch::default()
            }));
        }
        let said = message
            .pointer("/message/content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| text(block, "text"));
        for words in said.filter(|words| !words.trim().is_empty()) {
            self.update(Update::SubagentText {
                call: call.to_string(),
                text: words,
            });
        }
    }

    /// An MCP server asks something through Claude Code.
    fn elicited(&self, id: String, request: Value) {
        let server = text(&request, "mcp_server_name").unwrap_or_default();
        let form = ask::elicitation(server.clone(), &request, "requested_schema");
        let _ = self.events.send(Event::Permission(PermissionRequest {
            session_id: self.session(),
            tool: ToolCall {
                id: id.clone(),
                title: server,
                kind: "other".into(),
                status: "pending".into(),
                ..ToolCall::default()
            },
            request: json!({"request_id": id, "elicitation": request}),
            options: Vec::new(),
            form: Some(form),
        }));
    }

    /// Claude Code asks: may this tool run?
    fn asked(&self, message: &Value) {
        let id = text(message, "request_id").unwrap_or_default();
        let request = message.get("request").cloned().unwrap_or(Value::Null);
        if request.get("subtype").and_then(Value::as_str) == Some("elicitation") {
            return self.elicited(id, request);
        }
        if request.get("subtype").and_then(Value::as_str) != Some("can_use_tool") {
            let _ = write_line(
                &self.out,
                &json!({"type": "control_response", "response": {"subtype": "error", "request_id": id, "error": "Not supported by Dragent"}}),
            );
            return;
        }
        let name = text(&request, "tool_name").unwrap_or_default();
        let input = request.get("input").cloned().unwrap_or(Value::Null);
        let mut tool = tool_call(
            text(&request, "tool_use_id").unwrap_or_default(),
            &name,
            &input,
        );
        tool.status = "pending".into();
        let mut suggestions = for_this_chat(request.get("permission_suggestions"));
        let option = |id: &str, name: &str, kind: &str| PermissionOption {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
        };
        let form = (name == "AskUserQuestion").then(|| ask::claude_questions(&input));
        if name == "ExitPlanMode" {
            suggestions = vec![json!({"type": "setMode", "mode": "acceptEdits", "destination": "session"})];
            let options = vec![
                option("allow", "Approve", "allow_once"),
                option(APPROVE_AND_EDIT, "Approve and accept edits", "allow_always"),
                option(KEEP_PLANNING, "Keep planning", "reject_once"),
            ];
            return self.ask(id, input, suggestions, tool, options, None);
        }
        let mut options = vec![option("allow", "Allow", "allow_once")];
        if !suggestions.is_empty() {
            options.push(option(
                "allow_always",
                "Allow for this chat",
                "allow_always",
            ));
        }
        options.push(option("deny", "Reject", "reject_once"));
        self.ask(id, input, suggestions, tool, options, form);
    }

    fn ask(
        &self,
        id: String,
        input: Value,
        suggestions: Vec<Value>,
        tool: ToolCall,
        options: Vec<PermissionOption>,
        form: Option<ask::Form>,
    ) {
        let _ = self.events.send(Event::Permission(PermissionRequest {
            request: json!({"request_id": id, "input": input, "suggestions": suggestions}),
            session_id: self.session(),
            tool,
            options,
            form,
        }));
    }

    /// A piece of the reply while it is written.
    fn streamed(&self, message: &Value) {
        let event = message.get("event").cloned().unwrap_or(Value::Null);
        match event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "message_start" => {
                if let Ok(mut shared) = self.shared.lock() {
                    shared.message = event
                        .pointer("/message/id")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                }
            }
            "content_block_delta" => {
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        let id = self.shared.lock().ok().and_then(|mut s| {
                            let id = s.message.clone();
                            if let Some(id) = &id {
                                s.streamed.insert(id.clone());
                            }
                            id
                        });
                        self.update(Update::AgentText {
                            message_id: id,
                            text: text(&delta, "text").unwrap_or_default(),
                        });
                    }
                    Some("thinking_delta") => self.update(Update::Thought {
                        text: text(&delta, "thinking").unwrap_or_default(),
                    }),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn current(&self) -> bool {
        self.newest.load(Ordering::SeqCst) == self.connection
    }

    pub fn run(self, reader: Box<dyn BufRead + Send>) {
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if !self.current() {
                return;
            }
            if let Ok(message) = serde_json::from_str::<Value>(line.trim()) {
                self.handle(message);
            }
        }
        // A replaced process ending must not fail what waits on the new one.
        if !self.current() {
            return;
        }
        if let Ok(mut shared) = self.shared.lock() {
            shared.dead = true;
            shared.finish(Err(RpcError::gone()), &self.events);
            shared.own_turn = false;
        }
        // Read before waking the waiters: a restart that failed sets it again.
        let opened = self.opened.load(Ordering::SeqCst);
        if let Ok(mut waiters) = self.waiters.lock() {
            for (_, waiter) in waiters.drain() {
                let _ = waiter.send(Err(RpcError::gone()));
            }
        }
        if opened {
            let _ = self.events.send(Event::Exited);
        }
    }
}
