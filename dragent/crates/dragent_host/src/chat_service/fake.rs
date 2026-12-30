//! An agent that does what the messages tell it, one instruction a line, and
//! writes down everything it was asked (`agent.log` in the chat's folder).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use dragent_acp::{
    Answers, ChatDriver, Choice, Event, JobKind, JobPatch, JobState, PermissionOption, PermissionRequest, Picker, RpcError, Session,
    SessionOptions, SetVia, StopReason, ToolCall, Update,
};
use serde_json::{json, Value};

use super::agent::{Launch, StartAgent, StartError};

pub struct FakeAgents;

impl StartAgent for FakeAgents {
    fn check(&self, launch: &Launch) -> Result<(), StartError> {
        match launch.agent.as_str() {
            "missing" => Err(StartError::NotInstalled(
                "missing isn't installed on this computer.".into(),
            )),
            "gemini" => Err(StartError::NotInstalled(
                "Gemini CLI isn't installed on this computer.".into(),
            )),
            "copilot" => Err(StartError::SignIn(
                "Sign in to Copilot first.".into(),
            )),
            _ => Ok(()),
        }
    }

    fn start(&self, launch: &Launch) -> Result<Arc<dyn ChatDriver>, StartError> {
        self.check(launch)?;
        let (events, taken) = channel();
        let agent = Arc::new_cyclic(|me| Fake {
            me: me.clone(),
            folder: launch.folder.clone(),
            events,
            taken: Mutex::new(Some(taken)),
            now: Mutex::default(),
            point: Mutex::default(),
        });
        agent.log(&format!("start {:?}", launch.access));
        Ok(Arc::new(Running(agent)))
    }
}

#[derive(Default)]
struct Now {
    turn: u64,
    cancelled: bool,
    stubborn: bool,
    alone: bool,
    gone: bool,
    fast: bool,
    answers: HashMap<String, Option<String>>,
}

struct Fake {
    me: std::sync::Weak<Fake>,
    folder: PathBuf,
    events: Sender<Event>,
    taken: Mutex<Option<Receiver<Event>>>,
    now: Mutex<Now>,
    /// The last turn that ended.
    point: Mutex<Option<String>>,
}

struct Running(Arc<Fake>);

fn error(code: i64, message: &str) -> RpcError {
    RpcError {
        code,
        message: message.into(),
    }
}

impl Fake {
    fn weak(&self) -> Option<Arc<Fake>> {
        self.me.upgrade()
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn log(&self, line: &str) {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.folder.join("agent.log"));
        if let Ok(mut file) = file {
            let _ = file.write_all(format!("{}\n", line.replace('\n', " / ")).as_bytes());
        }
    }

    fn has(&self, name: &str) -> bool {
        self.folder.join(name).exists()
    }

    fn update(&self, session: &str, update: Update) {
        let _ = self.events.send(Event::Update {
            session_id: session.into(),
            update,
        });
    }

    fn say(&self, session: &str, text: String) {
        self.update(
            session,
            Update::AgentText {
                message_id: None,
                text,
            },
        );
    }

    /// Say that a tool of the agent's changed `path`.
    fn edited(&self, session: &str, path: &str) {
        self.update(
            session,
            Update::ToolCall(ToolCall {
                id: format!("edit-{path}"),
                title: format!("Edit {path}"),
                content: vec![dragent_acp::ToolContent::Diff {
                    path: path.into(),
                    old: None,
                    new: String::new(),
                }],
                ..ToolCall::default()
            }),
        );
    }

    fn over(&self) -> bool {
        let now = self.now();
        now.gone || (now.cancelled && !now.stubborn)
    }

