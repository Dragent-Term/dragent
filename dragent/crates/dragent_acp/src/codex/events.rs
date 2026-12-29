//! What the app-server starts: notifications and approval requests.

use std::path::{Component, Path};
use std::sync::{mpsc, Arc, Mutex};

use serde_json::{json, Value};

use super::items::{finished, text, tool_call};
use super::turn::{end_of, Waiter};
use super::State;
use crate::access::Access;
use crate::ask;
use crate::jobs::{JobKind, JobPatch, JobState};
use crate::jsonrpc::{Incoming, Responder};
use crate::rpc::{Event, PermissionOption, PermissionRequest, RpcError};
use crate::update::{ContextPart, PlanEntry, ToolCall, ToolPatch, Update};
use crate::StopReason;

/// Where a thread's events go: itself, or for a subagent's thread the chat's
/// thread and the call that started it.
fn home(state: &Mutex<State>, thread: String) -> (String, Option<String>) {
    match state
        .lock()
        .ok()
        .and_then(|s| s.subagents.get(&thread).cloned())
    {
        Some((root, call)) => (root, Some(call)),
        None => (thread, None),
    }
}

/// Note the subagent threads an item on `thread` speaks of.
fn note_subagents(state: &Mutex<State>, thread: &str, item: &Value) {
    let children: Vec<&str> = match item.get("type").and_then(Value::as_str) {
        Some("collabAgentToolCall") if text(item, "tool").as_deref() == Some("spawnAgent") => item
            .get("receiverThreadIds")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect(),
        Some("subAgentActivity") => item
            .get("agentThreadId")
            .and_then(Value::as_str)
            .into_iter()
            .collect(),
        _ => return,
    };
    let (Some(call), Ok(mut state)) = (text(item, "id"), state.lock()) else {
        return;
    };
    let root = state
        .subagents
        .get(thread)
        .map_or_else(|| thread.to_string(), |(root, _)| root.clone());
    for child in children {
        if child != root {
            state
                .subagents
                .entry(child.to_string())
                .or_insert_with(|| (root.clone(), call.clone()));
        }
    }
}

/// Every changed file is inside the chat's folder.
fn inside(folder: &Path, paths: &[String]) -> bool {
    !paths.is_empty()
        && paths.iter().all(|p| {
            let path = folder.join(p);
            path.starts_with(folder) && !path.components().any(|c| c == Component::ParentDir)
        })
}

fn changed_paths(item: &Value) -> Vec<String> {
    item.get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|c| {
            [
                text(c, "path"),
                c.pointer("/kind/move_path")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            ]
        })
        .flatten()
        .collect()
}

pub(super) fn handler(
    events: mpsc::Sender<Event>,
    state: Arc<Mutex<State>>,
) -> impl FnMut(Incoming, &Responder) + Send + 'static {
    move |incoming, responder| match incoming {
        Incoming::Notification { method, params } => notification(&events, &state, &method, params),
        Incoming::Request { id, method, params } => {
            request(&events, &state, responder, id, &method, params)
        }
        Incoming::Closed => {
            if let Ok(mut state) = state.lock() {
                state.dead = true;
                let threads: Vec<String> = state.running.keys().cloned().collect();
                for thread in threads {
                    state.finish(&thread, Err(RpcError::gone()), &events);
                }
            }
            let _ = events.send(Event::Exited);
        }
    }
}

/// What happened on a subagent's own thread, for its row and conversation.
#[allow(clippy::too_many_arguments)]
fn subagent_news(
    events: &mpsc::Sender<Event>,
    state: &Mutex<State>,
    session_id: &str,
    thread: &str,
    call: &str,
    method: &str,
    params: &Value,
    item: &Value,
) {
    let job = JobPatch {
        id: Some(thread.to_string()),
        call: Some(call.to_string()),
        kind: Some(JobKind::Agent),
        ..JobPatch::default()
    };
    let update = match method {
        "turn/started" => {
            if let (Some(turn), Ok(mut state)) = (
                params.pointer("/turn/id").and_then(Value::as_str),
                state.lock(),
            ) {
                state.turns.insert(thread.to_string(), turn.to_string());
            }
            Update::Job(JobPatch {
                state: Some(JobState::Running),
                ..job
            })
        }
        "turn/completed" => {
            if let Ok(mut state) = state.lock() {
                state.turns.remove(thread);
            }
            let status = params.pointer("/turn/status").and_then(Value::as_str);
            Update::Job(JobPatch {
                state: Some(match status {
                    Some("interrupted") => JobState::Stopped,
                    Some("failed") => JobState::Failed,
                    _ => JobState::Done,
                }),
                ..job
            })
        }
        "thread/tokenUsage/updated" => Update::Job(JobPatch {
            tokens: params
                .pointer("/tokenUsage/total/totalTokens")
                .and_then(Value::as_u64),
            ..job
        }),
        "item/started" => match tool_call(item) {
            Some(call) => Update::Job(JobPatch {
                doing: Some(call.title),
                ..job
            }),
            None => return,
        },
        "item/completed" if item.get("type").and_then(Value::as_str) == Some("agentMessage") => {
            match text(item, "text").filter(|words| !words.trim().is_empty()) {
                Some(text) => Update::SubagentText {
                    call: call.to_string(),
                    text,
                },
                None => return,
            }
        }
        _ => return,
    };
    let _ = events.send(Event::Update {
        session_id: session_id.to_string(),
        update,
    });
}

