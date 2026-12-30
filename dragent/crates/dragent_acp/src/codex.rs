//! Codex as a chat, through `codex app-server`.
//!
//! The app-server is Codex's own JSON-RPC interface (no `jsonrpc` field), the
//! one its IDE extension uses; `codex app-server generate-json-schema` prints
//! it. A conversation is a thread, a message starts a turn, and the turn's
//! work arrives as items (`item/started`, `item/completed`, streamed text in
//! `item/agentMessage/delta`) until `turn/completed` says how it ended.
//! Model, reasoning effort and access travel with each turn, so choosing
//! them only changes what the next turn asks for.

mod apps;
mod events;
mod fast;
mod items;
mod services;
mod turn;

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::Duration;

use serde_json::{json, Value};

use crate::access::{self, Access};
use crate::ask::{self, Answers};
use crate::jsonrpc::Peer;
use crate::options::{Choice, ModelEfforts, Picker, SessionOptions, SetVia};
use crate::rpc::{Event, RpcError};
use crate::update::{AgentCommand, Update};
use crate::{ChatDriver, SecretsClosed, Session, StopReason};
use events::handler;
use items::text;
use turn::{Running, Waiter};

/// The effort picker's config id.
const EFFORT: &str = "effort";

#[derive(Clone, Debug)]
struct Model {
    id: String,
    name: String,
    description: String,
    efforts: Vec<String>,
    default_effort: Option<String>,
    /// Its faster service tier's id, when it offers one.
    fast_tier: Option<String>,
}

#[derive(Default)]
struct State {
    models: Vec<Model>,
    model: String,
    /// Work faster, when asked: the next turn says so.
    fast: bool,
    /// The person said so here, either way.
    fast_asked: bool,
    effort: Option<String>,
    access: Option<Access>,
    /// The access the running turn was started with.
    turn_access: Option<Access>,
    /// It runs with secret files closed to it by the system.
    walled: bool,
    /// Ask what the person may say next after each turn.
    suggests: bool,
    folder: PathBuf,
    /// Codex's id of each thread's turn, as it announces them.
    turns: HashMap<String, String>,
    /// The turn we started on each thread.
    running: HashMap<String, Running>,
    starts: u64,
    /// The last turn that ended.
    point: Option<String>,
    greeted: bool,
    /// The app-server ended: nothing more will be answered.
    dead: bool,
    /// A subagent's thread: the chat's thread and the call that started it.
    subagents: HashMap<String, (String, String)>,
    /// The files each change item touches.
    edits: HashMap<String, Vec<String>>,
    /// Commands still running, by their step: their turn and process.
    commands: HashMap<String, (String, String)>,
    /// Messages whose text arrived in pieces (their completed copy is skipped).
    streamed: HashSet<String>,
    /// The chat's own thread.
    thread: String,
    /// Services that wait for a sign-in.
    sign_ins: Vec<String>,
    /// One was signed in to: connect to it before the next turn.
    reload_services: bool,
    /// The apps MCP tools come with, and which were read.
    apps: apps::Apps,
    /// The skills `skills/list` last offered, to run one by name.
    skills: Vec<AgentCommand>,
    /// The turn whose compaction was last told of, so it is told of once.
    compacted_turn: Option<String>,
    /// The connection, for reading a tool's app from a background thread.
    /// Weak: the connection's own handler holds this state.
    peer: Weak<Peer>,
}

/// Codex driven through its app-server.
pub struct Codex {
    peer: Arc<Peer>,
    events: Mutex<Option<mpsc::Receiver<Event>>>,
    events_tx: mpsc::Sender<Event>,
    state: Arc<Mutex<State>>,
}

fn busy() -> RpcError {
    RpcError::other("Wait for the agent to finish this turn first.")
}

