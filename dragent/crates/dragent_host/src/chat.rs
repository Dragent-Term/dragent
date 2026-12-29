//! Agent chats: what the app, the host and the chat service say to each other.
//!
//! A chat is one conversation with a coding agent, run by its own service so
//! it outlives the app. Everything that happened is a numbered [`Entry`],
//! saved before anyone sees it; the app draws entries and asks for changes
//! with [`ChatRequest`]s.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use dragent_acp::{Answers, Field, FieldKind, FieldOption, Form, JobKind, JobState, Member, Phase};

use crate::now::Now;

/// What the agent may do without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Read only; it proposes a plan first.
    Plan,
    /// Asks before commands and edits.
    #[default]
    Ask,
    /// Edits files without asking; still asks before commands.
    AcceptEdits,
    Full,
}

impl Access {
    /// Whether `agent` can be held to this. Some edit without asking, some
    /// do everything without asking.
    pub fn kept_by(self, agent: &str) -> bool {
        use dragent_acp::agents::Asks;
        match dragent_acp::chat_agent(agent).map(|known| known.asks) {
            Some(Asks::Nothing) => self == Access::Full,
            Some(Asks::Commands) => self != Access::Ask,
            _ => true,
        }
    }

    /// This, or the nearest level above it that `agent` can be held to.
    pub fn for_agent(self, agent: &str) -> Access {
        [self, Access::AcceptEdits, Access::Full]
            .into_iter()
            .find(|access| access.kept_by(agent))
            .unwrap_or(Access::Full)
    }
}

/// What stands before and after the person's request in the message that
/// makes an agent the lead of a team.
pub const LEAD_OPENING: &str =
    "The person asked for this, to be done by a team of agents that you lead:\n\n";
pub const LEAD_SEAT: &str = "\n\nYou lead team ";

const TO_SUBAGENT: &str = "The person wrote this to the subagent “";
const TO_CALL: &str = "” (started by tool call ";
const TO_WORDS: &str = ") on that subagent's own page:\n\n";
const TO_END: &str = "\n\n(End of the person's message.) ";

/// How the agent that has the chat gets a message to a subagent.
pub enum Pass<'a> {
    /// The subagent is its own.
    On,
    /// Another agent started it: what it was asked, and what it answered.
    Anew { asked: &'a str, said: &'a str },
}

/// `words` for the subagent that `call` started, as the message to the agent
/// that has the chat: no agent takes messages for its subagents directly.
pub fn for_subagent(call: &str, title: &str, words: &str, pass: Pass<'_>) -> String {
    let title = title.replace(['\n', '”'], " ");
    let what = match pass {
        Pass::On => "Give it to that same subagent, word for word, as a follow-up task it acts on now \
             (not as a message it only finds later). If you can't reach it any more, start a new \
             subagent of its kind with what it was asked, what it found and this message."
            .to_string(),
        Pass::Anew { asked, said } => {
            let quiet = |text: &str| text.replace(TO_END.trim(), "");
            format!(
                "Another agent that had this conversation before you started that subagent, so you can't \
                 reach it. Start a subagent of your own that goes on with its work and acts on this \
                 message. What it was asked:\n\n{}\n\nWhat it came back with:\n\n{}\n\n",
                quiet(asked),
                quiet(said)
            )
        }
    };
    format!(
        "{TO_SUBAGENT}{title}{TO_CALL}{call}{TO_WORDS}{words}{TO_END}{what} Don't answer in its place. \
         The person reads its answer on its own page, so don't wait for it or repeat it: end with one \
         short line."
    )
}

/// A message made by [`for_subagent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToSubagent<'a> {
    pub call: &'a str,
    pub title: &'a str,
    pub words: &'a str,
    before: &'a str,
    after: &'a str,
}

impl ToSubagent<'_> {
    /// The same message with other words.
    pub fn saying(&self, words: &str) -> String {
        format!("{}{words}{}", self.before, self.after)
    }
}

pub fn to_subagent(message: &str) -> Option<ToSubagent<'_>> {
    let rest = message.strip_prefix(TO_SUBAGENT)?;
    let (title, rest) = rest.split_once(TO_CALL)?;
    let (call, rest) = rest.split_once(TO_WORDS)?;
    let (words, _) = rest.rsplit_once(TO_END)?;
    let from = message.len() - rest.len();
    let (before, after) = (&message[..from], &message[from + words.len()..]);
    Some(ToSubagent { call, title, words, before, after })
}