/// A compaction was told of: show it once. A compact run that never named its
/// turn ends here; one that did ends with that turn, when Codex is free again.
fn compacted(
    state: &Mutex<State>,
    events: &mpsc::Sender<Event>,
    session_id: &str,
    thread: &str,
    turn_id: Option<&str>,
) {
    let (send_it, waiting) = match state.lock() {
        Ok(mut state) => {
            let told = turn_id.is_some_and(|turn| state.compacted_turn.as_deref() == Some(turn));
            if !told {
                state.compacted_turn = turn_id.map(str::to_string);
            }
            (!told, state.running.get(thread).is_some_and(|running| running.compact && running.id.is_none()))
        }
        Err(_) => (false, false),
    };
    if send_it {
        let _ = events.send(Event::Update { session_id: session_id.to_string(), update: Update::Compacted });
    }
    if waiting {
        if let Ok(mut state) = state.lock() {
            state.finish(thread, Ok(StopReason::EndTurn), events);
        }
    }
}

/// Remember a command for as long as it runs.
fn note_command(state: &Mutex<State>, started: bool, params: &Value, item: &Value) {
    let (Some(id), Ok(mut state)) = (text(item, "id"), state.lock()) else { return };
    if !started {
        state.commands.remove(&id);
    } else if let (Some(turn), Some(process)) = (text(params, "turnId"), text(item, "processId")) {
        state.commands.insert(id, (turn, process));
    }
}

