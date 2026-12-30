//! Claude Code as a chat, through its streaming JSON mode.
//!
//! `claude -p --input-format stream-json --output-format stream-json` reads
//! your messages as JSON lines and writes everything it does as JSON lines:
//! `stream_event` pieces of the reply while it is written, whole `assistant`
//! messages (with their tool calls), `user` messages carrying tool results,
//! and a `result` when the turn ends. Next to that runs a small control
//! channel, `control_request` / `control_response` matched by `request_id`,
//! both ways: Dragent asks it to `initialize` (which lists the models and
//! their effort levels), `interrupt` and `set_model`; it asks Dragent
//! `can_use_tool` before a tool runs (`--permission-prompt-tool stdio`). A
//! message written while a turn runs joins that turn.
//!
//! The process is started per conversation, so [`Claude::spawn`] only keeps
//! how to start it and [`ChatDriver::open`] starts it. Effort and access are
//! set at launch: changing one restarts it on the same conversation before
//! the next turn.

mod apps;
mod context;
mod fast;
mod ultracode;
mod reader;
mod services;
mod tools;
mod turn;
mod work;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde_json::{json, Value};

use crate::access::{self, Access};
use crate::ask::{self, Answers};
use crate::options::{Choice, ModelEfforts, Picker, SessionOptions, SetVia};
use crate::rpc::{Event, RpcError};
use crate::update::{AgentCommand, Update};
use crate::{ChatDriver, SecretsClosed, Session, StopReason};
use reader::{Reader, Shared};
use tools::{rule_text, text};
use turn::{Turn, Waiter};

#[cfg(test)]
pub(crate) fn granted_for_chat(suggestions: &Value) -> Vec<Value> {
    tools::for_this_chat(Some(suggestions))
}

type Output = Arc<Mutex<Box<dyn Write + Send>>>;
type Waiters = Arc<Mutex<HashMap<String, mpsc::Sender<Result<Value, RpcError>>>>>;

/// The effort picker's config id.
const EFFORT: &str = "effort";
/// Choices under a plan.
const APPROVE_AND_EDIT: &str = "approve_edits";
const KEEP_PLANNING: &str = "keep_planning";

/// How to start the process.
struct Launch {
    program: PathBuf,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

/// What was chosen, to start the process with.
#[derive(Default)]
struct Settings {
    model: Option<String>,
    effort: Option<String>,
    access: Option<Access>,
    /// Granted with "Allow for this chat": kept across restarts.
    allow: Vec<String>,
    folders: Vec<String>,
    /// Work faster, when asked: kept across restarts.
    fast: bool,
    /// Split work among many helpers, when asked: kept across restarts.
    ultracode: bool,
    secrets: Option<SecretsClosed>,
    /// Not asked what the person may say next.
    no_suggestions: bool,
}

impl Settings {
    fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        let mut flag = |name: &str, value: String| args.extend([name.to_string(), value]);
        if let Some(model) = self.model.as_ref().filter(|m| *m != "default") {
            flag("--model", model.clone());
        }
        if let Some(effort) = &self.effort {
            flag("--effort", effort.clone());
        }
        if let Some(access) = self.access {
            flag("--permission-mode", access.claude_mode().into());
        }
        let mut settings = self.secrets.map_or_else(|| json!({}), SecretsClosed::claude_settings);
        if !self.allow.is_empty() || !self.folders.is_empty() {
            settings["permissions"]["allow"] = json!(self.allow);
            settings["permissions"]["additionalDirectories"] = json!(self.folders);
        }
        if self.fast {
            settings["fastMode"] = json!(true);
        }
        if self.ultracode {
            ultracode::switch(&mut settings, true);
        }
        if settings.as_object().is_some_and(|settings| !settings.is_empty()) {
            flag("--settings", settings.to_string());
        }
        args
    }
}

/// The models offered and the effort levels each takes.
#[derive(Default)]
struct Models {
    picker: Option<Picker>,
    efforts: HashMap<String, Vec<String>>,
    /// The level in use when none was chosen.
    default_effort: String,
    /// Models that can work faster.
    fast_models: Vec<String>,
    /// Each listed model with the one it stands for.
    stands_for: Vec<(String, String)>,
    /// What "default" is, by the name it is listed under when it is.
    usual: Option<String>,
}