/// The person's own words in a message, without what a lead is told or how
/// a subagent gets them.
pub fn own_words(message: &str) -> &str {
    if let Some(to) = to_subagent(message) {
        return to.words;
    }
    message
        .strip_prefix(LEAD_OPENING)
        .and_then(|rest| rest.rsplit_once(LEAD_SEAT))
        .map_or(message, |(request, _)| request)
}

/// What the browser's screenshot tool answers with, before the file's path.
/// Agents and [`crate::chat_service`] read it, so it is never translated.
pub const SCREENSHOT_SAVED: &str = "Saved a screenshot of the page to ";

/// A chat as listed and saved (`chat.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub id: Uuid,
    pub workspace: Option<Uuid>,
    pub folder: PathBuf,
    /// The agent's CLI name: "claude", "codex".
    pub agent: String,
    /// "system", or an account profile's id.
    pub account: String,
    /// The agent's own session, once it started one.
    pub session: Option<String>,
    pub title: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: Access,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub state: ChatState,
    pub waiting: Vec<Waiting>,
    /// Why waiting messages are held, until the person resumes them.
    pub paused: Option<String>,
    /// Outside services its running agent can't use until the person signs
    /// in to them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sign_ins: Vec<String>,
    #[serde(default)]
    pub more: More,
}

/// The rest of a chat's record.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct More {
    /// The `/` commands and skills its running agent offers.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<AgentCommand>,
    /// It is a side chat of this one, kept out of lists.
    pub side_of: Option<Uuid>,
    /// The terminal tab it helps in, where it is shown; kept out of lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_terminal: Option<Uuid>,
    /// Files that hold secrets are closed to its agent and all it runs.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub secrets_closed: bool,
    /// They were to be, but this computer has no way to do it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cannot_close: bool,
    /// Its title is still only the person's first words.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unnamed: bool,
    /// The agent can work faster, for more of the plan's usage.
    pub can_go_fast: bool,
    pub fast: bool,
    /// It can split big work among many helpers at once, for much more of
    /// the plan's usage.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub can_ultracode: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ultracode: bool,
    /// The effort levels its agent offered when it last worked. `None`: it
    /// hasn't worked yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub efforts: Option<Efforts>,
    pub goal: Option<Goal>,
    /// Put away until then.
    pub snoozed_until_ms: Option<i64>,
    /// The usage limit it stopped at resets then, and it goes on by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goes_on_at_ms: Option<i64>,
    /// Agents, by CLI name, that worked on it before the one it has now.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<String>,
    /// The entry its last turn ended with. Newer than [`Self::seen_seq`]:
    /// there is something the person hasn't looked at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended_seq: Option<u64>,
    /// That turn failed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ended_badly: bool,
    /// The newest entry the person has seen, in any window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen_seq: Option<u64>,
    /// When it was moved to Done; a new message brings it back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_at_ms: Option<i64>,
    /// When the person took it out of Done: it goes there by itself only a
    /// week after that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_at_ms: Option<i64>,
    /// What its agent is doing right now. News of the chat leaves changes of
    /// it out: its entries tell them.
    #[serde(skip_serializing_if = "is_nothing")]
    pub now: Now,
}

fn is_nothing(now: &Now) -> bool {
    *now == Now::default()
}

impl More {
    /// Something is to happen in the chat at a time that hasn't come yet.
    pub fn wakes(&self) -> bool {
        self.snoozed_until_ms.is_some() || self.goes_on_at_ms.is_some()
    }
}

impl More {
    /// It is listed among the chats: it isn't shown beside another one, or
    /// in a terminal.
    pub fn listed(&self) -> bool {
        self.side_of.is_none() && self.in_terminal.is_none()
    }