/// The skills in a `skills/list` answer, enabled ones.
fn parse_skills(answer: &Value) -> Vec<AgentCommand> {
    answer
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|entry| entry.get("skills").and_then(Value::as_array).into_iter().flatten())
        .filter(|skill| skill.get("enabled").and_then(Value::as_bool) != Some(false))
        .filter_map(|skill| {
            let about = text(skill, "description")
                .filter(|about| !about.trim().is_empty())
                .or_else(|| text(skill, "shortDescription"))
                .or_else(|| skill.pointer("/interface/shortDescription").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_default();
            Some(AgentCommand {
                name: text(skill, "name")?,
                about,
                hint: None,
                skill: true,
                path: text(skill, "path"),
            })
        })
        .collect()
}

/// Ask for the folder's skills in the background and offer them whole.
fn fetch_skills(state: Arc<Mutex<State>>, events: mpsc::Sender<Event>) {
    let (peer, folder, thread) = match state.lock() {
        Ok(state) => (state.peer.upgrade(), state.folder.clone(), state.thread.clone()),
        Err(_) => return,
    };
    let (Some(peer), false) = (peer, folder.as_os_str().is_empty()) else {
        return;
    };
    std::thread::Builder::new()
        .name("codex-skills".into())
        .spawn(move || {
            let answer = peer.request(
                "skills/list",
                json!({"cwds": [folder.to_string_lossy()]}),
                Some(Duration::from_secs(30)),
            );
            let Ok(answer) = answer else { return };
            let skills = parse_skills(&answer);
            if let Ok(mut state) = state.lock() {
                state.skills = skills.clone();
            }
            let _ = events.send(Event::Update { session_id: thread, update: Update::Commands(skills) });
        })
        .ok();
}

/// A message beginning `/name rest` that names a known skill goes as that
/// skill, then the rest; anything else goes as typed.
fn skill_input(skills: &[AgentCommand], text: &str, files: &[PathBuf]) -> Vec<Value> {
    let Some(rest) = text.strip_prefix('/') else {
        return crate::attach::codex_input(text, files);
    };
    let (name, words) = match rest.split_once(|c: char| c.is_whitespace()) {
        Some((name, words)) => (name, words.trim_start()),
        None => (rest, ""),
    };
    let Some(skill) = skills.iter().find(|skill| skill.name == name) else {
        return crate::attach::codex_input(text, files);
    };
    if words.is_empty() && files.is_empty() {
        return vec![json!({"type": "skill", "name": skill.name, "path": skill.path.clone().unwrap_or_default()})];
    }
    let mut input = vec![json!({"type": "skill", "name": skill.name, "path": skill.path.clone().unwrap_or_default()})];
    input.extend(crate::attach::codex_input(words, files));
    input
}