impl Models {
    /// `model` as the list names it.
    fn listed(&self, model: &str) -> String {
        let mut others = self.stands_for.iter().filter(|(name, _)| name != "default");
        others.find(|(_, real)| real == model).map_or(model, |(name, _)| name).to_string()
    }


    fn levels(&self) -> &[String] {
        self.picker.as_ref().and_then(|p| self.efforts.get(&p.current)).map(Vec::as_slice).unwrap_or_default()
    }
}

/// Commands shown only in Claude Code's own terminal screen, or done by
/// Dragent itself: never offered in a chat.
const DROPPED: [&str; 25] = [
    "clear",
    "model",
    "effort",
    "fast",
    "config",
    "color",
    "focus",
    "agents",
    "mcp",
    "rename",
    "output-style",
    "usage",
    "usage-credits",
    "extra-usage",
    "heapdump",
    "goal",
    "compact",
    "context",
    "doctor",
    "list-agents",
    "workflow-launch-exec",
    "auto-mode-setup",
    "autocompact",
    "reload-plugins",
    "reload-skills",
];

/// The commands in `initialize`'s answer, minus the ones dropped above.
fn claude_commands(list: &[Value]) -> Vec<AgentCommand> {
    list.iter()
        .filter_map(|c| {
            let name = text(c, "name")?;
            if name.is_empty() || name.starts_with("__") || DROPPED.contains(&name.as_str()) {
                return None;
            }
            let mut about = text(c, "description").unwrap_or_default();
            for suffix in [" (user)", " (project)", "(user)", "(project)"] {
                if let Some(stripped) = about.trim_end().strip_suffix(suffix) {
                    about = stripped.trim_end().to_string();
                    break;
                }
            }
            Some(AgentCommand {
                skill: c.get("source").is_some() || name.contains(':'),
                hint: text(c, "argumentHint").filter(|h| !h.trim().is_empty()),
                name,
                about,
                path: None,
            })
        })
        .collect()
}

/// What a conversation starts from.
enum From<'a> {
    Nothing,
    /// Conversation by this id, going on in it.
    Itself(&'a str),
    /// A copy of one, up to a message of it.
    Copy(&'a str, Option<&'a str>),
}

/// Claude Code driven through its streaming JSON mode.
pub struct Claude {
    launch: Option<Launch>,
    pending_io: Mutex<Option<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)>>,
    out: Mutex<Option<Output>>,
    child: Mutex<Option<Child>>,
    cwd: Mutex<PathBuf>,
    waiters: Waiters,
    shared: Arc<Mutex<Shared>>,
    events_tx: mpsc::Sender<Event>,
    events: Mutex<Option<mpsc::Receiver<Event>>>,
    next_request: AtomicU64,
    models: Mutex<Models>,
    /// One message is started at a time (it may restart the process first).
    starting: Mutex<()>,
    errors: crate::jsonrpc::ErrorTail,
    connection: Arc<AtomicU64>,
    opened: Arc<AtomicBool>,
}

fn write_line(out: &Output, message: &Value) -> Result<(), RpcError> {
    let mut line = serde_json::to_vec(message).map_err(|e| RpcError::other(e.to_string()))?;
    line.push(b'\n');
    let mut out = out.lock().map_err(|_| RpcError::gone())?;
    out.write_all(&line).and_then(|_| out.flush()).map_err(|_| RpcError::gone())
}

fn user_message(id: &str, content: Vec<Value>) -> Value {
    json!({"type": "user", "uuid": id, "message": {"role": "user", "content": content}})
}

/// A fresh conversation or message id, in the form Claude Code takes.
fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn busy() -> RpcError {
    RpcError::other("Wait for the agent to finish this turn first.")
}

impl Claude {
    /// Keep how to start `program args…`; [`ChatDriver::open`] starts it.
    pub fn spawn(program: &Path, args: &[String], env: &[(String, String)]) -> Claude {
        let claude = Claude::new(Some(Launch { program: program.to_path_buf(), args: args.to_vec(), env: env.to_vec() }), None);
        if let Ok(mut shared) = claude.shared.lock() {
            shared.settings.secrets = SecretsClosed::said_in(env);
            shared.settings.no_suggestions = !crate::suggest::wanted_in(env);
        }
        claude
    }

