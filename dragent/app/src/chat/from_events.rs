//! A saved agent chat as rows the chat layout draws. [`Conversation`] takes
//! entries as they arrive and changes only the rows each one touches.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use dragent_host::chat::{
    own_words, to_subagent, ChatEvent, Entry as Event, FileChange, Goal, GoalState, Handing, Job, Question, Successor,
    TaskItem, Tool, ToolStatus, TurnEnd,
};
use uuid::Uuid;

use super::layout::{first_line, layout_of, Entry, Line, Options, Step, StepKind, YouNote};
use super::pages::{app_host::AppParts, Shown};
use super::link_cards::pull::{opened_pulls, StepInfo};
use super::step_detail::{Body, Detail, Diff, Output, Shape};
use super::steps::{command_of, device_words, input_text, mcp_name, searches, step_from_tool};
use super::subagents::Subagents;
use super::went_wrong;

mod asks;

use asks::{name_once, subject};

pub type Row = Entry<ChatCard>;

/// What stands on its own in an agent chat.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatCard {
    /// Something to approve.
    Ask(Arc<Ask>),
    /// What you chose, in one line.
    Answered {
        choice: String,
        subject: String,
        allowed: bool,
    },
    /// What you filled in: each question's title and your answer.
    Replied(Vec<(String, String)>),
    /// A plan the agent made, and what you said to it.
    Plan(Arc<Plan>),
    /// The turn ended before you answered.
    Unanswered {
        subject: String,
    },
    Note(String),
    /// Words across the conversation: where it branched off, or was summed up.
    Divider(String),
    Tasks(Vec<TaskItem>),
    /// A pull request the turn opened.
    Pull(super::link_cards::pull::PullRef),
    /// A live page the agent made, or an app an MCP tool came with.
    Page(Shown),
    /// The turn didn't finish.
    Stopped {
        title: String,
        detail: String,
        can_continue: bool,
    },
    Limit {
        message: String,
        resets_at_ms: Option<i64>,
        /// Still the newest thing to go on from.
        open: bool,
    },
    /// A worker of the team this chat leads.
    Worker(Arc<super::workers::Worker>),
    /// That team is over: how it ended, and the way to its board.
    TeamOver(super::workers::Over),
    /// Another agent goes on from here.
    HandedOver {
        /// Names the row, to open it by.
        key: String,
        /// Its name as the person knows it.
        agent: String,
        /// Its CLI name, for its icon.
        cli: String,
        /// The CLI name of the agent before.
        from: String,
        more: Option<Handing>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub text: String,
    /// Your answer, and whether it lets the agent go ahead.
    pub said: Option<(String, bool)>,
    /// It can still be carried out from here.
    pub open: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub question: Question,
    /// "Codex wants to run a command".
    pub title: String,
    pub command: Option<String>,
    pub diffs: Vec<(String, Arc<Diff>)>,
    /// Why, when the agent said.
    pub reason: Option<String>,
    /// The plan to approve.
    pub plan: Option<String>,
}

/// A message of yours that isn't in the chat's log yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: Uuid,
    pub text: String,
    pub files: Vec<PathBuf>,
    pub note: YouNote,
    pub at_ms: i64,
}

/// Later news of a tool.
struct Update {
    at_ms: i64,
    title: Option<String>,
    status: Option<ToolStatus>,
    output: Option<String>,
    exit_code: Option<i32>,
    changes: Vec<FileChange>,
}

struct ToolState {
    tool: Tool,
    turn: u64,
    started_ms: i64,
    ended_ms: Option<i64>,
    output: Output,
    exit_code: Option<i32>,
    command: String,
    diffs: Vec<(String, Arc<Diff>)>,
    /// The turn ended: nothing here is running any more.
    over: bool,
    /// Never allowed to run: the line about the question stands for it.
    refused: bool,
    /// Its rows, and those of a subagent's tools.
    steps: Vec<Step>,
    children: Vec<String>,
    parent: Option<String>,
}

impl ToolState {
    fn running(&self) -> bool {
        !self.over && matches!(self.tool.status, ToolStatus::Running | ToolStatus::Waiting)
    }

    fn change(&mut self, changes: &[FileChange]) {
        for change in changes {
            let diff = Arc::new(Diff::parse(&change.diff));
            match self.diffs.iter_mut().find(|(path, _)| *path == change.path) {
                Some((_, held)) => *held = diff,
                None => self.diffs.push((change.path.clone(), diff)),
            }
        }
    }

    /// One step, or one per changed file.
    fn draw(&mut self, key: &str) {
        let mut base = step_from_tool(
            &self.tool,
            self.running(),
            self.tool.status == ToolStatus::Failed,
        );
        base.id = format!("tool:{key}");
        base.started_at = Some(self.started_ms);
        self.command = command_of(&self.tool);
        if self.diffs.is_empty() || matches!(base.kind, StepKind::Agent | StepKind::Execute) {
            self.steps = vec![base];
            return;
        }
        let many = self.diffs.len() > 1;
        self.steps = self
            .diffs
            .iter()
            .enumerate()
            .map(|(index, (path, diff))| {
                let mut step = base.clone();
                if many {
                    step.id = format!("{}#{index}", base.id);
                }
                if step.kind != StepKind::Delete {
                    step.kind = StepKind::Edit;
                    let verb = match (step.running, diff.created) {
                        (true, true) => "Writing",
                        (false, true) => "Wrote",
                        (true, false) => "Editing",
                        (false, false) => "Edited",
                    };
                    step.verb = Some(verb.into());
                    step.added = Some(diff.added);
                    step.removed = Some(diff.removed);
                }
                step.file = Some(path.rsplit(['/', '\\']).next().unwrap_or(path).to_string());
                step.label = String::new();
                step.mono = false;
                step.detail = Some(path.clone());
                step
            })
            .collect();
    }
}