    /// Wait until `done`; false when the turn is over first.
    fn wait_for(&self, mut done: impl FnMut() -> bool) -> bool {
        while !done() {
            if self.over() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// Run `script`; how the turn ended, or `None` when the agent went away.
    fn run(&self, session: &str, turn: u64, script: &str) -> Option<Result<StopReason, RpcError>> {
        for line in script.lines() {
            if self.now().gone {
                return None;
            }
            if self.over() {
                return Some(Ok(StopReason::Cancelled));
            }
            let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
            let mut numbers = rest.split(' ').filter_map(|n| n.parse::<u64>().ok());
            match word {
                "count" => {
                    let (to, wait) = (numbers.next().unwrap_or(1), numbers.next().unwrap_or(0));
                    for n in 1..=to {
                        if self.over() {
                            break;
                        }
                        self.say(session, format!("{n} "));
                        std::thread::sleep(Duration::from_millis(wait));
                    }
                }
                "tools" => {
                    for n in 1..=numbers.next().unwrap_or(1) {
                        let title = format!("{n} {}", "x".repeat(8 * 1024));
                        self.update(
                            session,
                            Update::ToolCall(ToolCall {
                                id: format!("{turn}-{n}"),
                                title,
                                ..ToolCall::default()
                            }),
                        );
                    }
                }
                "run" => {
                    self.update(
                        session,
                        Update::ToolCall(ToolCall {
                            id: format!("{turn}-run-{}", numbers.next().unwrap_or(1)),
                            title: rest.into(),
                            kind: "execute".into(),
                            ..ToolCall::default()
                        }),
                    );
                }
                // `{turn}`: a file of its own for each turn.
                "wait" => {
                    let file = rest.replace("{turn}", &turn.to_string());
                    self.wait_for(|| self.has(&file));
                }
                "ask" => {
                    let option = |id: &str| PermissionOption {
                        id: id.into(),
                        name: format!("{id}!"),
                        kind: id.into(),
                    };
                    let _ = self.events.send(Event::Permission(PermissionRequest {
                        request: json!(rest),
                        session_id: session.into(),
                        tool: ToolCall {
                            id: "asks".into(),
                            title: rest.into(),
                            ..ToolCall::default()
                        },
                        options: vec![option("allow_once"), option("reject_once")],
                        form: None,
                    }));
                    if self.wait_for(|| self.now().answers.contains_key(rest)) {
                        let answer = self
                            .now()
                            .answers
                            .remove(rest)
                            .flatten()
                            .unwrap_or("nothing".into());
                        self.say(session, format!("answered {answer}"));
                    }
                }
                "form" => {
                    let field = |id: &str, secret| dragent_acp::Field {
                        id: id.into(),
                        title: id.into(),
                        secret,
                        required: true,
                        ..Default::default()
                    };
                    let _ = self.events.send(Event::Permission(PermissionRequest {
                        request: json!(rest),
                        session_id: session.into(),
                        tool: ToolCall::default(),
                        options: Vec::new(),
                        form: Some(dragent_acp::Form {
                            fields: vec![field("name", false), field("key", true)],
                            ..Default::default()
                        }),
                    }));
                    self.wait_for(|| self.now().answers.contains_key(rest));
                }
                "locked" => self.update(session, Update::SignIns(vec![rest.into()])),
                "job" => {
                    let mut news = JobPatch {
                        id: Some(rest.into()),
                        kind: Some(JobKind::Command),
                        background: Some(true),
                        ..JobPatch::default()
                    };
                    self.update(session, Update::Job(news.clone()));
                    let agent = self.weak();
                    let session = session.to_string();
                    // It ends when its file appears, and the agent goes on.
                    std::thread::spawn(move || {
                        let Some(agent) = agent else { return };
                        let id = news.id.clone().unwrap_or_default();
                        while !agent.has(&id) && !agent.now().gone {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        if agent.now().gone {
                            return;
                        }
                        news.state = Some(JobState::Done);
                        agent.update(&session, Update::Job(news));
                        let _ = agent.events.send(Event::OwnTurnStarted { session_id: session.clone() });
                        agent.say(&session, "went on".into());
                        let _ = agent.events.send(Event::OwnTurnEnded {
                            session_id: session,
                            result: Ok(StopReason::EndTurn),
                        });
                    });
                }
                "write" => {
                    let (path, words) = rest.split_once(' ').unwrap_or((rest, ""));
                    let file = self.folder.join(path);
                    if let Some(parent) = file.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(file, words);
                    self.edited(session, path);
                }
                "delete" => {
                    let _ = std::fs::remove_file(self.folder.join(rest));
                    self.edited(session, rest);
                }
                "cool" => {
                    self.now().fast = false;
                    self.update(session, Update::Fast { can: true, on: false });
                }
                "cantfast" => {
                    self.now().fast = false;
                    self.update(session, Update::Fast { can: false, on: false });
                }
                "stubborn" => self.now().stubborn = true,
                "alone" => self.now().alone = true,
                "child" => {
                    let child = std::process::Command::new("sleep").arg("600").spawn();
                    if let Ok(child) = child {
                        let _ = std::fs::write(self.folder.join("child"), child.id().to_string());
                    }
                }
                "die" => {
                    self.now().gone = true;
                    let _ = self.events.send(Event::Exited);
                    return None;
                }
                // Not let in until this file is there.
                "enter" if !self.has(rest) => {
                    return Some(Err(error(-32000, "Authentication required")))
                }
                "enter" => self.say(session, "let in".into()),
                "fail" => return Some(Err(error(-4, rest))),
                _ => self.say(session, line.to_string()),
            }
        }
        match self.now().cancelled {
            true => Some(Ok(StopReason::Cancelled)),
            false => Some(Ok(StopReason::EndTurn)),
        }
    }
}

impl ChatDriver for Running {
    fn take_events(&self) -> Option<Receiver<Event>> {
        self.0.taken.lock().unwrap().take()
    }

    fn open(&self, _cwd: &Path, resume: Option<&str>) -> Result<Session, RpcError> {
        self.0.log(&format!("open {}", resume.unwrap_or("new")));
        let can_fast = !self.0.has("no-fast");
        self.0.update(
            resume.unwrap_or(""),
            Update::Fast { can: can_fast, on: can_fast && self.0.now().fast },
        );
        if self.0.has("ultra") {
            self.0.update(resume.unwrap_or(""), Update::Ultracode { can: true, on: false });
        }
        self.0.wait_for(|| !self.0.has("slow-start"));
        if self.0.has("no-start") || self.0.now().gone {
            return Err(error(-4, "not today"));
        }
        let pick = |current: &str, choices: &[&str], via: &str| Picker {
            current: current.into(),
            choices: choices
                .iter()
                .map(|id| Choice {
                    id: id.to_string(),
                    name: id.to_string(),
                    description: None,
                })
                .collect(),
            via: SetVia::ConfigOption(via.into()),
        };
        Ok(Session {
            id: if self.0.has("forget-session") {
                uuid::Uuid::new_v4().to_string()
            } else {
                resume.map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_string)
            },
            options: SessionOptions {
                model: Some(pick("small", &["small", "big"], "model")),
                mode: None,
                effort: None,
                switches: Vec::new(),
            },
        })
    }

    fn fork(&self, cwd: &Path, session: &str, at: Option<&str>) -> Result<Session, RpcError> {
        self.0.log(&format!("fork {session} {}", at.unwrap_or("all")));
        match self.0.has("no-fork") {
            true => Err(error(-4, "that is gone")),
            false => self.open(cwd, None),
        }
    }

    fn point(&self) -> Option<String> {
        self.0.point.lock().unwrap().clone().filter(|_| !self.0.has("no-point"))
    }

    fn replays_history(&self) -> bool {
        false
    }

    fn prompt(&self, _session: &str, _text: &str) -> Result<StopReason, RpcError> {
        Err(error(-4, "chats never wait for a turn"))
    }

    fn send(
        &self,
        session: &str,
        turn: u64,
        text: &str,
        files: &[PathBuf],
    ) -> Result<(), RpcError> {
        self.0.log(&format!("send {turn} {text}"));
        if !files.is_empty() {
            self.0.log(&format!("files {}", files.len()));
        }
        {
            let mut now = self.0.now();
            *now = Now {
                turn,
                ..Now::default()
            };
        }
        let (agent, session, text) = (self.0.clone(), session.to_string(), text.to_string());
        std::thread::spawn(move || {
            if let Some(result) = agent.run(&session, turn, &text) {
                agent.now().turn = 0;
                *agent.point.lock().unwrap() = Some(format!("end-{turn}"));
                let _ = agent.events.send(Event::TurnEnded {
                    session_id: session,
                    turn,
                    result,
                });
            }
        });
        Ok(())
    }

    fn steer(&self, _session: &str, turn: u64, text: &str) -> Result<(), RpcError> {
        let now = self.0.now();
        if now.alone || now.turn != turn {
            return Err(error(-4, "not now"));
        }
        drop(now);
        self.0.log(&format!("steer {turn} {text}"));
        Ok(())
    }

    fn cancel(&self, _session: &str) -> Result<(), RpcError> {
        self.0.log("cancel");
        self.0.now().cancelled = true;
        Ok(())
    }

    fn set_option(
        &self,
        _session: &str,
        via: &SetVia,
        value: &str,
    ) -> Result<Option<SessionOptions>, RpcError> {
        self.0.log(&format!("set {via:?} {value}"));
        Ok(None)
    }

    fn answer_permission(&self, request: &Value, option: Option<&str>) -> Result<(), RpcError> {
        let request = request.as_str().unwrap_or_default();
        self.0
            .log(&format!("answer {request} {}", option.unwrap_or("nothing")));
        self.0
            .now()
            .answers
            .insert(request.into(), option.map(str::to_string));
        Ok(())
    }

    fn answer_form(&self, request: &Value, answers: Option<&Answers>) -> Result<(), RpcError> {
        let request = request.as_str().unwrap_or_default();
        self.0.log(&format!("form {request} {answers:?}"));
        self.0.now().answers.insert(request.into(), None);
        Ok(())
    }

    fn sign_in(&self, _session: &str, service: &str) -> Result<String, RpcError> {
        Ok(format!("https://{service}.example/sign-in"))
    }

    fn stop_job(&self, _session: &str, job: &str) -> Result<(), RpcError> {
        self.0.log(&format!("stop job {job}"));
        std::fs::write(self.0.folder.join(job), "").map_err(|e| error(-4, &e.to_string()))
    }

    fn set_fast(&self, session: &str, on: bool) -> Result<(), RpcError> {
        self.0.log(&format!("fast {on}"));
        if self.0.has("no-fast") {
            return Err(error(-4, "This model can't work faster."));
        }
        self.0.now().fast = on;
        self.0.update(session, Update::Fast { can: true, on });
        Ok(())
    }

    fn set_ultracode(&self, session: &str, on: bool) -> Result<(), RpcError> {
        self.0.log(&format!("ultracode {on}"));
        self.0.update(session, Update::Ultracode { can: true, on });
        Ok(())
    }

    fn compact(&self, session: &str, turn: u64) -> Result<(), RpcError> {
        self.0.log(&format!("compact {turn}"));
        if self.0.has("no-compact") {
            return Err(error(-4, "can't make room"));
        }
        let (agent, session) = (self.0.clone(), session.to_string());
        std::thread::spawn(move || {
            agent.update(&session, Update::Compacted);
            *agent.point.lock().unwrap() = Some(format!("end-{turn}"));
            let _ = agent.events.send(Event::TurnEnded {
                session_id: session,
                turn,
                result: Ok(StopReason::EndTurn),
            });
        });
        Ok(())
    }

    fn shutdown(&self) {
        self.0.log("shutdown");
        self.0.now().gone = true;
        let _ = self.0.events.send(Event::Exited);
    }

    fn error_output(&self) -> Option<String> {
        self.0
            .now()
            .gone
            .then(|| "The scripted agent crashed.".into())
    }
}