    /// Over any reader and writer (a test's).
    pub fn over(reader: impl BufRead + Send + 'static, writer: impl Write + Send + 'static) -> Claude {
        Claude::new(None, Some((Box::new(reader), Box::new(writer))))
    }

    fn new(launch: Option<Launch>, io: Option<(Box<dyn BufRead + Send>, Box<dyn Write + Send>)>) -> Claude {
        let (tx, rx) = mpsc::channel();
        Claude {
            launch,
            pending_io: Mutex::new(io),
            out: Mutex::new(None),
            child: Mutex::new(None),
            cwd: Mutex::default(),
            waiters: Arc::default(),
            shared: Arc::default(),
            events_tx: tx,
            events: Mutex::new(Some(rx)),
            next_request: AtomicU64::new(0),
            models: Mutex::default(),
            starting: Mutex::default(),
            errors: Default::default(),
            connection: Arc::default(),
            opened: Arc::default(),
        }
    }

    fn shared(&self) -> Result<MutexGuard<'_, Shared>, RpcError> {
        self.shared.lock().map_err(|_| RpcError::gone())
    }

    /// One attempt at opening: start the process and ask what it offers.
    fn open_once(&self, cwd: &Path, from: From) -> Result<Session, RpcError> {
        let session = match from {
            From::Itself(session) => session.to_string(),
            _ => new_id(),
        };
        {
            let mut shared = self.shared()?;
            shared.session = session.clone();
            shared.saved = matches!(from, From::Itself(_));
            shared.copy_of = match from {
                From::Copy(session, at) => Some((session.to_string(), at.map(str::to_string))),
                _ => None,
            };
            shared.point = None;
        }
        *self.cwd.lock().map_err(|_| RpcError::gone())? = cwd.to_path_buf();
        self.connect(cwd)?;
        let hello = self.initialize()?;
        let listed: Vec<&Value> = hello.get("models").and_then(Value::as_array).into_iter().flatten().collect();
        let choices: Vec<Choice> = listed
            .iter()
            .filter_map(|m| {
                Some(Choice {
                    id: text(m, "value")?,
                    name: text(m, "displayName").or_else(|| text(m, "value"))?,
                    description: text(m, "description"),
                })
            })
            .collect();
        let efforts = listed
            .iter()
            .filter_map(|m| {
                let levels = m.get("supportedEffortLevels")?.as_array()?;
                Some((text(m, "value")?, levels.iter().filter_map(Value::as_str).map(str::to_string).collect()))
            })
            .collect();
        let stands_for: Vec<(String, String)> =
            listed.iter().filter_map(|m| Some((text(m, "value")?, text(m, "resolvedModel")?))).collect();
        let fast_models: Vec<String> = listed
            .iter()
            .filter(|m| m.get("supportsFastMode").and_then(Value::as_bool) == Some(true))
            .filter_map(|m| text(m, "value"))
            .collect();
        let chosen = self.shared()?.settings.model.clone();
        let picker = (!choices.is_empty()).then(|| Picker {
            current: chosen.unwrap_or_else(|| choices.iter().find(|c| c.id == "default").unwrap_or(&choices[0]).id.clone()),
            choices,
            via: SetVia::Model,
        });
        let current = picker.as_ref().map(|picker| picker.current.clone());
        let mut models =
            Models { picker, efforts, default_effort: String::new(), fast_models: fast_models.clone(), stands_for, usual: None };
        let usual = models.stands_for.iter().find(|(name, _)| name == "default").map(|(_, real)| real.clone());
        models.usual = usual.map(|real| models.listed(&real));
        *self.models.lock().map_err(|_| RpcError::gone())? = models;
        {
            let mut shared = self.shared()?;
            let can_now = current.as_ref().is_some_and(|model| fast_models.contains(model));
            let news = (can_now != shared.fast_state.supported).then(|| {
                shared.fast_state.supported = can_now;
                Update::Fast {
                    can: fast::can(can_now, &shared.fast_state.reason),
                    on: shared.fast_state.on && fast::can(can_now, &shared.fast_state.reason),
                }
            });
            if !can_now {
                shared.fast_state.on = false;
            }
            drop(shared);
            if let Some(update) = news {
                let session_id = self.shared()?.session.clone();
                let _ = self.events_tx.send(Event::Update { session_id, update });
            }
        }
        self.read_default_effort();
        self.look_at_ultracode();
        // Answered as news; one still connecting is asked about again later.
        let _ = write_line(&self.output()?, &services::question(0));
        Ok(Session { id: session, options: self.options() })
    }

    /// Say hello; the answer lists what it offers and its current mode.
    fn initialize(&self) -> Result<Value, RpcError> {
        let suggests = !self.shared()?.settings.no_suggestions;
        let hello = self.control(json!({"subtype": "initialize", "promptSuggestions": suggests, "forwardSubagentText": true}), Duration::from_secs(60))?;
        if let Some(mode) = text(&hello, "current_permission_mode") {
            let mut shared = self.shared()?;
            shared.mode.clear();
            shared.take_mode(&mode);
        }
        if let Some(commands) = hello.get("commands").and_then(Value::as_array) {
            let commands = claude_commands(commands);
            let session_id = self.shared.lock().map(|s| s.session.clone()).unwrap_or_default();
            let _ = self.events_tx.send(Event::Update { session_id, update: Update::Commands(commands) });
        }
        // Whether the chosen model can go faster, and whether it is.
        let supported = {
            let listed: Vec<&Value> = hello.get("models").and_then(Value::as_array).into_iter().flatten().collect();
            let chosen = self.shared.lock().ok().and_then(|s| s.settings.model.clone());
            let current = chosen
                .or_else(|| listed.iter().find(|m| text(m, "value").as_deref() == Some("default")).and_then(|m| text(m, "value")))
                .or_else(|| listed.first().and_then(|m| text(m, "value")));
            current.is_some_and(|model| {
                listed
                    .iter()
                    .find(|m| text(m, "value").as_deref() == Some(model.as_str()))
                    .is_some_and(|m| m.get("supportsFastMode").and_then(Value::as_bool) == Some(true))
            })
        };
        {
            let mut shared = self.shared()?;
            // The support itself is taken in `open_once`, which reports it.
            let mut probe = shared.fast_state.clone();
            probe.supported = supported;
            let news = fast::take(&hello, &mut probe);
            shared.fast_state.on = probe.on;
            shared.fast_state.reason = probe.reason;
            if let Some(update) = news {
                let session_id = shared.session.clone();
                drop(shared);
                let _ = self.events_tx.send(Event::Update { session_id, update });
            }
        }
        Ok(hello)
    }

    /// Ask which effort level is in use, when the model has levels and none
    /// was chosen. An older Claude Code can't say; the picker is then blank.
    fn read_default_effort(&self) {
        // One lock at a time: the order elsewhere is `shared`, then `models`.
        let chosen = self.shared.lock().is_ok_and(|s| s.settings.effort.is_some());
        let without_levels = self.models.lock().map_or(true, |m| m.levels().is_empty());
        if chosen || without_levels {
            return;
        }
        let level = self
            .control(json!({"subtype": "get_settings"}), Duration::from_secs(5))
            .ok()
            .and_then(|answer| answer.pointer("/applied/effort").and_then(Value::as_str).map(str::to_string));
        if let Ok(mut models) = self.models.lock() {
            models.default_effort = level.unwrap_or_default();
        }
    }

    fn options(&self) -> SessionOptions {
        let (Ok(shared), Ok(models)) = (self.shared.lock(), self.models.lock()) else {
            return SessionOptions::default();
        };
        let effort = (!models.levels().is_empty()).then(|| Picker {
            current: shared.settings.effort.clone().unwrap_or_else(|| models.default_effort.clone()),
            choices: models.levels().iter().map(|e| Choice { id: e.clone(), name: e.clone(), description: None }).collect(),
            via: SetVia::ConfigOption(EFFORT.into()),
        });
        let mode = shared
            .settings
            .access
            .or_else(|| Access::from_claude_mode(&shared.mode))
            .map_or_else(|| shared.mode.clone(), |a| a.id().to_string());
        SessionOptions { model: models.picker.clone(), mode: Some(access::picker(mode)), effort, switches: Vec::new() }
    }

    /// Restart on the same conversation when a setting needs it.
    fn apply_settings(&self) -> Result<(), RpcError> {
        if !std::mem::take(&mut self.shared()?.stale) {
            return Ok(());
        }
        let cwd = self.cwd.lock().map_err(|_| RpcError::gone())?.clone();
        // A failed restart is this call's error, not the agent stopping.
        self.opened.store(false, Ordering::SeqCst);
        self.connection.fetch_add(1, Ordering::SeqCst);
        self.shutdown();
        if let Ok(mut waiters) = self.waiters.lock() {
            waiters.clear();
        }
        let restarted = self.connect(&cwd).and_then(|()| self.initialize().map(|_| ()));
        self.opened.store(true, Ordering::SeqCst);
        // Still stale after a failure, so the next message tries again.
        self.shared()?.stale |= restarted.is_err();
        restarted
    }

    /// Start a turn with these content blocks.
    fn start_turn(&self, waiter: Waiter, content: Vec<Value>) -> Result<(), RpcError> {
        let _one = self.starting.lock().map_err(|_| RpcError::gone())?;
        let running = match &self.shared()?.turn {
            // A `prompt` over another joins it, as Claude Code takes it.
            Some(turn) if matches!((&turn.waiter, &waiter), (Waiter::Call(_), Waiter::Call(_))) => true,
            Some(_) => return Err(busy()),
            None => false,
        };
        if !running {
            self.apply_settings()?;
        }
        let out = self.output()?;
        let id = new_id();
        {
            let mut shared = self.shared()?;
            if shared.dead {
                return Err(RpcError::gone());
            }
            shared.turn = Some(Turn::new(waiter, id.clone()));
        }
        if let Err(error) = write_line(&out, &user_message(&id, content)) {
            let mut shared = self.shared()?;
            // Already ended by the reader: that end was the answer.
            if !shared.turn.as_ref().is_some_and(|t| t.has(&id)) {
                return Ok(());
            }
            shared.turn = None;
            return Err(error);
        }
        self.shared()?.saved = true;
        Ok(())
    }

    fn output(&self) -> Result<Output, RpcError> {
        self.out.lock().ok().and_then(|o| o.clone()).ok_or_else(RpcError::gone)
    }

    fn request_id(&self) -> String {
        format!("dragent-{}", self.next_request.fetch_add(1, Ordering::Relaxed))
    }

    /// Ask on the control channel and wait for the answer.
    fn control(&self, request: Value, timeout: Duration) -> Result<Value, RpcError> {
        let id = self.request_id();
        let (tx, rx) = mpsc::channel();
        self.waiters.lock().map_err(|_| RpcError::gone())?.insert(id.clone(), tx);
        write_line(&self.output()?, &json!({"type": "control_request", "request_id": id, "request": request}))?;
        rx.recv_timeout(timeout).map_err(|_| RpcError::timed_out("control request"))?
    }

    /// Start the process (or take the test's pipes) and its reader.
    fn connect(&self, cwd: &Path) -> Result<(), RpcError> {
        let (reader, writer): (Box<dyn BufRead + Send>, Box<dyn Write + Send>) =
            match self.pending_io.lock().ok().and_then(|mut io| io.take()) {
                Some(io) => io,
                None => {
                    let launch = self.launch.as_ref().ok_or_else(RpcError::gone)?;
                    let mut args = launch.args.clone();
                    args.extend(
                        [
                            "-p",
                            "--input-format",
                            "stream-json",
                            "--output-format",
                            "stream-json",
                            "--verbose",
                            "--include-partial-messages",
                            "--permission-prompt-tool",
                            "stdio",
                        ]
                        .map(str::to_string),
                    );
                    {
                        let shared = self.shared()?;
                        args.extend(shared.settings.args());
                        args.extend(shared.conversation_args());
                    }
                    let mut child = crate::jsonrpc::spawn_piped(&launch.program, &args, cwd, &launch.env, &self.errors)
                        .map_err(|e| RpcError::other(format!("Couldn't start Claude Code: {e}")))?;
                    let stdin = child.stdin.take().ok_or_else(RpcError::gone)?;
                    let stdout = child.stdout.take().ok_or_else(RpcError::gone)?;
                    *self.child.lock().map_err(|_| RpcError::gone())? = Some(child);
                    (Box::new(BufReader::new(stdout)), Box::new(stdin))
                }
            };
        let out: Output = Arc::new(Mutex::new(writer));
        *self.out.lock().map_err(|_| RpcError::gone())? = Some(out.clone());
        {
            let mut shared = self.shared()?;
            shared.dead = false;
            shared.reports_ids = false;
            shared.own_turn = false;
        }
        let reader_state = Reader {
            connection: self.connection.fetch_add(1, Ordering::SeqCst) + 1,
            newest: self.connection.clone(),
            opened: self.opened.clone(),
            out,
            waiters: self.waiters.clone(),
            shared: self.shared.clone(),
            events: self.events_tx.clone(),
        };
        std::thread::Builder::new()
            .name("claude-stream-reader".into())
            .spawn(move || reader_state.run(reader))
            .map_err(|e| RpcError::other(e.to_string()))?;
        Ok(())
    }

    /// Remember what "Allow for this chat" granted.
    fn grant(&self, permissions: &[Value]) {
        let mut changed = None;
        if let Ok(mut shared) = self.shared.lock() {
            for permission in permissions {
                let list = |key: &str| permission.get(key).and_then(Value::as_array).into_iter().flatten();
                shared.settings.allow.extend(list("rules").filter_map(rule_text));
                shared.settings.folders.extend(list("directories").filter_map(Value::as_str).map(str::to_string));
                if let Some(access) = text(permission, "mode").as_deref().and_then(Access::from_claude_mode) {
                    shared.settings.access = Some(access);
                    shared.mode = access.claude_mode().into();
                    changed = Some((shared.session.clone(), access));
                }
            }
        }
        if let Some((session_id, access)) = changed {
            let update = Update::ModeChanged(access.id().into());
            let _ = self.events_tx.send(Event::Update { session_id, update });
        }
    }
}