impl Codex {
    /// Start `program args…` (`codex app-server`) in `cwd`.
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        env: &[(String, String)],
    ) -> std::io::Result<Codex> {
        let (tx, rx) = mpsc::channel();
        let state: Arc<Mutex<State>> = Arc::default();
        let peer = Arc::new(Peer::spawn(program, args, cwd, env, false, handler(tx.clone(), state.clone()))?);
        if let Ok(mut state) = state.lock() {
            state.peer = Arc::downgrade(&peer);
            state.walled = SecretsClosed::said_in(env) == Some(SecretsClosed::BySystem);
            state.suggests = crate::suggest::wanted_in(env);
        }
        Ok(Codex { peer, events: Mutex::new(Some(rx)), events_tx: tx, state })
    }

    /// Over any reader and writer (a test's).
    pub fn over(reader: impl BufRead + Send + 'static, writer: impl Write + Send + 'static) -> Codex {
        let (tx, rx) = mpsc::channel();
        let state: Arc<Mutex<State>> = Arc::default();
        let peer = Arc::new(Peer::over(reader, writer, false, handler(tx.clone(), state.clone())));
        if let Ok(mut state) = state.lock() {
            state.peer = Arc::downgrade(&peer);
        }
        Codex { peer, events: Mutex::new(Some(rx)), events_tx: tx, state }
    }

    #[cfg(test)]
    pub(crate) fn ask_what_is_next(&self) {
        self.state.lock().unwrap().suggests = true;
    }

    /// The pickers for what is chosen now.
    fn options(&self) -> SessionOptions {
        let Ok(state) = self.state.lock() else { return SessionOptions::default() };
        let model = (!state.models.is_empty()).then(|| Picker {
            current: state.model.clone(),
            choices: state
                .models
                .iter()
                .map(|m| Choice { id: m.id.clone(), name: m.name.clone(), description: Some(m.description.clone()).filter(|d| !d.is_empty()) })
                .collect(),
            via: SetVia::Model,
        });
        let effort = state.models.iter().find(|m| m.id == state.model).filter(|m| !m.efforts.is_empty()).map(|m| Picker {
            current: state.effort.clone().or_else(|| m.default_effort.clone()).unwrap_or_default(),
            choices: m.efforts.iter().map(|e| Choice { id: e.clone(), name: e.clone(), description: None }).collect(),
            via: SetVia::ConfigOption(EFFORT.into()),
        });
        let mode = access::picker(state.access.map_or_else(String::new, |a| a.id().to_string()));
        SessionOptions { model, mode: Some(mode), effort, switches: Vec::new() }
    }

    /// The turn's input: a known skill named first goes as itself.
    fn turn_input(&self, text: &str, files: &[PathBuf]) -> Vec<Value> {
        let skills = self.state.lock().map_or_else(|_| Vec::new(), |state| state.skills.clone());
        skill_input(&skills, text, files)
    }

    /// Ask for a turn; `waiter` is told how it ends, unless this fails.
    fn start_turn(&self, thread: &str, waiter: Waiter, input: Vec<Value>) -> Result<(), RpcError> {
        self.reload_services();
        let (serial, params) = {
            let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
            if state.dead {
                return Err(RpcError::gone());
            }
            // A `prompt` over another joins it, as Codex takes it.
            match (state.running.get(thread).map(|r| &r.waiter), &waiter) {
                (None, _) | (Some(Waiter::Call(_)), Waiter::Call(_)) => {}
                _ => return Err(busy()),
            }
            state.starts += 1;
            let serial = state.starts;
            let running = Running { serial, waiter, id: None, early: Vec::new(), stop: false, compact: false };
            state.running.insert(thread.to_string(), running);
            state.turn_access = state.access;
            let mut params = json!({"threadId": thread, "input": input});
            if !state.model.is_empty() {
                params["model"] = json!(state.model);
            }
            if let Some(effort) = &state.effort {
                params["effort"] = json!(effort);
            }
            // Said only once the person chose: the tier in their own settings
            // stays otherwise.
            if state.fast_asked {
                let fast = state.models.iter().find(|model| model.id == state.model).and_then(|model| model.fast_tier.clone());
                let tier = fast.filter(|_| state.fast).unwrap_or_else(|| "default".into());
                params["serviceTierForTurn"] = json!(tier);
            }
            if let Some(access) = state.access {
                params["approvalPolicy"] = json!(access.codex_approval());
                params["sandboxPolicy"] = access.codex_sandbox(state.walled);
            }
            (serial, params)
        };
        let started = self.peer.request("turn/start", params, Some(Duration::from_secs(120))).and_then(|answer| {
            let id = answer.pointer("/turn/id").and_then(Value::as_str).map(str::to_string);
            id.ok_or_else(|| RpcError::other("Codex didn't start the turn."))
        });
        let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
        let ours = state.running.get_mut(thread).filter(|r| r.serial == serial);
        match (started, ours) {
            (Ok(id), Some(running)) => {
                running.id = Some(id.clone());
                let early = running.early.drain(..).find(|(early, _)| *early == id);
                let stop = running.stop;
                if let Some((_, end)) = early {
                    state.finish(thread, end, &self.events_tx);
                } else {
                    state.turns.insert(thread.to_string(), id.clone());
                    if stop {
                        drop(state);
                        // The turn was accepted, whatever this says.
                        let _ = self.interrupt(thread, &id);
                    }
                }
                Ok(())
            }
            (Err(error), Some(_)) => {
                state.running.remove(thread);
                Err(error)
            }
            // Already ended: that end was the answer.
            (_, None) => Ok(()),
        }
    }

    /// Say hello, once, and ask which models it has.
    fn greet(&self, cwd: &Path) -> Result<(), RpcError> {
        {
            let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
            state.folder = cwd.to_path_buf();
            if state.greeted {
                return Ok(());
            }
        }
        let limit = Some(Duration::from_secs(60));
        self.peer.request(
            "initialize",
            json!({"clientInfo": {"name": "dragent", "title": "Dragent", "version": env!("CARGO_PKG_VERSION")},
                // Ending a command goes by a method of these.
                "capabilities": {"experimentalApi": true}}),
            limit,
        )?;
        self.peer.notify("initialized", json!({}))?;
        let listed = self.peer.request("model/list", json!({}), limit).unwrap_or(Value::Null);
        let models: Vec<Model> = listed
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|m| !m.get("hidden").and_then(Value::as_bool).unwrap_or(false))
            .filter_map(|m| {
                Some(Model {
                    id: text(m, "id")?,
                    name: text(m, "displayName").or_else(|| text(m, "id"))?,
                    description: text(m, "description").unwrap_or_default(),
                    efforts: m
                        .get("supportedReasoningEfforts")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|e| text(e, "reasoningEffort"))
                        .collect(),
                    default_effort: text(m, "defaultReasoningEffort"),
                    fast_tier: fast::tier_id(m),
                })
            })
            .collect();
        let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
        state.models = models;
        state.greeted = true;
        Ok(())
    }

    /// Whether the model in use can work faster, and does.
    fn fast_news(&self) -> (bool, bool) {
        let Ok(state) = self.state.lock() else { return (false, false) };
        let can = state.models.iter().find(|model| model.id == state.model).is_some_and(|model| model.fast_tier.is_some());
        (can, state.fast && can)
    }

    /// The session in what opening a thread answered.
    fn opened(&self, opened: Value) -> Result<Session, RpcError> {
        let id = opened.pointer("/thread/id").and_then(Value::as_str).ok_or_else(|| RpcError::other("Codex didn't open a conversation."))?;
        if let Ok(mut state) = self.state.lock() {
            state.model = text(&opened, "model").unwrap_or_default();
            state.effort = text(&opened, "reasoningEffort");
            state.point = None;
            state.thread = id.to_string();
            let tier = text(&opened, "serviceTier");
            state.fast = tier.is_some_and(|tier| {
                state
                    .models
                    .iter()
                    .find(|model| model.id == state.model)
                    .is_some_and(|model| model.fast_tier.as_deref() == Some(tier.as_str()))
            });
        }
        let (can, on) = self.fast_news();
        let _ = self.events_tx.send(Event::Update { session_id: id.to_string(), update: Update::Fast { can, on } });
        self.look_at_services(id);
        fetch_skills(self.state.clone(), self.events_tx.clone());
        Ok(Session { id: id.to_string(), options: self.options() })
    }

    /// Stop a turn and the commands it started, which Codex would leave
    /// running. What an earlier turn left on purpose goes on.
    fn interrupt(&self, thread: &str, turn: &str) -> Result<(), RpcError> {
        self.peer.request_detached("turn/interrupt", json!({"threadId": thread, "turnId": turn}))?;
        let processes: Vec<String> = self.state.lock().map_or_else(
            |_| Vec::new(),
            |state| state.commands.values().filter(|(of, _)| of == turn).map(|(_, process)| process.clone()).collect(),
        );
        for process in processes {
            let which = json!({"threadId": thread, "processId": process});
            self.peer.request_detached("thread/backgroundTerminals/terminate", which)?;
        }
        Ok(())
    }
}