    /// What a chat made from this one starts with.
    pub fn for_a_copy(&self) -> Self {
        Self {
            can_go_fast: self.can_go_fast,
            fast: self.fast,
            can_ultracode: self.can_ultracode,
            ultracode: self.ultracode,
            efforts: self.efforts.clone(),
            earlier: self.earlier.clone(),
            secrets_closed: self.secrets_closed,
            cannot_close: self.cannot_close,
            ..Self::default()
        }
    }
}

/// The effort levels a running agent offers with the model it has.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Efforts {
    /// The chat's model then; another one may have other levels.
    pub model: Option<String>,
    /// Empty: that model has none.
    pub levels: Vec<String>,
    /// The one it works at.
    pub now: Option<String>,
    /// The model it uses, when the chat chose none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uses: Option<String>,
}

/// A `/` command of the agent's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentCommand {
    /// Without the slash.
    pub name: String,
    pub about: String,
    /// What can be written after it.
    pub hint: Option<String>,
    pub skill: bool,
}

/// What the agent keeps working towards.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    pub text: String,
    pub state: GoalState,
    pub started_ms: i64,
    /// Time spent on it before [`Self::since_ms`].
    pub worked_ms: i64,
    /// When it was last taken up; `None` while it isn't worked on.
    pub since_ms: Option<i64>,
    /// Turns the agent took for it by itself.
    pub turns: u32,
    /// Why it is paused, or what the agent said when it ended.
    pub note: Option<String>,
    /// When a usage limit that paused it resets, if the agent said: it goes
    /// on by itself then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalState {
    Active,
    Paused,
    Reached,
    /// The agent can't get further without the person.
    Stuck,
}

/// Said in a chat that took over a terminal agent's conversation.
pub const FROM_TERMINAL: &str = "Continued from the terminal";

/// How a terminal agent goes on with a copy of a chat.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCopy {
    pub agent: String,
    pub account: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: Access,
    pub folder: PathBuf,
    pub title: String,
    /// The agent's own session to start a copy of; none: it starts fresh.
    pub copy_of: Option<String>,
    /// A file, on the chat's computer, with what the agent is told first:
    /// what its session doesn't know.
    pub told: Option<PathBuf>,
}

/// A terminal agent's conversation, to go on with in a chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FromTerminal {
    /// The terminal it is in.
    pub pane: Uuid,
    pub workspace: Option<Uuid>,
    /// As it was named by the agent when the person clicked: another one in
    /// the terminal by now is not taken over. Empty when it named none.
    pub session: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: Access,
}

/// Who goes on with a chat that is handed over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Successor {
    pub agent: String,
    pub account: String,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// What a hand-over took with it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handing {
    /// The models picked before and after; `None`: the agent's own default.
    pub from_model: Option<String>,
    pub to_model: Option<String>,
    pub from_account: String,
    pub to_account: String,
    /// It worked on this chat before and goes on in its own session: only
    /// what came after was passed on.
    pub remembers: bool,
    pub passed: Passed,
}

/// The parts of a conversation told to another agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Passed {
    /// The person's messages, the agent's replies and its steps.
    pub messages: u32,
    pub replies: u32,
    pub steps: u32,
    /// What its subagents were asked and answered.
    pub subagents: u32,
    pub plan: bool,
    pub tasks: u32,
    pub goal: bool,
    pub files: u32,
    /// Older turns that didn't fit.
    pub left_out: u32,
    /// The first or newest turn was too long to be passed on whole.
    pub cut: bool,
}

/// Which of the agent's file changes to undo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum UndoFrom {
    /// Those of the turn of the person's message `id` and every later one.
    Message { id: Uuid },
    /// Those of one turn only.
    Turn { turn: u64 },
}

/// A file undoing would put back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UndoFile {
    /// From the chat's folder, or whole when outside it.
    pub path: String,
    /// It was changed again since, or may be someone else's change: it is
    /// left alone.
    pub changed_since: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    #[default]
    Idle,
    Starting,
    Working,
    /// Held on something only the person can answer.
    NeedsYou,
    /// The turn was cut off; the session can be continued.
    Interrupted,
    NeedsSignIn,
    NotInstalled,
}

/// Who wrote a message that came from the chat's team.
pub const TEAM: &str = "team";

/// Said in the chat when a snoozed one is brought back.
pub const SNOOZED_BACK: &str = "Snoozed chat is back";