/// One chat's rows, kept up to date from its entries.
#[derive(Default)]
pub struct Conversation {
    /// "Claude Code", "Codex".
    agent: String,
    rows: Vec<Row>,
    /// Attached files, by your message's id.
    files: HashMap<String, Vec<PathBuf>>,
    pending: Vec<Row>,
    pending_ids: HashSet<String>,
    /// Tools by key; `current` finds the key an agent's id means now.
    tools: HashMap<String, ToolState>,
    /// The calls of each turn, in order.
    of_turn: HashMap<u64, Vec<String>>,
    current: HashMap<String, String>,
    /// A step's tool and which of its files.
    step_tools: HashMap<String, (String, usize)>,
    /// News that came before its tool.
    early: HashMap<String, Vec<Update>>,
    thoughts: HashMap<String, String>,
    /// The card still offering Continue.
    continuable: Option<String>,
    /// The limit card still offering to go on with another agent.
    limit_card: Option<String>,
    /// The last failure was a refused API key.
    key_refused: bool,
    /// Who could go on with this chat instead, by the name to offer.
    offers: Vec<(String, Successor)>,
    /// When it goes on by itself, its usage limit having reset.
    goes_on_at: Option<i64>,
    /// What the accounts of the agents are called, by their ids.
    accounts: HashMap<String, String>,
    /// The plan still offering to be carried out.
    open_plan: Option<String>,
    /// The newest task list, and its turn.
    tasks: Option<(u64, Vec<TaskItem>)>,
    /// The goal as the conversation last said it stands.
    goal: Option<Goal>,
    /// Pages shown in it, oldest first.
    pages: Vec<Shown>,
    /// Files the log says were put back, with the turn that had changed them.
    undone: Vec<(u64, String)>,
    subagents: Subagents,
    /// A subagent's own conversation: read only.
    beside: bool,
    /// Unanswered questions, oldest first.
    asks: Vec<Arc<Ask>>,
    /// What you may want to say next.
    suggestion: Option<String>,
    open_thought: Option<String>,
    open_reply: Option<String>,
    last_seq: u64,
    turn: u64,
    ended_turn: u64,
    running: bool,
    turn_started: i64,
    sent_at: Option<(u64, i64)>,
}

impl Conversation {
    pub fn new(agent: impl Into<String>) -> Self {
        Conversation {
            agent: agent.into(),
            ..Default::default()
        }
    }

    /// Change the name shown for the agent's replies.
    pub fn set_agent(&mut self, agent: impl Into<String>) {
        self.agent = agent.into();
    }

    /// A guest's copy: shown without the owner's go-back, branch, undo or
    /// carry-out controls.
    pub fn set_read_only(&mut self, read_only: bool) {
        self.beside = read_only;
    }

    /// For a subagent.
    pub fn beside(agent: impl Into<String>) -> Self {
        Conversation {
            beside: true,
            ..Self::new(agent)
        }
    }

    /// Whether the log says what `turn` did to this file was put back.
    pub fn was_undone(&self, turn: u64, path: &str) -> bool {
        self.undone
            .iter()
            .any(|(of, undone)| *of == turn && super::undo::same_file(undone, path))
    }

    /// The newest turn that ended.
    pub fn ended_turn(&self) -> u64 {
        self.ended_turn
    }