impl ChatDriver for Codex {
    fn take_events(&self) -> Option<mpsc::Receiver<Event>> {
        self.events.lock().ok()?.take()
    }

    fn open(&self, cwd: &Path, resume: Option<&str>) -> Result<Session, RpcError> {
        self.greet(cwd)?;
        let cwd_text = cwd.to_string_lossy();
        let opened = match resume {
            Some(thread) => self
                .peer
                .request("thread/resume", json!({"threadId": thread, "cwd": cwd_text, "excludeTurns": true}), Some(Duration::from_secs(120)))
                .or_else(|_| self.peer.request("thread/start", json!({"cwd": cwd_text}), Some(Duration::from_secs(120))))?,
            None => self.peer.request("thread/start", json!({"cwd": cwd_text}), Some(Duration::from_secs(120)))?,
        };
        self.opened(opened)
    }

    fn fork(&self, cwd: &Path, session: &str, at: Option<&str>) -> Result<Session, RpcError> {
        self.greet(cwd)?;
        let mut params = json!({"threadId": session, "cwd": cwd.to_string_lossy(), "excludeTurns": true});
        if let Some(turn) = at {
            params["lastTurnId"] = json!(turn);
        }
        let opened = self.peer.request("thread/fork", params, Some(Duration::from_secs(120)))?;
        self.opened(opened)
    }