fn notification(events: &mpsc::Sender<Event>, state: &Arc<Mutex<State>>, method: &str, params: Value) {
    let thread = text(&params, "threadId").unwrap_or_default();
    let item = params.get("item").cloned().unwrap_or(Value::Null);
    if matches!(method, "item/started" | "item/completed") {
        note_subagents(state, &thread, &item);
        note_command(state, method == "item/started", &params, &item);
    }
    let (session_id, parent) = home(state, thread.clone());
    if let Some(call) = &parent {
        subagent_news(events, state, &session_id, &thread, call, method, &params, &item);
    }
    let send = |update: Update| {
        let _ = events.send(Event::Update {
            session_id: session_id.clone(),
            update,
        });
    };
    // A subagent's words and turns were passed on as its own above.
    let own = parent.is_none();
    match method {
        "skills/changed" => super::fetch_skills(state.clone(), events.clone()),
        "mcpServer/oauthLogin/completed" => super::services::signed_in(state, events, &params),
        "item/agentMessage/delta" if own => {
            let item = text(&params, "itemId");
            if let (Some(item), Ok(mut state)) = (&item, state.lock()) {
                state.streamed.insert(item.clone());
            }
            send(Update::AgentText {
                message_id: item,
                text: text(&params, "delta").unwrap_or_default(),
            });
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" if own => {
            send(Update::Thought {
                text: text(&params, "delta").unwrap_or_default(),
            });
        }
        "item/commandExecution/outputDelta" => {
            send(Update::ToolPatch(ToolPatch {
                id: text(&params, "itemId").unwrap_or_default(),
                output_delta: text(&params, "delta"),
                ..ToolPatch::default()
            }));
        }
        // A viewed image is reported once, when done.
        "item/started" if item.get("type").and_then(Value::as_str) != Some("imageView") => {
            if let (Some("fileChange"), Some(id), Ok(mut state)) = (
                item.get("type").and_then(Value::as_str),
                text(&item, "id"),
                state.lock(),
            ) {
                state.edits.insert(id, changed_paths(&item));
            }
            if let Some(mut call) = tool_call(&item) {
                call.parent = parent.clone();
                send(Update::ToolCall(call));
            }
        }
        "item/completed" => match item.get("type").and_then(Value::as_str) {
            Some("agentMessage") if own => {
                let id = text(&item, "id");
                let streamed = id
                    .as_ref()
                    .is_some_and(|id| state.lock().is_ok_and(|s| s.streamed.contains(id)));
                if !streamed {
                    send(Update::AgentText {
                        message_id: id,
                        text: text(&item, "text").unwrap_or_default(),
                    });
                }
            }
            Some("plan") if own => {
                if let Some(plan) = text(&item, "text").filter(|t| !t.trim().is_empty()) {
                    send(Update::Proposed(plan));
                }
            }
            Some("contextCompaction") if own => {
                let turn_id = text(&params, "turnId");
                compacted(state, events, &session_id, &thread, turn_id.as_deref());
            }
            // These are only reported once done.
            Some("webSearch" | "imageView") => {
                if let Some(mut call) = tool_call(&item) {
                    call.parent = parent.clone();
                    send(Update::ToolCall(call));
                }
            }
            _ => {
                super::apps::read(state, events, &session_id, &thread, &item);
                if let Some(call) = tool_call(&item) {
                    send(Update::ToolPatch(finished(call)));
                }
            }
        },
        "turn/started" if own => {
            if let (Some(turn), Ok(mut state)) = (
                params.pointer("/turn/id").and_then(Value::as_str),
                state.lock(),
            ) {
                state.turns.insert(thread.clone(), turn.to_string());
                if let Some(running) = state.running.get_mut(&thread).filter(|running| running.compact && running.id.is_none()) {
                    running.id = Some(turn.to_string());
                }
            }
        }
        "turn/completed" if own => {
            let status = params
                .pointer("/turn/status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            let error = params
                .pointer("/turn/error/message")
                .and_then(Value::as_str);
            let id = params
                .pointer("/turn/id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if let Ok(mut state) = state.lock() {
                state.completed(&thread, id, end_of(status, error), events);
            }
        }
        "turn/plan/updated" if own => {
            let steps = params.get("plan").and_then(Value::as_array);
            send(Update::Plan(
                steps
                    .into_iter()
                    .flatten()
                    .map(|step| PlanEntry {
                        content: text(step, "step").unwrap_or_default(),
                        status: match text(step, "status").as_deref() {
                            Some("completed") => "completed",
                            Some("inProgress") => "in_progress",
                            _ => "pending",
                        }
                        .into(),
                    })
                    .collect(),
            ));
        }
        "thread/compacted" if own => {
            let turn_id = text(&params, "turnId");
            compacted(state, events, &session_id, &thread, turn_id.as_deref());
        }
        "warning" if own => {
            if let Some(words) = text(&params, "message") {
                send(Update::Notice(words));
            }
        }
        "thread/tokenUsage/updated" if own => {
            let used = params
                .pointer("/tokenUsage/last/totalTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let size = params
                .pointer("/tokenUsage/modelContextWindow")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let count = |key: &str| {
                let at = format!("/tokenUsage/last/{key}");
                params.pointer(&at).and_then(Value::as_u64).unwrap_or(0)
            };
            let cached = count("cachedInputTokens");
            let parts = [
                ("cached", "Earlier messages", cached),
                ("input", "New messages", count("inputTokens").saturating_sub(cached)),
                ("output", "Reply and thinking", count("outputTokens")),
            ];
            let parts = parts
                .into_iter()
                .filter(|(_, _, tokens)| *tokens > 0)
                .map(|(id, name, tokens)| ContextPart {
                    id: id.into(),
                    name: name.into(),
                    tokens,
                })
                .collect();
            send(Update::Usage { used, size, parts });
        }
        _ => {}
    }
}

fn request(
    events: &mpsc::Sender<Event>,
    state: &Mutex<State>,
    responder: &Responder,
    id: Value,
    method: &str,
    params: Value,
) {
    let (session_id, parent) = home(state, text(&params, "threadId").unwrap_or_default());
    let item = text(&params, "itemId").unwrap_or_default();
    let reason = text(&params, "reason");
    let form = match method {
        "item/tool/requestUserInput" => Some((ask::codex_questions(&params), "input")),
        "mcpServer/elicitation/request" => {
            let server = text(&params, "serverName").unwrap_or_default();
            Some((ask::elicitation(server, &params, "requestedSchema"), "elicitation"))
        }
        _ => None,
    };
    if let Some((form, kind)) = form {
        let _ = events.send(Event::Permission(PermissionRequest {
            request: json!({"id": id, "form": kind, "params": params}),
            session_id,
            tool: ToolCall {
                id: item,
                title: form.from.clone().unwrap_or_default(),
                kind: "other".into(),
                status: "pending".into(),
                parent,
                ..ToolCall::default()
            },
            options: Vec::new(),
            form: Some(form),
        }));
        return;
    }
    let mut tool = match method {
        "item/permissions/requestApproval" => ToolCall {
            id: item,
            title: reason.unwrap_or_else(|| "work outside its limits".into()),
            kind: "other".into(),
            status: "pending".into(),
            raw_input: params.get("permissions").cloned(),
            ..ToolCall::default()
        },
        "item/commandExecution/requestApproval" => ToolCall {
            id: item,
            title: text(&params, "command")
                .or(reason)
                .unwrap_or_else(|| "run a command".into()),
            kind: "execute".into(),
            status: "pending".into(),
            ..ToolCall::default()
        },
        "item/fileChange/requestApproval" => {
            // Accepting edits: files in the chat's folder go through, unless
            // it also asks to write elsewhere from now on.
            let accept = params.get("grantRoot").is_none_or(Value::is_null)
                && state.lock().is_ok_and(|s| {
                    s.turn_access == Some(Access::AcceptEdits)
                        && s.edits
                            .get(&item)
                            .is_some_and(|paths| inside(&s.folder, paths))
                });
            if accept {
                let _ = responder.result(&id, json!({"decision": "accept"}));
                return;
            }
            ToolCall {
                id: item,
                title: reason.unwrap_or_else(|| "change files".into()),
                kind: "edit".into(),
                status: "pending".into(),
                ..ToolCall::default()
            }
        }
        _ => {
            let _ = responder.error(
                &id,
                -32601,
                &format!("{method} is not supported by Dragent"),
            );
            return;
        }
    };
    tool.parent = parent;
    let option = |id: &str, name: &str, kind: &str| PermissionOption {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
    };
    let request = match method {
        "item/permissions/requestApproval" => json!({"id": id, "permissions": params.get("permissions")}),
        _ => id,
    };
    let _ = events.send(Event::Permission(PermissionRequest {
        request,
        session_id,
        tool,
        options: vec![
            option("accept", "Allow", "allow_once"),
            option("acceptForSession", "Allow for this chat", "allow_always"),
            option("decline", "Reject", "reject_once"),
        ],
        form: None,
    }));
}

impl State {
    /// `turn/completed` for Codex's turn `id` of `thread`.
    fn completed(
        &mut self,
        thread: &str,
        id: &str,
        end: super::turn::End,
        events: &mpsc::Sender<Event>,
    ) {
        if self.turns.get(thread).is_some_and(|running| running == id) {
            self.turns.remove(thread);
        }
        let Some(running) = self.running.get_mut(thread) else {
            return;
        };
        let ours = match (&running.waiter, &running.id) {
            (Waiter::Call(_), _) => true,
            (Waiter::Event(_), Some(own)) => own == id,
            // A compact run's answer names no turn: its completion is its own.
            (Waiter::Event(_), None) if running.compact => true,
            // `turn/start` hasn't answered with the id yet: decided then.
            (Waiter::Event(_), None) => {
                running.early.push((id.to_string(), end));
                return;
            }
        };
        if ours {
            self.finish(thread, end, events);
        }
    }

    /// Tell whoever waits how `thread`'s turn ended.
    pub(super) fn finish(
        &mut self,
        thread: &str,
        end: super::turn::End,
        events: &mpsc::Sender<Event>,
    ) {
        let running = self.running.remove(thread);
        let ended = running.as_ref().filter(|running| !running.compact).and_then(|running| running.id.clone());
        if let Some(id) = running.as_ref().and_then(|running| running.id.clone()) {
            self.point = Some(id);
        }
        let next = match (ended, self.peer.upgrade()) {
            (Some(id), Some(peer)) if self.suggests && end == Ok(StopReason::EndTurn) => Some((peer, id)),
            _ => None,
        };
        match running.map(|running| running.waiter) {
            Some(Waiter::Call(waiter)) => {
                let _ = waiter.send(end);
            }
            Some(Waiter::Event(turn)) => {
                let _ = events.send(Event::TurnEnded {
                    session_id: thread.to_string(),
                    turn,
                    result: end,
                });
                if let Some((peer, id)) = next {
                    crate::suggest::ask_codex(peer, thread.to_string(), id, events.clone());
                }
            }
            None => {}
        }
    }
}