impl ChatDriver for Claude {
    fn take_events(&self) -> Option<mpsc::Receiver<Event>> {
        self.events.lock().ok()?.take()
    }

    fn open(&self, cwd: &Path, resume: Option<&str>) -> Result<Session, RpcError> {
        let from = resume.map_or(From::Nothing, From::Itself);
        let opened = match self.open_once(cwd, from) {
            // The conversation couldn't be reopened (moved, from another
            // version, still open elsewhere): start a new one instead.
            Err(error) if resume.is_some() && self.launch.is_some() => {
                log::warn!("[chat] Claude Code couldn't reopen the conversation ({error}); starting a new one");
                // Make the failed attempt stale before stopping it: its
                // ending must not read as the new agent stopping (which
                // restarted and killed the healthy one).
                self.connection.fetch_add(1, Ordering::SeqCst);
                self.shutdown();
                self.open_once(cwd, From::Nothing).map_err(|_| error)
            }
            opened => opened,
        };
        if opened.is_ok() {
            self.opened.store(true, Ordering::SeqCst);
        }
        opened
    }

    fn fork(&self, cwd: &Path, session: &str, at: Option<&str>) -> Result<Session, RpcError> {
        let opened = self.open_once(cwd, From::Copy(session, at));
        match opened {
            Ok(_) => self.opened.store(true, Ordering::SeqCst),
            // Stale before it is stopped, as in `open`, which may follow.
            Err(_) => {
                self.connection.fetch_add(1, Ordering::SeqCst);
                self.shutdown();
            }
        }
        opened
    }

