//! Dragent's clients for driving a coding agent as a chat.
//!
//! A chat needs the same things from every agent: the models it offers (and a
//! way to switch them), its reply as it is written, each tool call with its
//! status, when a turn ends and why, permission questions to answer, and a
//! real cancel. Three ways of getting them, behind one [`ChatDriver`]:
//!
//! - the Agent Client Protocol ([`Agent`]), which OpenCode, Gemini, Qwen,
//!   Cursor and Copilot speak in their ACP mode;
//! - Codex's own app-server protocol ([`Codex`]);
//! - Claude Code's streaming JSON mode ([`Claude`]).
//!
//! All three report in the same [`Event`] / [`Update`] vocabulary, so the chat
//! on top doesn't know which one it talks to. Requests block their caller
//! until the agent answers: call them off the UI thread.
//!
//! Claude and Codex also take [`ChatDriver::send`], which returns once the
//! message is delivered. Their access levels are the `mode` picker: `plan`,
//! `ask`, `accept_edits` and `full`.

mod access;
mod acp_chat;
pub mod agents;
mod ask;
mod attach;
mod cap;
mod claude;
mod codex;
mod jobs;
mod jsonrpc;
mod options;
mod pick_model;
mod plain_error;
mod rpc;
mod secrets;
mod suggest;
mod tool_apps;
mod update;

pub use agents::{chat_agent, is_chat_agent, program_for, sign_in_words};
pub use acp_chat::AcpChat;
pub use ask::{Answers, Field, FieldKind, FieldOption, Form};
pub use claude::Claude;
pub use codex::Codex;
pub use jobs::{JobKind, JobPatch, JobState, Member, Phase};
pub use options::{Choice, ModelEfforts, Picker, SessionOptions, SetVia};
pub use pick_model::pick_model;
pub use plain_error::{is_wrapped, plain_error, plain_words, ErrorKind, PlainError};
pub use rpc::{Agent, Event, PermissionOption, PermissionRequest, RpcError};
pub use secrets::SecretsClosed;
pub use suggest::no_suggestions;
pub use update::{AgentCommand, ContextPart, PlanEntry, ToolCall, ToolContent, ToolImage, ToolPatch, Update};

/// How a turn ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopReason {
    EndTurn,
    Cancelled,
    MaxTokens,
    MaxTurnRequests,
    Refusal,
    Other(String),
}

impl StopReason {
    pub fn parse(text: &str) -> Self {
        match text {
            "end_turn" => Self::EndTurn,
            "cancelled" => Self::Cancelled,
            "max_tokens" => Self::MaxTokens,
            "max_turn_requests" => Self::MaxTurnRequests,
            "refusal" => Self::Refusal,
            other => Self::Other(other.to_string()),
        }
    }
}

/// A started session: its id and what can be chosen in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub options: SessionOptions,
}

/// One agent driven as a chat.
pub trait ChatDriver: Send + Sync {
    /// The agent's own messages. Taken once, before [`ChatDriver::open`].
    fn take_events(&self) -> Option<std::sync::mpsc::Receiver<Event>>;
    /// Start talking: continue conversation `resume` when the agent can,
    /// otherwise start a new one in `cwd`.
    fn open(&self, cwd: &std::path::Path, resume: Option<&str>) -> Result<Session, RpcError>;
    /// Start talking in a copy of conversation `session`, which itself stays
    /// as it is: all of it, or up to and including `at`, a [`Self::point`].
    fn fork(&self, _cwd: &std::path::Path, _session: &str, _at: Option<&str>) -> Result<Session, RpcError> {
        Err(RpcError::other("This agent can't branch a conversation."))
    }
    /// Where the open conversation stands now, to [`Self::fork`] it there later.
    fn point(&self) -> Option<String> {
        None
    }
    /// Whether opening an earlier conversation replays it as events. When
    /// not, the chat shows its history from the agent's transcript.
    fn replays_history(&self) -> bool;
    /// Send a message and wait for the turn to end.
    fn prompt(&self, session_id: &str, text: &str) -> Result<StopReason, RpcError>;
    /// Start turn `turn` with a message and return at once; its end arrives as
    /// [`Event::TurnEnded`] with the same number. One turn runs at a time.
    fn send(&self, _session_id: &str, _turn: u64, _text: &str, _files: &[std::path::PathBuf]) -> Result<(), RpcError> {
        Err(RpcError::other("This agent can't take a message without waiting yet."))
    }
    /// Add a message to the running turn `turn`, when the agent can.
    fn steer(&self, _session_id: &str, _turn: u64, _text: &str) -> Result<(), RpcError> {
        Err(RpcError::other("This agent can't be steered while it works."))
    }
    /// Stop the running turn (without waiting).
    fn cancel(&self, session_id: &str) -> Result<(), RpcError>;
    /// Choose `value` in the picker set `via`; the new options when they changed.
    fn set_option(&self, session_id: &str, via: &SetVia, value: &str) -> Result<Option<SessionOptions>, RpcError>;
    /// Answer a permission request with one of its options (`None`: the turn
    /// is being stopped).
    fn answer_permission(&self, request: &serde_json::Value, option_id: Option<&str>) -> Result<(), RpcError>;
    /// Answer a request that came with a [`Form`] (`None`: the person chose
    /// not to).
    fn answer_form(&self, _request: &serde_json::Value, _answers: Option<&Answers>) -> Result<(), RpcError> {
        Err(RpcError::other("This agent doesn't take answers."))
    }
    /// Begin signing in to an outside service named in
    /// [`Update::SignIns`]; the page to open for it. Waits for the agent.
    fn sign_in(&self, _session_id: &str, _service: &str) -> Result<String, RpcError> {
        Err(RpcError::other("This agent can't sign in from here."))
    }
    /// Stop one job (a subagent, a background command) by its id.
    fn stop_job(&self, _session_id: &str, _job: &str) -> Result<(), RpcError> {
        Err(RpcError::other("This agent can't stop one piece of work."))
    }
    /// Sum up the older part of the conversation to make room, as a turn of
    /// its own: its end arrives like that of [`Self::send`].
    fn compact(&self, _session_id: &str, _turn: u64) -> Result<(), RpcError> {
        Err(RpcError::other("This agent can't make room when asked."))
    }
    /// Work faster, for more of the plan's usage, or as usual again.
    fn set_fast(&self, _session_id: &str, _fast: bool) -> Result<(), RpcError> {
        Err(RpcError::other("This agent has no fast mode."))
    }
    /// Split big work among many helpers at once, for much more of the
    /// plan's usage, or work as usual again.
    fn set_ultracode(&self, _session_id: &str, _on: bool) -> Result<(), RpcError> {
        Err(RpcError::other("This agent has no Ultracode."))
    }
    /// Every model's effort levels, once the session is open. Empty when the
    /// agent only tells them of the model in use, in its options.
    fn efforts(&self) -> Vec<ModelEfforts> {
        Vec::new()
    }
    /// The model it uses when none is chosen, for an agent whose model list
    /// only calls that one "default".
    fn usual_model(&self) -> Option<String> {
        None
    }
    fn shutdown(&self);
    /// What the agent last wrote to its error output (why it stopped).
    fn error_output(&self) -> Option<String>;
}

