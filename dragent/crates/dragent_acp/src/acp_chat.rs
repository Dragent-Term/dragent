//! An ACP agent as an agent chat: messages are sent without waiting, and what
//! it may do follows the same access levels as every other agent.
//!
//! These agents name their modes differently and few have one for each level,
//! so the driver picks the closest mode that allows no more, and answers the
//! questions a higher level makes needless.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use serde_json::{json, Value};

use crate::access::{self, Access};
use crate::jsonrpc::Responder;
use crate::{
    attach, Agent, ChatDriver, Event, PermissionRequest, Picker, RpcError, Session, SessionOptions,
    SetVia, StopReason, ToolsServer, Update,
};

struct Shared {
    access: Mutex<Access>,
    events: Mutex<Option<mpsc::Sender<Event>>>,
    /// Names of the commands the agent last offered.
    commands: Mutex<Vec<String>>,
}

pub struct AcpChat {
    agent: Arc<Agent>,
    shared: Arc<Shared>,
    /// What came from the agent and from the turns sent to it.
    heard: Mutex<Option<mpsc::Receiver<Event>>>,
    /// The agent's own modes, by the session.
    modes: Mutex<Option<Picker>>,
    images: AtomicBool,
    /// See [`crate::agents::ChatAgent::asking_mode`].
    asking: Option<&'static str>,
    /// Tools servers it is given, as the protocol writes them.
    tools: Vec<Value>,
    about: Option<String>,
    /// `about` hasn't been said in this conversation yet.
    untold: AtomicBool,
}

/// Modes that fit `access`, best first. None of them allows more.
fn modes_for(access: Access) -> &'static [&'static str] {
    const ASKS: [&str; 4] = ["default", "build", "agent", "code"];
    match access {
        Access::Plan => &["plan"],
        Access::Ask => &ASKS,
        Access::AcceptEdits => &["autoedit", "acceptedits", "default", "build", "agent", "code"],
        Access::Full => &["yolo", "autopilot", "bypasspermissions", "default", "build", "agent", "code"],
    }
}

/// "auto-edit" and "https://…/session-modes#agent" as the names above.
fn plain(mode: &str) -> String {
    let name = mode.rsplit('#').next().unwrap_or(mode);
    name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_ascii_lowercase()
}

/// ACP sign-in methods that only read what is on the computer (Grok's).
const SAVED_LOGINS: [&str; 2] = ["cached_token", "xai.api_key"];

/// The agent's own mode that asks, by its id or its name.
fn asking_id(modes: &Picker, asking: &str) -> Option<String> {
    let asking = plain(asking);
    let choice = modes.choices.iter().find(|choice| plain(&choice.id) == asking || plain(&choice.name) == asking)?;
    Some(choice.id.clone())
}

fn mode_id(modes: &Picker, access: Access) -> Option<String> {
    modes_for(access).iter().find_map(|name| {
        let choice = modes.choices.iter().find(|choice| plain(&choice.id) == *name)?;
        Some(choice.id.clone())
    })
}

/// The option that lets `request` through, when `access` needs no asking.
fn granted(access: Access, request: &PermissionRequest) -> Option<&str> {
    let grants = match access {
        Access::Full => true,
        Access::AcceptEdits => request.tool.kind == "edit",
        Access::Plan | Access::Ask => false,
    };
    request.allowing().filter(|_| grants).map(|option| option.id.as_str())
}

impl Shared {
    fn access(&self) -> Access {
        self.access.lock().map_or(Access::Plan, |access| *access)
    }

    /// Everything the agent says comes by here first.
    fn hear(&self, event: Event, responder: &Responder) -> Option<Event> {
        match event {
            Event::Permission(request) => {
                if let Some(option) = granted(self.access(), &request) {
                    let outcome = json!({"outcome": {"outcome": "selected", "optionId": option}});
                    let _ = responder.result(&request.request, outcome);
                    return None;
                }
                Some(Event::Permission(request))
            }
            // Its modes are not the person's access levels.
            Event::Update { update: Update::ModeChanged(_), .. } => None,
            Event::Update { session_id, update: Update::OptionsChanged(options) } => {
                let options = self.with_access(options);
                Some(Event::Update { session_id, update: Update::OptionsChanged(options) })
            }
            Event::Update { session_id, update: Update::Commands(list) } => {
                if let Ok(mut commands) = self.commands.lock() {
                    *commands = list.iter().map(|command| command.name.clone()).collect();
                }
                Some(Event::Update { session_id, update: Update::Commands(list) })
            }
            other => Some(other),
        }
    }

    fn with_access(&self, options: SessionOptions) -> SessionOptions {
        SessionOptions { mode: Some(access::picker(self.access().id().into())), ..options }
    }
}

impl AcpChat {
    pub fn spawn(program: &Path, args: &[String], cwd: &Path, env: &[(String, String)]) -> std::io::Result<AcpChat> {
        Self::made(|first| Agent::spawn_with(program, args, cwd, env, first))
    }