    fn point(&self) -> Option<String> {
        self.shared.lock().ok()?.point.clone()
    }

    fn replays_history(&self) -> bool {
        false
    }

    fn prompt(&self, _session_id: &str, message: &str) -> Result<StopReason, RpcError> {
        let (tx, rx) = mpsc::channel();
        self.start_turn(Waiter::Call(tx), vec![json!({"type": "text", "text": message})])?;
        rx.recv().map_err(|_| RpcError::gone())?
    }

    fn send(&self, _session_id: &str, turn: u64, message: &str, files: &[PathBuf]) -> Result<(), RpcError> {
        let content = crate::attach::claude_content(message, files)?;
        self.start_turn(Waiter::Event(turn), content)
    }

    fn steer(&self, _session_id: &str, turn: u64, message: &str) -> Result<(), RpcError> {
        let out = self.output()?;
        let id = new_id();
        {
            let mut shared = self.shared()?;
            // Without ids, a message that missed the turn couldn't be told apart.
            if !shared.reports_ids {
                return Err(RpcError::other("This version of Claude Code can't be steered while it works."));
            }
            let running = shared.turn.as_mut().filter(|t| matches!(t.waiter, Waiter::Event(n) if n == turn) && !t.stopped);
            let Some(running) = running else {
                return Err(RpcError::other("That turn has already ended."));
            };
            // Added before writing, so the turn waits for its answer.
            running.add(id.clone());
        }
        // Written unlocked: the reader must keep draining meanwhile.
        write_line(&out, &user_message(&id, vec![json!({"type": "text", "text": message})])).inspect_err(|_| {
            let Ok(mut shared) = self.shared.lock() else { return };
            if let Some(end) = shared.turn.as_mut().and_then(|t| t.forget(&id)) {
                shared.finish(end, &self.events_tx);
            }
        })
    }