/// A tools server (MCP over stdio) an agent is given for its chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolsServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    /// What to say of it, besides what its tools say of themselves: goes
    /// with the first message of a new conversation.
    pub about: Option<String>,
}

impl ToolsServer {
    fn to_acp(&self) -> serde_json::Value {
        let env: Vec<_> = self.env.iter().map(|(name, value)| serde_json::json!({"name": name, "value": value})).collect();
        serde_json::json!({"name": self.name, "command": self.command, "args": self.args, "env": env})
    }
}

/// How Dragent talks to an agent in a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverKind {
    Acp,
    Codex,
    Claude,
}

/// The driver for `provider`, the program it runs and that program's
/// arguments for the chat (Claude's depend on the conversation, see
/// [`Claude::spawn`]).
pub fn driver_for(provider: &str) -> Option<(DriverKind, &'static str, &'static [&'static str])> {
    chat_agent(provider).map(|agent| (agent.kind, agent.program, agent.args))
}

/// `env` with the agent's own variables added after the caller's.
fn with_agent_env(provider: &str, env: &[(String, String)]) -> Vec<(String, String)> {
    let mut all = env.to_vec();
    if let Some(agent) = chat_agent(provider) {
        all.extend(agent.env.iter().map(|(key, value)| (key.to_string(), value.to_string())));
    }
    all
}

/// The command that starts `provider` in its ACP mode, for the agents that
/// speak it themselves.
pub fn launch(provider: &str) -> Option<(&'static str, &'static [&'static str])> {
    driver_for(provider).filter(|(kind, _, _)| *kind == DriverKind::Acp).map(|(_, program, args)| (program, args))
}

/// Start the right driver for `provider`: `program` is the resolved binary,
/// `args` go before the driver's own, `env` is added to the process's.
pub fn start(
    provider: &str,
    program: &std::path::Path,
    args: &[String],
    cwd: &std::path::Path,
    env: &[(String, String)],
) -> std::io::Result<std::sync::Arc<dyn ChatDriver>> {
    let Some((kind, _, own)) = driver_for(provider) else {
        return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, format!("{provider} can't be shown as a chat")));
    };
    let mut all: Vec<String> = args.to_vec();
    all.extend(own.iter().map(|a| a.to_string()));
    let env = with_agent_env(provider, env);
    Ok(match kind {
        DriverKind::Acp => std::sync::Arc::new(Agent::spawn(program, &all, cwd, &env)?),
        DriverKind::Codex => std::sync::Arc::new(Codex::spawn(program, &all, cwd, &env)?),
        DriverKind::Claude => std::sync::Arc::new(Claude::spawn(program, &all, &env)),
    })
}

/// [`start`] for an agent chat of its own: every driver takes
/// [`ChatDriver::send`] and the same access levels. `tools` go to the agents
/// that take them over the protocol; the others have them in `args`.
pub fn start_chat(
    provider: &str,
    program: &std::path::Path,
    args: &[String],
    cwd: &std::path::Path,
    env: &[(String, String)],
    tools: Vec<ToolsServer>,
) -> std::io::Result<std::sync::Arc<dyn ChatDriver>> {
    match driver_for(provider) {
        Some((DriverKind::Acp, _, own)) => {
            let all: Vec<String> = args.iter().cloned().chain(own.iter().map(|a| a.to_string())).collect();
            let env = with_agent_env(provider, env);
            let asking = chat_agent(provider).and_then(|agent| agent.asking_mode);
            Ok(std::sync::Arc::new(AcpChat::spawn(program, &all, cwd, &env)?.asking_in(asking).with_tools(tools)))
        }
        _ => start(provider, program, args, cwd, env),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_acp_chat;
#[cfg(test)]
mod tests_commands;
#[cfg(test)]
mod tests_drivers;
#[cfg(test)]
mod tests_tools;
#[cfg(test)]
mod tests_fast;
#[cfg(test)]
mod tests_fork;
#[cfg(test)]
mod tests_live;
#[cfg(test)]
mod tests_turns;
#[cfg(test)]
mod tests_work;