    fn point(&self) -> Option<String> {
        self.state.lock().ok()?.point.clone()
    }

    fn replays_history(&self) -> bool {
        false
    }

    fn prompt(&self, session_id: &str, message: &str) -> Result<StopReason, RpcError> {
        let (tx, rx) = mpsc::channel();
        self.start_turn(session_id, Waiter::Call(tx), self.turn_input(message, &[]))?;
        rx.recv().map_err(|_| RpcError::gone())?
    }

    fn send(&self, session_id: &str, turn: u64, message: &str, files: &[PathBuf]) -> Result<(), RpcError> {
        self.start_turn(session_id, Waiter::Event(turn), self.turn_input(message, files))
    }

    fn steer(&self, session_id: &str, turn: u64, message: &str) -> Result<(), RpcError> {
        let running = self.state.lock().ok().and_then(|s| {
            let running = s.running.get(session_id).filter(|r| matches!(r.waiter, Waiter::Event(n) if n == turn))?;
            running.id.clone()
        });
        let Some(id) = running else {
            return Err(RpcError::other("That turn has already ended."));
        };
        self.peer.request(
            "turn/steer",
            json!({"threadId": session_id, "expectedTurnId": id, "input": self.turn_input(message, &[])}),
            Some(Duration::from_secs(30)),
        )?;
        Ok(())
    }

    fn cancel(&self, session_id: &str) -> Result<(), RpcError> {
        let turn = {
            let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
            let announced = state.turns.get(session_id).cloned();
            match state.running.get_mut(session_id) {
                // Interrupted once `turn/start` answers with the id.
                Some(running) if running.id.is_none() => {
                    running.stop = true;
                    None
                }
                Some(running) => running.id.clone(),
                None => announced,
            }
        };
        match turn {
            Some(turn) => self.interrupt(session_id, &turn),
            None => Ok(()),
        }
    }

    fn efforts(&self) -> Vec<ModelEfforts> {
        let Ok(state) = self.state.lock() else { return Vec::new() };
        // A level set in Codex's own configuration holds for every model that has it.
        let set = |model: &Model| state.effort.clone().filter(|level| model.efforts.contains(level));
        state
            .models
            .iter()
            .filter(|model| !model.efforts.is_empty())
            .map(|model| ModelEfforts {
                model: model.id.clone(),
                levels: model.efforts.clone(),
                usual: set(model).or_else(|| model.default_effort.clone()),
            })
            .collect()
    }

    fn set_option(&self, session_id: &str, via: &SetVia, value: &str) -> Result<Option<SessionOptions>, RpcError> {
        let fast_before = self.fast_news();
        {
            let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
            match via {
                SetVia::Model => {
                    state.model = value.to_string();
                    // An effort the new model doesn't offer falls back to its default.
                    let supported = state.models.iter().find(|m| m.id == value).map(|m| m.efforts.clone()).unwrap_or_default();
                    if state.effort.as_ref().is_some_and(|e| !supported.contains(e)) {
                        state.effort = None;
                    }
                    let can_fast = state.models.iter().find(|m| m.id == value).is_some_and(|m| m.fast_tier.is_some());
                    if !can_fast {
                        state.fast = false;
                    }
                }
                SetVia::ConfigOption(id) if id == EFFORT => state.effort = Some(value.to_string()),
                SetVia::Mode => {
                    state.access = Some(Access::parse(value).ok_or_else(|| RpcError::other("That access level isn't offered."))?);
                }
                _ => return Ok(None),
            }
        }
        let fast_now = self.fast_news();
        if fast_now != fast_before {
            let _ = self.events_tx.send(Event::Update {
                session_id: session_id.to_string(),
                update: Update::Fast { can: fast_now.0, on: fast_now.1 },
            });
        }
        Ok(Some(self.options()))
    }