    /// Over any reader and writer: a test's.
    pub fn over(reader: impl BufRead + Send + 'static, writer: impl Write + Send + 'static) -> AcpChat {
        match Self::made(|first| Ok(Agent::over_with(reader, writer, first))) {
            Ok(chat) => chat,
            Err(_) => unreachable!("nothing is started"),
        }
    }

    fn made(
        start: impl FnOnce(Box<dyn Fn(Event, &Responder) -> Option<Event> + Send>) -> std::io::Result<Agent>,
    ) -> std::io::Result<AcpChat> {
        let (sender, heard) = mpsc::channel();
        let shared = Arc::new(Shared {
            access: Mutex::new(Access::Ask),
            events: Mutex::new(Some(sender)),
            commands: Mutex::default(),
        });
        let first = {
            let shared = shared.clone();
            // Straight into our own channel, so a turn's end never overtakes
            // the words before it.
            Box::new(move |event: Event, responder: &Responder| {
                let gone = event == Event::Exited;
                let event = shared.hear(event, responder)?;
                if let Ok(mut events) = shared.events.lock() {
                    let _ = events.as_ref().map(|events| events.send(event));
                    if gone {
                        *events = None;
                    }
                }
                None
            })
        };
        Ok(AcpChat {
            agent: Arc::new(start(first)?),
            shared,
            heard: Mutex::new(Some(heard)),
            modes: Mutex::default(),
            images: AtomicBool::new(false),
            asking: None,
            tools: Vec::new(),
            about: None,
            untold: AtomicBool::new(false),
        })
    }

    /// The mode this agent has to be put in before it asks.
    pub fn asking_in(mut self, mode: Option<&'static str>) -> AcpChat {
        self.asking = mode;
        self
    }

    /// Tools servers the agent starts with each conversation.
    pub fn with_tools(mut self, tools: Vec<ToolsServer>) -> AcpChat {
        self.tools = tools.iter().map(ToolsServer::to_acp).collect();
        let about: Vec<String> = tools.into_iter().filter_map(|server| server.about).collect();
        self.about = Some(about.join("\n\n")).filter(|about| !about.is_empty());
        self
    }

    /// A new conversation, in which nothing has been said.
    fn begin(&self, cwd: &Path) -> Result<Session, RpcError> {
        let with_tools = std::cell::Cell::new(false);
        let session = self.opened(|tools| {
            with_tools.set(!tools.is_empty());
            self.agent.new_session_with(cwd, tools)
        })?;
        self.untold.store(with_tools.get(), Ordering::Relaxed);
        Ok(session)
    }

    /// `content` with what there is to say of the tools, once. A command of
    /// the agent's own goes as it was typed.
    fn telling(&self, text: &str, mut content: Value) -> Value {
        let Some(about) = self.about.as_ref().filter(|_| !text.trim_start().starts_with('/')) else {
            return content;
        };
        if self.untold.swap(false, Ordering::Relaxed) {
            if let Some(blocks) = content.as_array_mut() {
                blocks.push(json!({"type": "text", "text": format!("<system-reminder>\n{about}\n</system-reminder>")}));
            }
        }
        content
    }

    /// Open a conversation with our tools; without them when the agent
    /// refuses it because of them, as a chat without tools beats none.
    fn opened(&self, open: impl Fn(&[Value]) -> Result<Session, RpcError>) -> Result<Session, RpcError> {
        match open(&self.tools) {
            Err(error) if !self.tools.is_empty() && !error.needs_login() => open(&[]).map_err(|_| error),
            opened => opened,
        }
    }

    /// Some agents have a sign-in but use it only when told to. Others would
    /// open a browser here: signing in is the person's to start.
    fn use_saved_login(&self, hello: &Value) -> bool {
        let offered = hello.get("authMethods").and_then(Value::as_array);
        let offers = |id: &str| offered.is_some_and(|all| all.iter().any(|method| method["id"] == id));
        SAVED_LOGINS.iter().filter(|id| offers(id)).any(|id| {
            let limit = Some(std::time::Duration::from_secs(30));
            self.agent.request("authenticate", json!({"methodId": id}), limit).is_ok()
        })
    }