    /// What `turn` changed in `path`, in order, each with the call that did it.
    pub fn changes_in<'a>(&'a self, turn: u64, path: &'a str) -> impl Iterator<Item = (&'a str, &'a Diff)> {
        let calls = self.of_turn.get(&turn).into_iter().flatten();
        let calls = calls.filter_map(move |key| Some((key, self.tools.get(key)?)));
        let done = calls.filter(|(_, state)| !state.refused && state.tool.status != ToolStatus::Failed);
        done.flat_map(move |(key, state)| {
            let of_file = state.diffs.iter().filter(move |(held, _)| super::undo::same_file(held, path));
            of_file.map(move |(_, diff)| (key.as_str(), diff.as_ref()))
        })
    }

    pub fn is_beside(&self) -> bool {
        self.beside
    }

    /// A subagent's turn runs from here on.
    pub fn begin_beside(&mut self, turn: u64, at_ms: i64) {
        if turn > self.ended_turn && !self.running {
            (self.turn, self.turn_started, self.running) = (turn, at_ms, true);
        }
    }

    /// "Claude Code", "Codex".
    pub fn agent(&self) -> &str {
        &self.agent
    }

    /// Who could go on with this chat instead, by the name to offer them by.
    pub fn hand_over_offers(&self) -> &[(String, Successor)] {
        &self.offers
    }

    pub fn set_hand_over_offers(&mut self, offers: Vec<(String, Successor)>) {
        self.offers = offers;
    }

    pub fn goes_on_at(&self) -> Option<i64> {
        self.goes_on_at
    }

    pub fn set_goes_on_at(&mut self, at_ms: Option<i64>) {
        self.goes_on_at = at_ms;
    }

    pub fn account_name(&self, id: &str) -> Option<&str> {
        self.accounts.get(id).map(String::as_str)
    }

    pub fn set_account_names(&mut self, names: HashMap<String, String>) {
        self.accounts = names;
    }

    /// The person's messages to subagents that haven't reached the log.
    pub fn set_pending_for_agents(&mut self, pending: &[(String, Pending)]) {
        self.subagents.set_pending(pending);
    }

    pub fn subagents(&self) -> &Subagents {
        &self.subagents
    }

    /// Everything running beside the conversation.
    pub fn background(&self) -> Vec<&Job> {
        self.subagents.in_background().collect()
    }

    pub fn pages(&self) -> &[Shown] {
        &self.pages
    }

    /// The agent began `turn` by itself, for the goal.
    pub fn is_goal_turn(&self, turn: u64) -> bool {
        let began = format!("goal:{turn}");
        self.rows.iter().rev().any(|row| matches!(row, Entry::Woke { id, .. } if *id == began))
    }

    /// The goal as it stands, when there is one.
    pub fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref()
    }

    /// The running turn's tasks, while there is one left to do: they are shown
    /// over the message box then, not in the conversation.
    pub fn tasks_now(&self) -> Option<&[TaskItem]> {
        let (turn, items) = self.tasks.as_ref()?;
        let left = items.iter().any(|item| item.status != "completed");
        (self.running && *turn == self.turn && left).then_some(items.as_slice())
    }

    pub fn from_entries(agent: impl Into<String>, entries: &[Event]) -> Self {
        let mut conversation = Self::new(agent);
        for entry in entries {
            conversation.apply(entry);
        }
        conversation
    }

    /// The newest entry taken in: subscribe after it.
    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.pending.is_empty()
    }

    pub fn turn_running(&self) -> bool {
        self.running
    }

    /// What the agent thinks you may want to say next.
    pub fn suggestion(&self) -> Option<&str> {
        self.suggestion.as_deref().filter(|_| !self.running)
    }

    /// The chat can go back to before your message `id`: one that began a
    /// turn, while the agent rests.
    pub fn can_go_back_to(&self, id: &str) -> bool {
        !self.running
            && !self.beside
            && self.pending.is_empty()
            && self.position(id).is_some_and(
                |at| matches!(&self.rows[at], Entry::You { note: None, .. }),
            )
    }

    /// The question the number keys answer.
    pub fn pending_question(&self) -> Option<&Question> {
        self.asks.first().map(|ask| &ask.question)
    }

    /// Files attached to your message `id`.
    pub fn files(&self, id: &str) -> &[PathBuf] {
        self.files.get(id).map_or(&[], Vec::as_slice)
    }

    /// Messages on their way, waiting, or refused. Replaces the last list.
    pub fn set_pending(&mut self, pending: &[Pending]) {
        for id in self.pending_ids.drain() {
            self.files.remove(&id);
        }
        self.pending.clear();
        for message in pending {
            let id = message.id.to_string();
            if self.files.contains_key(&id)
                || self
                    .rows
                    .iter()
                    .any(|r| matches!(r, Entry::You { id: held, .. } if *held == id))
            {
                continue;
            }
            self.files.insert(id.clone(), message.files.clone());
            self.pending_ids.insert(id.clone());
            self.pending.push(Entry::You {
                id,
                text: own_words(&message.text).to_string(),
                at: Some(message.at_ms),
                note: Some(message.note.clone()),
            });
        }
    }

    /// The lines to draw. `open`: keys the person toggled; `fold`: fold
    /// finished turns.
    pub fn lines(&self, open: &HashSet<String>, fold: bool) -> Vec<Line<ChatCard>> {
        self.lines_with(&[], true, open, fold)
    }

    /// [`Self::lines`] with those of `workers`, by when each was started.
    /// `whole`: there is nothing before what is loaded.
    pub fn lines_with(
        &self,
        workers: &[(i64, Entry<ChatCard>)],
        whole: bool,
        open: &HashSet<String>,
        fold: bool,
    ) -> Vec<Line<ChatCard>> {
        let sending = self.pending.iter().any(|r| {
            matches!(
                r,
                Entry::You {
                    note: Some(YouNote::Sending),
                    ..
                }
            )
        });
        let options = Options {
            working: self.running || sending,
            waiting: self.running && !self.asks.is_empty(),
            fold,
            ended_only: true,
            open: Some(open),
            hold_sending: self.running,
        };
        let rows = super::workers::among(&self.rows, workers, whole);
        let mut lines = layout_of(rows.into_iter().chain(&self.pending), options);
        if self.tasks_now().is_some() {
            let key = format!("card:tasks:{}", self.turn);
            lines.retain(|line| line.key() != key);
        }
        self.ask_last(&mut lines);
        name_once(&mut lines);
        lines
    }

    /// The steps that the agent's call `id` is drawn as.
    pub fn steps_of(&self, id: &str) -> &[Step] {
        let state = self.current.get(id).and_then(|key| self.tools.get(key));
        state.map_or(&[], |state| &state.steps)
    }

    /// What step `id` opens to.
    pub fn detail(&self, id: &str) -> Option<Detail<'_>> {
        if let Some(text) = self.thoughts.get(id) {
            return Some(Detail {
                body: Body::Thought(text),
                exit_code: None,
                took_ms: None,
            });
        }
        let (key, index) = self.step_tools.get(id)?;
        self.tool_detail(self.tools.get(key)?, *index)
    }

    /// What the newest call `call` has printed.
    pub fn printed_by(&self, call: &str) -> Option<&str> {
        Some(self.tools.get(self.current.get(call)?)?.output.text())
    }

    fn tool_detail<'a>(&'a self, state: &'a ToolState, index: usize) -> Option<Detail<'a>> {
        let step = state.steps.get(index)?;
        let tool = &state.tool;
        // Half a result has no shape yet, and would be read again and again.
        let shape = if step.running { &Shape::Plain } else { state.output.shape() };
        let path = tool
            .files
            .first()
            .map(String::as_str)
            .or_else(|| input_text(tool, &["file_path", "path", "notebook_path"]));
        let body = if step.kind == StepKind::Agent {
            let children: Vec<&Step> = state
                .children
                .iter()
                .filter_map(|key| self.tools.get(key))
                .flat_map(|child| &child.steps)
                .collect();
            if children.is_empty() && state.output.is_empty() {
                return None;
            }
            Body::Agent {
                children,
                output: &state.output,
            }
        } else if let Some((path, diff)) = state
            .diffs
            .get(index)
            .filter(|_| step.kind != StepKind::Execute)
        {
            Body::Diff { path, diff }
        } else if step.kind == StepKind::Execute {
            match shape {
                Shape::Search(files)
                    if state.exit_code.unwrap_or(0) == 0 && searches(&state.command) =>
                {
                    Body::Search {
                        query: input_text(tool, &["pattern", "query"]),
                        files,
                    }
                }
                _ => Body::Command {
                    command: &state.command,
                    output: &state.output,
                },
            }
        } else if device_words(tool).is_some() {
            Body::Browser {
                words: &step.label,
                output: &state.output,
                on_page: on_page(&tool.name),
            }
        } else if let Some((server, name)) = mcp_name(&tool.name) {
            Body::Mcp {
                server,
                tool: name,
                input: tool.input.as_ref(),
                output: &state.output,
            }
        } else if named(&tool.name, &["websearch", "web_search", "google_web_search"]) {
            match shape {
                Shape::Web(search) => Body::Web { search },
                _ => Body::Output {
                    input: input_of(tool),
                    output: &state.output,
                },
            }
        } else if named(&tool.name, &["webfetch", "web_fetch", "fetch", "fetch_url"]) {
            Body::Page {
                url: input_text(tool, &["url"]).unwrap_or(&tool.title),
                text: state.output.text().trim(),
            }
        } else if let (Some(path), Shape::Read(lines)) = (path, shape) {
            Body::Read { path, lines }
        } else if let Shape::Search(files) = shape {
            Body::Search {
                query: input_text(tool, &["pattern", "query"]),
                files,
            }
        } else if let Shape::Paths(files) = shape {
            Body::Paths { files }
        } else {
            let input = input_of(tool);
            // A step with nothing beyond its line stays closed.
            if state.output.is_empty() && input.is_none() && !step.failed {
                return None;
            }
            Body::Output {
                input,
                output: &state.output,
            }
        };
        let took_ms = state.ended_ms.map(|end| (end - state.started_ms).max(0));
        Some(Detail {
            body,
            exit_code: state.exit_code,
            took_ms,
        })
    }

    fn position(&self, id: &str) -> Option<usize> {
        // What changes is near the end.
        self.rows.iter().rposition(|row| match row {
            Entry::Step { step, .. } => step.id == id,
            Entry::You { id: held, .. }
            | Entry::Reply { id: held, .. }
            | Entry::Card { id: held, .. }
            | Entry::Woke { id: held, .. }
            | Entry::End { id: held, .. } => held == id,
        })
    }

    fn card(&mut self, seq: u64, at: i64, card: ChatCard) {
        self.rows.push(Entry::Card {
            id: seq.to_string(),
            card,
            at: Some(at),
        });
    }

    /// The last thought or reply is finished once anything follows it.
    fn settle(&mut self) {
        if let Some(id) = self.open_thought.take() {
            if let Some(at) = self.position(&id) {
                if let Entry::Step { step, .. } = &mut self.rows[at] {
                    step.running = false;
                }
            }
        }
        if let Some(id) = self.open_reply.take() {
            if let Some(at) = self.position(&id) {
                if let Entry::Reply { streaming, .. } = &mut self.rows[at] {
                    *streaming = false;
                }
            }
        }
    }

    pub fn apply(&mut self, entry: &Event) {
        // A resubscription may repeat what is already here.
        if entry.seq <= self.last_seq {
            return;
        }
        self.last_seq = entry.seq;
        let (at, turn, seq) = (entry.at_ms, entry.turn, entry.seq);
        self.subagents.apply(entry);
        // A page of the log may start in the middle of a turn.
        if turn > self.ended_turn
            && matches!(
                entry.event,
                ChatEvent::TurnStarted
                    | ChatEvent::Text { .. }
                    | ChatEvent::Thought { .. }
                    | ChatEvent::Tool(_)
                    | ChatEvent::Asked(_)
            )
        {
            if turn != self.turn || !self.running {
                self.turn = turn;
                self.turn_started = at;
            }
            self.running = true;
        }
        if matches!(
            entry.event,
            ChatEvent::TurnStarted | ChatEvent::You { steered: false, .. }
        ) {
            self.retire_continue();
            self.retire_plan();
            self.retire_limit();
            self.suggestion = None;
        }
        match &entry.event {
            ChatEvent::You {
                id,
                text,
                files,
                steered,
                from,
            } => {
                self.settle();
                let id = id.to_string();
                if self.pending_ids.remove(&id) {
                    self.pending
                        .retain(|row| !matches!(row, Entry::You { id: held, .. } if *held == id));
                }
                self.files.insert(id.clone(), files.clone());
                if !steered {
                    self.sent_at = Some((turn, at));
                }
                // Written on the team's board, or as the answer to its lead.
                let said = from.as_deref().filter(|from| *from == dragent_host::chat::TEAM);
                let said = said.and_then(|_| dragent_host::team_person::person_said(text));
                self.rows.push(Entry::You {
                    id,
                    text: said.clone().unwrap_or_else(|| own_words(text).to_string()),
                    at: Some(at),
                    note: match from {
                        _ if said.is_some() => steered.then_some(YouNote::Steered),
                        Some(name) => Some(YouNote::From {
                            name: name.clone(),
                            steered: *steered,
                        }),
                        None => match to_subagent(text) {
                            Some(to) => Some(YouNote::ToAgent {
                                call: to.call.to_string(),
                                title: to.title.to_string(),
                                steered: *steered,
                            }),
                            None => steered.then_some(YouNote::Steered),
                        },
                    },
                });
            }
            ChatEvent::TurnStarted => {
                // Nobody sent anything: work in the background came to an end,
                // or the goal went on.
                let began = self.rows.iter().rev().find(|row| {
                    match row {
                        Entry::You { note, .. } => !note.as_ref().is_some_and(YouNote::joined),
                        Entry::End { .. } | Entry::Woke { .. } => true,
                        _ => false,
                    }
                });
                if self.goal_active() && !matches!(began, Some(Entry::You { .. })) {
                    self.rows.push(Entry::Woke {
                        id: format!("goal:{turn}"),
                        at: Some(at),
                    });
                } else if matches!(began, Some(Entry::End { .. })) {
                    self.rows.push(Entry::Woke { id: turn.to_string(), at: Some(at) });
                }
            }
            // These are told of in their own places.
            ChatEvent::SubagentText { .. } | ChatEvent::Job(_) => {}
            ChatEvent::Compacted => {
                self.settle();
                let words = crate::i18n::translate(
                    "chat.compacted",
                    "Earlier messages were summed up to make room",
                );
                self.card(seq, at, ChatCard::Divider(words));
            }
            ChatEvent::NewSession => {
                self.settle();
                self.retire_limit();
                self.suggestion = None;
                let words = crate::i18n::translate("chat.new-session", "New session");
                self.card(seq, at, ChatCard::Divider(words));
            }
            ChatEvent::Page { id, title } => {
                self.settle();
                let shown = Shown { id: *id, title: title.clone(), app: None };
                self.pages.push(shown.clone());
                self.card(seq, at, ChatCard::Page(shown));
            }
            ChatEvent::App { page, call, service, title, input, result } => {
                let app = AppParts {
                    page: *page,
                    service: service.clone(),
                    title: title.clone(),
                    input: input.clone(),
                    result: result.clone(),
                };
                // Calls share a page: each has a block of its own.
                let id = uuid::Uuid::from_u128(page.as_u128() ^ seq as u128);
                let shown = Shown { id, title: app.heading(), app: Some(Arc::new(app)) };
                // It is read while the agent goes on: it belongs under its step.
                let tool = self.current.get(call).and_then(|key| self.tools.get(key));
                let last = tool.and_then(|tool| tool.steps.last());
                // Without one here it was a subagent's, or you went back past it.
                if let Some(step) = last.and_then(|step| self.position(&step.id)) {
                    self.pages.push(shown.clone());
                    let (id, card) = (seq.to_string(), ChatCard::Page(shown));
                    self.rows.insert(step + 1, Entry::Card { id, card, at: Some(at) });
                }
            }
            ChatEvent::Plan { text } => {
                self.settle();
                self.retire_plan();
                self.open_plan = Some(seq.to_string());
                let plan = Plan { text: text.clone(), said: None, open: true };
                self.card(seq, at, ChatCard::Plan(Arc::new(plan)));
            }
            ChatEvent::Replied { question, answers } => self.replied(question, answers.as_deref()),
            ChatEvent::Text { reply, text } => {
                let id = format!("{turn}:{reply}");
                if self.open_reply.as_ref() != Some(&id) {
                    self.settle();
                }
                match self.position(&id) {
                    Some(found) => {
                        if let Entry::Reply { text: held, .. } = &mut self.rows[found] {
                            held.push_str(text);
                        }
                    }
                    None => {
                        self.rows.push(Entry::Reply {
                            id: id.clone(),
                            text: text.clone(),
                            at: Some(at),
                            streaming: self.running,
                        });
                        self.open_reply = Some(id);
                    }
                }
            }
            ChatEvent::Thought { text } => self.thought(seq, at, text),
            ChatEvent::Tool(tool) => {
                self.settle();
                self.tool(seq, at, turn, tool);
            }
            ChatEvent::ToolUpdate {
                id,
                title,
                status,
                output,
                exit_code,
                changes,
                images: _,
            } => {
                let update = Update {
                    at_ms: at,
                    title: title.clone(),
                    status: *status,
                    output: output.clone(),
                    exit_code: *exit_code,
                    changes: changes.clone(),
                };
                match self.current.get(id).cloned() {
                    Some(key) => {
                        self.update(&key, update);
                        self.redraw(&key);
                    }
                    None => self.early.entry(id.clone()).or_default().push(update),
                }
            }
            ChatEvent::Tasks { items } => {
                self.settle();
                self.tasks = Some((turn, items.clone()));
                // The list is whole each time: one card a turn.
                let id = format!("tasks:{turn}");
                let card = ChatCard::Tasks(items.clone());
                match self.position(&id) {
                    Some(found) => {
                        self.rows[found] = Entry::Card {
                            id,
                            card,
                            at: Some(at),
                        }
                    }
                    None => self.rows.push(Entry::Card {
                        id,
                        card,
                        at: Some(at),
                    }),
                }
            }
            ChatEvent::Asked(question) => {
                self.settle();
                let ask = Arc::new(self.ask(question));
                self.asks.push(ask);
                // The card shows the tool, so its own row waits for the answer.
                if let Some(key) = question
                    .tool
                    .as_ref()
                    .and_then(|t| self.current.get(&t.id))
                    .cloned()
                {
                    self.redraw(&key);
                }
            }
            ChatEvent::Answered {
                question,
                choice,
                name,
            } => self.answered(question, choice, name),
            ChatEvent::ContextUsed { .. } => {}
            ChatEvent::Suggested { text } => self.suggestion = Some(text.trim().to_string()),
            ChatEvent::Changed { what, value } => {
                self.settle();
                let value = value.replace('_', " ");
                let note = crate::i18n::translate_fmt(
                    "chat.changed.set-to",
                    "{what} set to {value}",
                    &[("what", &capitalised(what)), ("value", value.as_str())],
                );
                self.card(seq, at, ChatCard::Note(note));
            }
            ChatEvent::Notice { text } => {
                self.settle();
                self.card(seq, at, ChatCard::Note(went_wrong::unwrapped(text)));
            }
            ChatEvent::WentBack { to } => self.went_back(&to.to_string()),
            ChatEvent::Branched { title } => {
                self.settle();
                let note = crate::i18n::translate_fmt(
                    "chat.branched-from",
                    "Branched from “{title}”",
                    &[("title", title.as_str())],
                );
                self.card(seq, at, ChatCard::Divider(note));
            }
            ChatEvent::HandedOver { from, to, more } => {
                self.settle();
                self.retire_limit();
                let agent = crate::chat::tab::state::agent_name(to);
                self.agent = agent.clone();
                self.card(seq, at, ChatCard::HandedOver { key: format!("handed-over:{seq}"), agent, cli: to.clone(), from: from.clone(), more: more.clone() });
            }
            ChatEvent::Undone { files, kept, turn } => {
                self.settle();
                if let Some(undone) = turn {
                    self.undone.extend(files.iter().map(|file| (*undone, file.clone())));
                }
                self.card(seq, at, ChatCard::Note(super::undo::told(files, kept)));
            }
            ChatEvent::Goal { goal } => self.goal_changed(seq, at, goal.as_ref()),
            ChatEvent::TurnEnded { end } => self.ended(seq, at, turn, end),
        }
    }

    /// Your message `to` and all that followed are no longer in the chat. When
    /// that message isn't loaded, everything loaded so far came after it.
    fn went_back(&mut self, to: &str) {
        let from = self.position(to).unwrap_or(0);
        for row in self.rows.drain(from..) {
            if let Entry::You { id, .. } = row {
                self.files.remove(&id);
            }
        }
        self.running = false;
        self.suggestion = None;
        self.asks.clear();
        self.open_thought = None;
        self.open_reply = None;
        self.continuable = None;
        self.limit_card = None;
        self.open_plan = None;
        self.tasks = None;
        self.goal = None;
        self.sent_at = None;
        self.early.clear();
    }

    pub fn key_refused(&self) -> bool {
        self.key_refused
    }

    fn goal_active(&self) -> bool {
        self.goal
            .as_ref()
            .is_some_and(|goal| goal.state == GoalState::Active)
    }

    /// A goal was set, paused, resumed or ended: a quiet line, when it matters.
    fn goal_changed(&mut self, seq: u64, at: i64, goal: Option<&Goal>) {
        self.settle();
        let before = std::mem::replace(&mut self.goal, goal.cloned());
        let before = before.as_ref();
        let tr = |key: &str, english: &str| crate::i18n::translate(key, english);
        let words = match (goal, before) {
            (None, Some(_)) => Some(tr("chat.goal.removed", "Goal removed")),
            (Some(now), before) => match now.state {
                GoalState::Reached => Some(crate::i18n::translate_fmt(
                    "chat.goal.reached",
                    "Goal reached: {note}",
                    &[("note", now.note.as_deref().unwrap_or_default())],
                )),
                GoalState::Stuck => Some(crate::i18n::translate_fmt(
                    "chat.goal.stuck",
                    "Goal stuck: {note}",
                    &[("note", now.note.as_deref().unwrap_or_default())],
                )),
                GoalState::Paused if before.map(|goal| goal.state) != Some(GoalState::Paused) => {
                    Some(crate::i18n::translate_fmt(
                        "chat.goal.paused-line",
                        "Goal paused: {why}",
                        &[("why", now.note.as_deref().unwrap_or_default())],
                    ))
                }
                GoalState::Active if before.is_none() => Some(tr("chat.goal.set", "Goal set")),
                GoalState::Active if before.map(|goal| goal.state) != Some(GoalState::Active) => {
                    Some(tr("chat.goal.resumed", "Goal resumed"))
                }
                GoalState::Active if before.is_some_and(|goal| goal.text != now.text) => {
                    Some(tr("chat.goal.changed", "Goal changed"))
                }
                _ => None,
            },
            (None, None) => None,
        };
        if let Some(words) = words {
            self.card(seq, at, ChatCard::Note(words));
        }
    }

    /// Some agents also say their error as a reply: the card has it already.
    fn drop_echo(&mut self, reason: &str) {
        let echo = |text: &str| text.trim() == reason.trim() && !reason.trim().is_empty();
        if matches!(self.rows.last(), Some(Entry::Reply { text, .. }) if echo(text)) {
            self.rows.pop();
        }
    }

    /// The message is the last there is: no word, thought or step after it.
    fn nothing_said(&self) -> bool {
        // A helper's words may simply not be passed on.
        !self.beside
            && matches!(self.rows.last(), Some(Entry::You { text, .. }) if !text.trim_start().starts_with('/'))
    }

    fn retire_continue(&mut self) {
        let Some(at) = self.continuable.take().and_then(|id| self.position(&id)) else {
            return;
        };
        if let Entry::Card {
            card: ChatCard::Stopped { can_continue, .. },
            ..
        } = &mut self.rows[at]
        {
            *can_continue = false;
        }
    }

    fn retire_limit(&mut self) {
        let Some(at) = self.limit_card.take().and_then(|id| self.position(&id)) else {
            return;
        };
        if let Entry::Card {
            card: ChatCard::Limit { open, .. },
            ..
        } = &mut self.rows[at]
        {
            *open = false;
        }
    }

    fn retire_plan(&mut self) {
        let Some(at) = self.open_plan.take().and_then(|id| self.position(&id)) else {
            return;
        };
        if let Entry::Card { card: ChatCard::Plan(plan), .. } = &mut self.rows[at] {
            Arc::make_mut(plan).open = false;
        }
    }

    fn thought(&mut self, seq: u64, at: i64, text: &str) {
        if let Some(id) = self.open_thought.clone() {
            if let (Some(found), Some(held)) = (self.position(&id), self.thoughts.get_mut(&id)) {
                held.push_str(text);
                if let Entry::Step { step, .. } = &mut self.rows[found] {
                    step.label = thought_line(held);
                }
                return;
            }
        }
        self.settle();
        let id = format!("think:{seq}");
        self.thoughts.insert(id.clone(), text.to_string());
        self.rows.push(Entry::Step {
            step: Step {
                id: id.clone(),
                kind: StepKind::Think,
                verb: None,
                file: None,
                label: thought_line(text),
                mono: false,
                detail: None,
                added: None,
                removed: None,
                running: self.running,
                failed: false,
                started_at: Some(at),
            },
            at: Some(at),
        });
        self.open_thought = Some(id);
    }

    fn tool(&mut self, seq: u64, at: i64, turn: u64, tool: &Tool) {
        // Agents may reuse an id in a later turn; the same turn's is a resend.
        let held = self
            .current
            .get(&tool.id)
            .filter(|key| self.tools.get(*key).is_some_and(|s| s.turn == turn))
            .cloned();
        if let Some(key) = held {
            if let Some(state) = self.tools.get_mut(&key) {
                let parent = state.tool.parent.take();
                state.tool = tool.clone();
                state.tool.parent = tool.parent.clone().or(parent);
                state.change(&tool.changes);
            }
            self.redraw(&key);
            return;
        }
        let key = if self.current.contains_key(&tool.id) {
            format!("{}@{seq}", tool.id)
        } else {
            tool.id.clone()
        };
        let parent = tool
            .parent
            .as_ref()
            .and_then(|id| self.current.get(id))
            .filter(|key| {
                self.tools.get(*key).is_some_and(|s| {
                    s.steps
                        .first()
                        .is_some_and(|step| step.kind == StepKind::Agent)
                })
            })
            .cloned();
        let mut state = ToolState {
            tool: tool.clone(),
            turn,
            started_ms: at,
            ended_ms: None,
            output: Output::default(),
            exit_code: None,
            command: String::new(),
            diffs: Vec::new(),
            over: turn <= self.ended_turn,
            refused: false,
            steps: Vec::new(),
            children: Vec::new(),
            parent: parent.clone(),
        };
        state.change(&tool.changes);
        self.tools.insert(key.clone(), state);
        self.of_turn.entry(turn).or_default().push(key.clone());
        self.current.insert(tool.id.clone(), key.clone());
        if let Some(parent) = parent.and_then(|key| self.tools.get_mut(&key)) {
            parent.children.push(key.clone());
        }
        for update in self.early.remove(&tool.id).unwrap_or_default() {
            self.update(&key, update);
        }
        self.redraw(&key);
    }

    fn update(&mut self, key: &str, update: Update) {
        let Some(state) = self.tools.get_mut(key) else {
            return;
        };
        if let Some(title) = update.title {
            state.tool.title = title;
        }
        if let Some(status) = update.status {
            // Late news never sets a finished tool running again.
            let finished = matches!(state.tool.status, ToolStatus::Done | ToolStatus::Failed);
            if !finished || matches!(status, ToolStatus::Done | ToolStatus::Failed) {
                state.tool.status = status;
            }
            if matches!(status, ToolStatus::Done | ToolStatus::Failed) {
                state.ended_ms = Some(update.at_ms);
            }
        }
        if let Some(output) = update.output {
            state.output.push(&output);
        }
        state.exit_code = update.exit_code.or(state.exit_code);
        state.change(&update.changes);
    }

    /// Put a tool's rows back where they were (or at the end).
    fn redraw(&mut self, key: &str) {
        let hidden = self.asks.iter().any(|ask| {
            ask.question
                .tool
                .as_ref()
                .is_some_and(|t| self.current.get(&t.id).is_some_and(|held| held == key))
        });
        let Some(state) = self.tools.get_mut(key) else {
            return;
        };
        let old: Vec<String> = state.steps.iter().map(|s| s.id.clone()).collect();
        state.draw(key);
        let steps = state.steps.clone();
        let at = state.started_ms;
        let parent = state.parent.clone();
        let hidden = hidden || state.refused;
        for id in &old {
            self.step_tools.remove(id);
        }
        for (index, step) in steps.iter().enumerate() {
            self.step_tools
                .insert(step.id.clone(), (key.to_string(), index));
        }
        if parent.is_some() {
            return;
        }
        let found = old.first().and_then(|id| self.position(id));
        let rows = steps
            .into_iter()
            .filter(|_| !hidden)
            .map(|step| Entry::Step { step, at: Some(at) });
        match found {
            Some(start) => {
                self.rows.splice(start..start + old.len(), rows);
            }
            None => self.rows.extend(rows),
        }
    }

    fn pulls_opened(&mut self, turn: u64) {
        let mut done: Vec<&ToolState> = self.tools.values().filter(|state| state.turn == turn).collect();
        done.sort_by_key(|state| state.started_ms);
        let steps: Vec<StepInfo> = done
            .iter()
            .filter_map(|state| {
                Some(StepInfo {
                    step: state.steps.first()?,
                    command: &state.command,
                    name: &state.tool.name,
                    output: state.output.text(),
                })
            })
            .collect();
        for pull in opened_pulls(&steps) {
            let id = format!("pull:{}", pull.key());
            // Opened once, however often its address is printed.
            if self.position(&id).is_none() {
                self.rows.push(Entry::Card { id, card: ChatCard::Pull(pull), at: None });
            }
        }
    }

    fn ended(&mut self, seq: u64, at: i64, turn: u64, end: &TurnEnd) {
        self.ended_turn = self.ended_turn.max(turn);
        // A late end of an older turn leaves the running one alone.
        if turn < self.turn {
            return;
        }
        self.settle();
        self.running = false;
        for ask in std::mem::take(&mut self.asks) {
            let asked = self.asked_tool(&ask);
            if let Some(state) = asked.and_then(|key| self.tools.get_mut(&key)) {
                state.refused = true;
            }
            let card = match &ask.plan {
                Some(text) => ChatCard::Plan(Arc::new(Plan {
                    text: text.clone(),
                    said: None,
                    open: false,
                })),
                None => ChatCard::Unanswered { subject: subject(&ask) },
            };
            self.rows.push(Entry::Card { id: format!("ask:{}", ask.question.id), card, at: None });
        }
        let open: Vec<String> = self
            .tools
            .iter()
            .filter(|(_, s)| s.turn == turn && !s.over)
            .map(|(key, _)| key.clone())
            .collect();
        for key in open {
            let Some(state) = self.tools.get_mut(&key) else {
                continue;
            };
            let was_running = state.running();
            state.over = true;
            if was_running {
                self.redraw(&key);
            }
        }
        self.pulls_opened(turn);
        let card = match end {
            TurnEnd::Finished if self.nothing_said() => {
                let (title, detail) = went_wrong::silent(&self.agent);
                ChatCard::Stopped { title, detail, can_continue: false }
            }
            TurnEnd::Finished => {
                let start = self
                    .sent_at
                    .filter(|(t, _)| *t == turn)
                    .map_or(self.turn_started, |(_, at)| at);
                self.rows.push(Entry::End {
                    id: format!("end:{turn}"),
                    at: Some(at),
                    duration_ms: Some((at - start).max(0)),
                });
                return;
            }
            TurnEnd::Stopped => ChatCard::Note(crate::i18n::translate("chat.turn.stopped", "You stopped this turn.")),
            TurnEnd::Interrupted { reason } => ChatCard::Stopped {
                title: crate::i18n::translate_fmt(
                    "chat.turn.stopped-before-finishing",
                    "{agent} stopped before finishing",
                    &[("agent", self.agent.as_str())],
                ),
                detail: went_wrong::unwrapped(reason),
                can_continue: true,
            },
            TurnEnd::Failed { reason } => {
                self.drop_echo(reason);
                self.key_refused = went_wrong::key_refused(reason);
                let (title, detail) = went_wrong::words(&self.agent, reason);
                ChatCard::Stopped { title, detail, can_continue: false }
            }
            TurnEnd::LimitReached {
                message,
                resets_at_ms,
            } => {
                self.drop_echo(message);
                ChatCard::Limit {
                    message: went_wrong::unwrapped(message),
                    resets_at_ms: *resets_at_ms,
                    open: true,
                }
            }
        };
        if matches!(
            card,
            ChatCard::Stopped {
                can_continue: true,
                ..
            }
        ) {
            self.continuable = Some(seq.to_string());
        }
        if matches!(card, ChatCard::Limit { open: true, .. }) {
            self.limit_card = Some(seq.to_string());
        }
        self.card(seq, at, card);
    }
}

/// Whether a browser-or-computer tool works on a page rather than the desktop.
fn on_page(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("browser") || name.contains("chrome") || name.contains("page")
}

/// Whether `name` is one of `names`, ignoring case.
fn named(name: &str, names: &[&str]) -> bool {
    let lower = name.to_ascii_lowercase();
    names.iter().any(|n| *n == lower)
}

/// What a tool was asked: the one thing that matters, or all of it as JSON.
fn input_of(tool: &Tool) -> Option<String> {
    if let Some(words) = input_text(tool, &["query", "pattern", "url", "file_path", "path"]) {
        return Some(words.to_string());
    }
    let input = tool.input.as_ref()?;
    let text = serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string());
    (!text.trim().is_empty() && text.trim() != "null" && text.trim() != "{}").then_some(text)
}

/// A thought's first line, without heading or bold marks.
fn thought_line(text: &str) -> String {
    let line = first_line(text, 200);
    let line = line.trim_start_matches('#').trim().trim_matches('*').trim();
    if line.is_empty() {
        crate::i18n::translate(crate::terminal::ids::BLOCK_THINKING, "Thinking").into()
    } else {
        first_line(line, 120)
    }
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
#[path = "from_events_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "from_events_app_tests.rs"]
mod app_tests;