    fn answer_permission(&self, request: &Value, option_id: Option<&str>) -> Result<(), RpcError> {
        if let Some(asked) = request.get("permissions") {
            let (granted, scope) = match option_id {
                Some("accept") => (asked.clone(), "turn"),
                Some("acceptForSession") => (asked.clone(), "session"),
                _ => (json!({}), "turn"),
            };
            return self.peer.responder().result(&request["id"], json!({"permissions": granted, "scope": scope}));
        }
        // No answer means the turn is being stopped: decline and stop it.
        self.peer.responder().result(request, json!({"decision": option_id.unwrap_or("cancel")}))
    }

    fn answer_form(&self, request: &Value, answers: Option<&Answers>) -> Result<(), RpcError> {
        let input = request.get("form").and_then(Value::as_str) == Some("input");
        let result = match answers {
            _ if input => ask::codex_answered(answers.unwrap_or(&Answers::new())),
            Some(answers) => ask::elicited(&request["params"], "requestedSchema", answers),
            None => json!({"action": "decline", "content": null}),
        };
        self.peer.responder().result(&request["id"], result)
    }

    fn sign_in(&self, session_id: &str, service: &str) -> Result<String, RpcError> {
        self.begin_sign_in(session_id, service)
    }

    fn stop_job(&self, _session_id: &str, job: &str) -> Result<(), RpcError> {
        let turn = self.state.lock().ok().and_then(|s| s.turns.get(job).cloned());
        match turn {
            Some(turn) => self.interrupt(job, &turn),
            None => Err(RpcError::other("It has already finished.")),
        }
    }

    fn compact(&self, session_id: &str, turn: u64) -> Result<(), RpcError> {
        let serial = {
            let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
            if state.dead {
                return Err(RpcError::gone());
            }
            if state.running.contains_key(session_id) {
                return Err(busy());
            }
            state.starts += 1;
            let serial = state.starts;
            state.running.insert(
                session_id.to_string(),
                Running { serial, waiter: Waiter::Event(turn), id: None, early: Vec::new(), stop: false, compact: true },
            );
            state.turn_access = state.access;
            serial
        };
        let answer = self.peer.request(
            "thread/compact/start",
            json!({"threadId": session_id}),
            Some(Duration::from_secs(120)),
        );
        let mut state = self.state.lock().map_err(|_| RpcError::gone())?;
        let ours = state.running.get(session_id).filter(|running| running.serial == serial);
        match (answer, ours) {
            // Its end (`thread/compacted`, then `turn/completed`) may already
            // have told the turn it is over.
            (_, None) => Ok(()),
            (Ok(_), Some(running)) => {
                let (stop, id) = (running.stop, running.id.clone());
                drop(state);
                if stop {
                    if let Some(id) = id {
                        let _ = self.interrupt(session_id, &id);
                    }
                }
                Ok(())
            }
            (Err(error), Some(_)) => {
                state.running.remove(session_id);
                Err(error)
            }
        }
    }

    fn set_fast(&self, session_id: &str, on: bool) -> Result<(), RpcError> {
        let (can, _) = self.fast_news();
        if on && !can {
            return Err(RpcError::other("This model can't work faster."));
        }
        if let Ok(mut state) = self.state.lock() {
            state.fast = on && can;
            state.fast_asked = true;
        }
        let _ = self.events_tx.send(Event::Update {
            session_id: session_id.to_string(),
            update: Update::Fast { can, on: on && can },
        });
        Ok(())
    }

    fn shutdown(&self) {
        self.peer.shutdown();
    }

    fn error_output(&self) -> Option<String> {
        self.peer.error_output()
    }
}

impl Drop for Codex {
    fn drop(&mut self) {
        // Someone may still hold the connection, waiting for an answer.
        self.peer.shutdown();
    }
}