    fn cancel(&self, _session_id: &str) -> Result<(), RpcError> {
        {
            let mut shared = self.shared()?;
            shared.own_stopped = shared.own_turn;
            if let Some(turn) = shared.turn.as_mut() {
                turn.stopped = true;
            }
        }
        // Queued messages are dropped too: nothing new starts after a stop.
        let request = json!({"subtype": "interrupt", "cancel_queued": true});
        write_line(&self.output()?, &json!({"type": "control_request", "request_id": self.request_id(), "request": request}))
    }

    fn usual_model(&self) -> Option<String> {
        self.models.lock().ok()?.usual.clone()
    }

    /// Before [`ChatDriver::open`] the choice is kept for the launch.
    fn efforts(&self) -> Vec<ModelEfforts> {
        let Ok(models) = self.models.lock() else { return Vec::new() };
        let mut all: Vec<ModelEfforts> = models
            .efforts
            .iter()
            .filter(|(_, levels)| !levels.is_empty())
            .map(|(model, levels)| ModelEfforts {
                model: model.clone(),
                levels: levels.clone(),
                usual: Some(models.default_effort.clone()).filter(|level| levels.contains(level)),
            })
            .collect();
        all.sort_by(|a, b| a.model.cmp(&b.model));
        all
    }

    fn set_option(&self, _session_id: &str, via: &SetVia, value: &str) -> Result<Option<SessionOptions>, RpcError> {
        let open = self.out.lock().is_ok_and(|o| o.is_some());
        match via {
            SetVia::Model => {
                if open {
                    self.control(json!({"subtype": "set_model", "model": value}), Duration::from_secs(30))?;
                }
                let mut shared = self.shared()?;
                let mut models = self.models.lock().map_err(|_| RpcError::gone())?;
                if let Some(picker) = models.picker.as_mut() {
                    picker.current = value.to_string();
                }
                models.default_effort.clear();
                shared.settings.model = Some(value.to_string());
                // An effort the new model doesn't take falls back to its own.
                if shared.settings.effort.as_ref().is_some_and(|e| open && !models.levels().contains(e)) {
                    shared.settings.effort = None;
                    shared.stale = true;
                }
                let fast_news = {
                    let can_now = models.fast_models.iter().any(|model| model == value);
                    let before = (fast::can(shared.fast_state.supported, &shared.fast_state.reason), shared.fast_state.on);
                    shared.fast_state.supported = can_now;
                    if !can_now {
                        shared.fast_state.on = false;
                    }
                    let now_can = fast::can(can_now, &shared.fast_state.reason);
                    let now = (now_can, shared.fast_state.on && now_can);
                    (before != now).then_some((shared.session.clone(), Update::Fast { can: now.0, on: now.1 }))
                };
                drop((models, shared));
                if open {
                    self.read_default_effort();
                    self.look_at_ultracode();
                }
                if let Some((session_id, update)) = fast_news {
                    let _ = self.events_tx.send(Event::Update { session_id, update });
                }
            }
            SetVia::ConfigOption(id) if id == EFFORT => {
                let offered = self.models.lock().map_err(|_| RpcError::gone())?.levels().to_vec();
                if open && !offered.iter().any(|e| e == value) {
                    return Err(RpcError::other("This model doesn't offer that effort level."));
                }
                let mut shared = self.shared()?;
                if shared.settings.effort.as_deref() != Some(value) {
                    shared.settings.effort = Some(value.to_string());
                    shared.stale = open;
                }
            }
            SetVia::Mode => {
                let access = Access::parse(value).ok_or_else(|| RpcError::other("That access level isn't offered."))?;
                let mut shared = self.shared()?;
                let now = shared.settings.access.or_else(|| Access::from_claude_mode(&shared.mode));
                shared.settings.access = Some(access);
                shared.stale |= open && now != Some(access);
            }
            SetVia::ConfigOption(_) => return Ok(None),
        }
        Ok(open.then(|| self.options()))
    }