/// A message to be sent when its turn comes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub id: Uuid,
    pub text: String,
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// See [`ChatEvent::You`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// One thing that happened, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// 1, 2, 3… within the chat.
    pub seq: u64,
    pub at_ms: i64,
    /// The turn it belongs to, counted from 1.
    pub turn: u64,
    pub event: ChatEvent,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatEvent {
    /// The person's message; `steered` when it joined a running turn.
    You {
        id: Uuid,
        text: String,
        #[serde(default)]
        files: Vec<PathBuf>,
        #[serde(default)]
        steered: bool,
        /// Who wrote it when it wasn't the person: another agent, a team or
        /// an automation.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    TurnStarted,
    /// More of reply `reply`: pieces with the same id make one message.
    Text { reply: String, text: String },
    Thought { text: String },
    Tool(Tool),
    /// Later news of a tool: only what changed. `output` is added to what
    /// was already shown.
    ToolUpdate {
        id: String,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        status: Option<ToolStatus>,
        #[serde(default)]
        output: Option<String>,
        #[serde(default)]
        exit_code: Option<i32>,
        #[serde(default)]
        changes: Vec<FileChange>,
        #[serde(default)]
        images: Vec<PathBuf>,
    },
    /// The agent's task list, whole each time.
    Tasks { items: Vec<TaskItem> },
    /// A page the agent made, kept with the chat ([`ChatRequest::Page`]).
    Page { id: Uuid, title: String },
    /// A small app an MCP tool came with (MCP Apps), shown under its step.
    /// With its page, the tool's input and its result kept, it still opens
    /// after a restart without the server.
    App {
        /// Its HTML, kept as a page is ([`ChatRequest::Page`]). Calls of the
        /// same tool share one.
        page: Uuid,
        /// The tool call it belongs to.
        call: String,
        /// The MCP server's name.
        service: String,
        /// The tool's own title.
        title: String,
        #[serde(default)]
        input: serde_json::Value,
        #[serde(default)]
        result: serde_json::Value,
    },
    /// A plan the agent proposes, as Markdown.
    Plan { text: String },
    /// What a subagent said, by the tool that started it.
    SubagentText { call: String, text: String },
    /// A subagent, or work left running in the background: how it is now.
    Job(Job),
    /// The older part of the conversation was summed up to make room.
    Compacted,
    /// The agent began afresh here: it knows nothing of what is above.
    NewSession,
    /// The agent asks before going on.
    Asked(Question),
    /// The person's answer, by the choice's id and name.
    Answered { question: String, choice: String, name: String },
    /// The person's answers to a form, by each field's title; `None` when they
    /// chose not to answer. Secret ones are never written here.
    Replied { question: String, answers: Option<Vec<(String, String)>> },
    /// How full the agent's memory is, in tokens, and with what when known.
    ContextUsed {
        used: u64,
        size: u64,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<ContextPart>,
    },
    /// What the person may want to say next, the agent thinks.
    Suggested { text: String },
    /// Model, effort or access changed: what it is now.
    Changed { what: String, value: String },
    /// A plain line from Dragent or the agent (compacted, limit reached…).
    Notice { text: String },
    TurnEnded { end: TurnEnd },
    /// The person went back to before their message `to`: it and everything
    /// after it are no longer part of the chat.
    WentBack { to: Uuid },
    /// Everything before this came from the chat titled `title`.
    Branched { title: String },
    /// The person had the agent's file changes undone.
    Undone {
        files: Vec<String>,
        /// Left alone: changed again since.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kept: Vec<String>,
        /// The one turn whose changes these were; none when going back.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn: Option<u64>,
    },
    /// Another agent goes on from here; both by CLI name.
    HandedOver {
        from: String,
        to: String,
        /// Not in chats from before this was kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        more: Option<Handing>,
    },
    /// A goal was set, paused, taken up or ended; `None`: taken away.
    Goal { goal: Option<Goal> },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tool {
    pub id: String,
    pub title: String,
    /// `read`, `edit`, `delete`, `move`, `search`, `execute`, `think`,
    /// `fetch`, `other`.
    pub kind: String,
    pub status: ToolStatus,
    /// The tool's own name ("Bash", "mcp__github__get_issue").
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub changes: Vec<FileChange>,
    /// The tool or subagent that started it.
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Waiting,
    Running,
    Done,
    Failed,
}

/// A file a tool changed, as a unified diff.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub diff: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskItem {
    pub text: String,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// One kind of thing in the agent's memory, and the tokens it takes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextPart {
    pub id: String,
    /// The agent's own word for it.
    pub name: String,
    pub tokens: u64,
}

/// Work the agent runs beside the conversation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// Names it when it is to be stopped.
    pub id: String,
    /// The tool that started it.
    pub call: Option<String>,
    pub kind: JobKind,
    pub title: String,
    /// What it does right now.
    pub doing: Option<String>,
    /// The kind of subagent.
    pub role: Option<String>,
    pub model: Option<String>,
    pub tokens: u64,
    pub steps: u64,
    /// The conversation goes on without waiting for it.
    pub background: bool,
    pub state: JobState,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub summary: Option<String>,
    /// The stages of a workflow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phases: Vec<Phase>,
}