    /// Put the agent in the mode for `access`; never in one that allows more.
    fn enter(&self, session: &str, access: Access) -> Result<(), RpcError> {
        let modes = self.modes.lock().map_err(|_| RpcError::gone())?.clone();
        let asking = self.asking.filter(|_| access != Access::Plan);
        let found = modes.as_ref().and_then(|modes| match asking {
            Some(asking) if access == Access::Ask => asking_id(modes, asking),
            Some(asking) => mode_id(modes, access).or_else(|| asking_id(modes, asking)),
            None => mode_id(modes, access),
        });
        // It would go on unasked in whatever mode it started in.
        if found.is_none() && asking.is_some() && access != Access::Full {
            return Err(RpcError::other(
                "This version of the agent can't be told to ask first. Update it, or choose Full access.",
            ));
        }
        let mode = found;
        let (Some(mut modes), Some(mode)) = (modes, mode) else {
            return match access {
                // Without a mode it asks about everything it does.
                Access::Plan => Err(RpcError::other("This agent has no plan mode. Choose another access.")),
                _ => Ok(()),
            };
        };
        if modes.current != mode {
            if let Err(error) = self.agent.set_option(session, &modes.via, &mode) {
                // Some refuse a mode that doesn't ask in a folder they don't
                // know. While it asks, what the person allowed is granted
                // here all the same.
                let asks = modes_for(Access::Ask).contains(&plain(&modes.current).as_str());
                return match access {
                    Access::AcceptEdits | Access::Full if asks => Ok(()),
                    _ => Err(error),
                };
            }
            modes.current = mode;
            if let Ok(mut held) = self.modes.lock() {
                *held = Some(modes);
            }
        }
        Ok(())
    }
}

impl ChatDriver for AcpChat {
    fn take_events(&self) -> Option<mpsc::Receiver<Event>> {
        self.heard.lock().ok()?.take()
    }

    fn open(&self, cwd: &Path, resume: Option<&str>) -> Result<Session, RpcError> {
        let hello = self.agent.initialize()?;
        let can = |what: &str| hello.pointer(what).and_then(Value::as_bool).unwrap_or(false);
        self.images.store(can("/agentCapabilities/promptCapabilities/image"), Ordering::Relaxed);
        let resume = resume.filter(|_| can("/agentCapabilities/loadSession"));
        let start = || match resume {
            Some(id) => {
                let loaded = self.opened(|tools| self.agent.load_session_with(id, cwd, tools));
                loaded.or_else(|error| match error.needs_login() {
                    true => Err(error),
                    false => self.begin(cwd),
                })
            }
            None => self.begin(cwd),
        };
        let session = start().or_else(|error| match error.needs_login() && self.use_saved_login(&hello) {
            true => start(),
            false => Err(error),
        })?;
        if let Ok(mut modes) = self.modes.lock() {
            *modes = session.options.mode.clone();
        }
        self.enter(&session.id, self.shared.access())?;
        Ok(Session { options: self.shared.with_access(session.options), ..session })
    }

    fn replays_history(&self) -> bool {
        true
    }

    fn prompt(&self, session_id: &str, text: &str) -> Result<StopReason, RpcError> {
        self.agent.prompt(session_id, text)
    }

    fn send(&self, session_id: &str, turn: u64, text: &str, files: &[PathBuf]) -> Result<(), RpcError> {
        let content = attach::acp_content(text, files, self.images.load(Ordering::Relaxed))?;
        let content = self.telling(text, content);
        let events = self.shared.events.lock().map_err(|_| RpcError::gone())?.clone();
        let events = events.ok_or_else(RpcError::gone)?;
        let (agent, session_id) = (self.agent.clone(), session_id.to_string());
        let waiting = std::thread::Builder::new().name("acp-turn".into());
        let started = waiting.spawn(move || {
            let result = agent.prompt_with(&session_id, content);
            let _ = events.send(Event::TurnEnded { session_id, turn, result });
        });
        started.map(|_| ()).map_err(|error| RpcError::other(error.to_string()))
    }

    fn cancel(&self, session_id: &str) -> Result<(), RpcError> {
        self.agent.cancel(session_id)
    }

    fn compact(&self, session_id: &str, turn: u64) -> Result<(), RpcError> {
        let listed = self.shared.commands.lock().is_ok_and(|commands| commands.iter().any(|name| name == "compact"));
        if !listed {
            return Err(RpcError::other("This agent can't make room when asked."));
        }
        self.send(session_id, turn, "/compact", &[])
    }

    fn set_option(&self, session_id: &str, via: &SetVia, value: &str) -> Result<Option<SessionOptions>, RpcError> {
        if *via != SetVia::Mode {
            // Nothing can be chosen before there is a session.
            if session_id.is_empty() {
                return Ok(None);
            }
            let options = self.agent.set_option(session_id, via, value)?;
            return Ok(options.map(|options| self.shared.with_access(options)));
        }
        let access = Access::parse(value).ok_or_else(|| RpcError::other(format!("There is no access level {value}.")))?;
        if !session_id.is_empty() {
            self.enter(session_id, access)?;
        }
        *self.shared.access.lock().map_err(|_| RpcError::gone())? = access;
        Ok(None)
    }

    fn answer_permission(&self, request: &Value, option_id: Option<&str>) -> Result<(), RpcError> {
        self.agent.answer_permission(request, option_id)
    }

    fn shutdown(&self) {
        self.agent.shutdown();
    }

    fn error_output(&self) -> Option<String> {
        self.agent.error_output()
    }
}