    fn answer_permission(&self, request: &Value, option_id: Option<&str>) -> Result<(), RpcError> {
        let id = text(request, "request_id").unwrap_or_default();
        let input = request.get("input").cloned().unwrap_or(json!({}));
        let answer = match option_id {
            Some("allow") => json!({"behavior": "allow", "updatedInput": input}),
            Some("allow_always" | APPROVE_AND_EDIT) => {
                let granted = request.get("suggestions").and_then(Value::as_array).cloned().unwrap_or_default();
                self.grant(&granted);
                json!({"behavior": "allow", "updatedInput": input, "updatedPermissions": granted})
            }
            Some(KEEP_PLANNING) => json!({"behavior": "deny", "message": "The person wants to keep planning. Ask what to change, or wait for their next message."}),
            Some(_) => json!({"behavior": "deny", "message": "The person declined this."}),
            None => json!({"behavior": "deny", "message": "The person stopped the turn.", "interrupt": true}),
        };
        write_line(&self.output()?, &json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": answer}}))
    }

    fn answer_form(&self, request: &Value, answers: Option<&Answers>) -> Result<(), RpcError> {
        let id = text(request, "request_id").unwrap_or_default();
        let response = match (request.get("elicitation"), answers) {
            (Some(_), None) => json!({"action": "decline"}),
            (Some(form), Some(answers)) => ask::elicited(form, "requested_schema", answers),
            (None, Some(answers)) => {
                json!({"behavior": "allow", "updatedInput": ask::claude_answered(&request["input"], answers)})
            }
            (None, None) => json!({"behavior": "deny", "message": "The person chose not to answer. Go on without it, or ask in your reply."}),
        };
        write_line(&self.output()?, &json!({"type": "control_response", "response": {"subtype": "success", "request_id": id, "response": response}}))
    }

    fn sign_in(&self, _session_id: &str, service: &str) -> Result<String, RpcError> {
        self.begin_sign_in(service)
    }

    fn stop_job(&self, _session_id: &str, job: &str) -> Result<(), RpcError> {
        self.control(json!({"subtype": "stop_task", "task_id": job}), Duration::from_secs(10)).map(|_| ())
    }

    fn compact(&self, _session_id: &str, turn: u64) -> Result<(), RpcError> {
        self.start_turn(Waiter::Event(turn), vec![json!({"type": "text", "text": "/compact"})])
    }

    fn set_fast(&self, _session_id: &str, on: bool) -> Result<(), RpcError> {
        let (supported, reason) = {
            let shared = self.shared()?;
            (shared.fast_state.supported, shared.fast_state.reason.clone())
        };
        if on && !(supported && fast::can(supported, &reason)) {
            return Err(RpcError::other("This model can't work faster right now."));
        }
        if on || self.shared()?.fast_state.on || self.shared()?.settings.fast {
            // Turning on is also the opt-in `sdk_opt_in_required` waits for.
            // Turning off is best-effort: a restart starts without the flag.
            let applied = self.control(
                json!({"subtype": "apply_flag_settings", "settings": {"fastMode": on}}),
                Duration::from_secs(30),
            );
            if on {
                applied?;
            }
        }
        let mut shared = self.shared()?;
        shared.settings.fast = on;
        if on && reason.as_deref() == Some(fast::OPT_IN) {
            shared.fast_state.reason = None;
        }
        let can_now = fast::can(shared.fast_state.supported, &shared.fast_state.reason);
        shared.fast_state.on = on && can_now;
        let now_on = shared.fast_state.on;
        let session_id = shared.session.clone();
        drop(shared);
        let _ = self.events_tx.send(Event::Update {
            session_id,
            update: Update::Fast { can: can_now, on: now_on },
        });
        Ok(())
    }

    fn set_ultracode(&self, _session_id: &str, on: bool) -> Result<(), RpcError> {
        self.switch_ultracode(on)
    }

    fn shutdown(&self) {
        if let Some(mut child) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn error_output(&self) -> Option<String> {
        crate::jsonrpc::error_text(&self.errors)
    }
}

impl Drop for Claude {
    fn drop(&mut self) {
        self.shutdown();
    }
}