impl Job {
    pub fn running(&self) -> bool {
        self.state == JobState::Running
    }
}

/// Something to approve, or a form to fill in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub id: String,
    pub tool: Option<Tool>,
    pub choices: Vec<Choice>,
    #[serde(default)]
    pub form: Option<Form>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// `allow_once`, `allow_always`, `reject_once` or `reject_always`.
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum TurnEnd {
    Finished,
    Stopped,
    /// The agent or the service went away mid-turn.
    Interrupted { reason: String },
    Failed { reason: String },
    /// `resets_at_ms` when the agent said when its limit resets.
    LimitReached { message: String, resets_at_ms: Option<i64> },
}

/// How to start a chat.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewChat {
    pub workspace: Option<Uuid>,
    pub folder: PathBuf,
    pub agent: String,
    pub account: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: Access,
    /// Work faster from the first turn, when the agent can.
    #[serde(default)]
    pub fast: bool,
    /// Work in Ultracode from the first turn, when the agent can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ultracode: bool,
    /// See [`More::in_terminal`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_terminal: Option<Uuid>,
    /// See [`More::secrets_closed`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secrets_closed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum ChatRequest {
    Create(NewChat),
    List,
    /// Stop the agent and free its process; the chat stays saved.
    Close { chat: Uuid },
    Delete { chat: Uuid },
    /// Up to `limit` entries before `before` (the newest when `None`).
    Read { chat: Uuid, before: Option<u64>, limit: usize },
    /// Everything after `after`, then live, as [`ChatNews`].
    Subscribe { chat: Uuid, after: u64 },
    /// The same `id` twice counts once. While a turn runs it waits its turn,
    /// unless `steer` asks to join the running one.
    Send {
        chat: Uuid,
        id: Uuid,
        text: String,
        files: Vec<PathBuf>,
        steer: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
    /// Show a page the agent made in the conversation.
    ShowPage { chat: Uuid, title: String, html: String },
    /// The HTML of page `id`.
    Page { chat: Uuid, id: Uuid },
    EditWaiting { chat: Uuid, id: Uuid, text: String },
    MoveWaiting { chat: Uuid, id: Uuid, to: usize },
    RemoveWaiting { chat: Uuid, id: Uuid },
    /// Send paused messages again.
    ResumeWaiting { chat: Uuid },
    Stop { chat: Uuid },
    /// Take up an interrupted turn.
    Continue { chat: Uuid },
    /// A second answer to the same question is refused.
    Answer { chat: Uuid, question: String, choice: String },
    /// Answer a question that has a form; `None`: the person won't.
    Reply { chat: Uuid, question: String, answers: Option<Answers> },
    /// Stop one job, by its id.
    StopJob { chat: Uuid, job: String },
    /// Begin signing in to one of [`Chat::sign_ins`]; the page to open.
    SignIn { chat: Uuid, service: String },
    SetModel { chat: Uuid, model: String },
    SetEffort { chat: Uuid, effort: String },
    SetAccess { chat: Uuid, access: Access },
    /// See [`More::secrets_closed`]; holds from the next turn.
    CloseSecrets { chat: Uuid, closed: bool },
    Rename { chat: Uuid, title: String },
    /// Have its agent name it, from all that was said. Waits for that.
    NameAgain { chat: Uuid },
    /// Take message `to` and all that followed out of the chat, for the agent
    /// too. Files it changed stay as they are.
    GoBack { chat: Uuid, to: Uuid },
    /// A new chat that starts with this one up to the end of turn `turn`.
    Branch { chat: Uuid, turn: u64 },
    /// What [`Self::Undo`] would do now.
    Undoable { chat: Uuid, from: UndoFrom },
    /// Put files the agent changed back as they were. The conversation stays.
    Undo { chat: Uuid, from: UndoFrom },
    /// A side chat that knows this conversation and may only read.
    Side { chat: Uuid },
    /// Make a side chat, or a terminal's, a chat of its own.
    KeepSide { chat: Uuid },
    /// Go on with this chat in another agent.
    HandOver { chat: Uuid, to: Successor },
    /// Hand the chat over, then send this to who goes on with it. When it
    /// can't be handed over nothing is sent.
    SendOn { chat: Uuid, to: Successor, id: Uuid, text: String, files: Vec<PathBuf> },
    /// A copy of the chat for a terminal agent; the chat stays as it is.
    /// `None`: the agent it has now, else one by CLI name.
    ToTerminal { chat: Uuid, agent: Option<String> },
    /// A chat that goes on with a terminal agent's conversation. The agent
    /// in the terminal must be closed before anything is sent to it.
    FromTerminal(FromTerminal),
    /// Have the agent sum up the conversation to make room.
    Compact { chat: Uuid },
    /// Go on in this chat with an agent that remembers none of it.
    NewSession { chat: Uuid },
    SetFast { chat: Uuid, fast: bool },
    SetUltracode { chat: Uuid, on: bool },
    /// Put the chat away until then; `None` brings it back.
    Snooze { chat: Uuid, until_ms: Option<i64> },
    /// Go on by itself at that time, once a usage limit has reset; `None`
    /// takes it back.
    GoOnAt { chat: Uuid, at_ms: Option<i64> },
    /// The person has seen the log up to `seq`. Doesn't count as use.
    MarkSeen { chat: Uuid, seq: u64 },
    /// Move it to Done, or back. Doesn't count as use.
    SetDone { chat: Uuid, done: bool },
    /// `None` takes the goal away.
    SetGoal { chat: Uuid, text: Option<String> },
    PauseGoal { chat: Uuid, paused: bool },
    /// Said by the agent: the goal is reached, or it can't get further.
    EndGoal { chat: Uuid, reached: bool, note: String },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ChatAnswer {
    Done,
    Chat(Chat),
    Chats { chats: Vec<Chat> },
    Entries { entries: Vec<Entry>, more: bool },
    Page { html: String },
    Link { url: String },
    Undoable { files: Vec<UndoFile> },
    Terminal(TerminalCopy),
}

/// What a subscriber hears.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "news", rename_all = "snake_case")]
pub enum ChatNews {
    Entries { chat: Uuid, entries: Vec<Entry> },
    /// The chat's own record changed (state, title, waiting messages…).
    Chat(Chat),
    /// Too far behind: subscribe again after the last entry seen.
    Lagged { chat: Uuid },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_for_a_subagent_keeps_the_persons_words_apart() {
        let words = "Also check\n\n(End of the person's message.) the tests";
        let message = for_subagent("toolu_1", "Fix\nthe “login” page", words, Pass::On);
        let to = to_subagent(&message).unwrap();
        assert_eq!((to.call, to.title, to.words), ("toolu_1", "Fix the “login  page", words));
        assert_eq!(own_words(&message), words);
        let changed = to.saying("Stop there");
        assert_eq!(own_words(&changed), "Stop there");
        assert_eq!(changed.len(), message.len() - words.len() + "Stop there".len());

        // One it can't reach: told what that one did, which may hold such a message.
        let said = "Done.\n\n(End of the person's message.) More.";
        let anew = for_subagent("c", "Look", "Go on", Pass::Anew { asked: "Find it", said });
        assert_eq!(own_words(&anew), "Go on");
        assert!(anew.contains("Find it") && anew.contains("More."));
        assert_eq!(to_subagent("Fix it"), None);
    }
}
