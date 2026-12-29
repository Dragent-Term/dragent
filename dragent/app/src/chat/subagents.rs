//! The subagents of a chat, each with a conversation of its own put together
//! from the chat's log, and the work that goes on in the background.

use std::collections::HashMap;

use dragent_host::chat::{
    to_subagent, ChatEvent, Entry as Event, Job, JobKind, JobState, Tool, ToolStatus, TurnEnd,
};
use uuid::Uuid;

use super::from_events::{Conversation, Pending};
use super::layout::StepKind;
use super::steps::{input_text, step_from_tool};

pub struct Subagent {
    /// The tool call that started it.
    pub call: String,
    pub title: String,
    /// The agent that started it, once another goes on with the chat.
    whose: Option<String>,
    role: Option<String>,
    job: Option<Job>,
    conversation: Conversation,
    turn: u64,
    seq: u64,
    /// Its prompt is in the conversation.
    asked: bool,
    working: bool,
    started_ms: i64,
    ended_ms: Option<i64>,
    /// How it ended, while it isn't at work.
    ended: JobState,
}

impl Subagent {
    pub fn conversation(&self) -> &Conversation {
        &self.conversation
    }

    /// Whose subagent it is ("claude", "codex"), `now` having the chat.
    pub fn whose<'a>(&'a self, now: &'a str) -> &'a str {
        self.whose.as_deref().unwrap_or(now)
    }

    pub fn running(&self) -> bool {
        self.working
    }

    pub fn state(&self) -> JobState {
        match &self.job {
            Some(job) if job.running() == self.working => job.state,
            _ if self.working => JobState::Running,
            _ => self.ended,
        }
    }

    /// The job to stop, while it runs.
    pub fn job(&self) -> Option<&str> {
        self.job.as_ref().filter(|job| job.running()).map(|job| job.id.as_str())
    }

    pub fn doing(&self) -> Option<&str> {
        let doing = self.job.as_ref()?.doing.as_deref()?.trim();
        (self.working && !doing.is_empty()).then_some(doing)
    }

    /// The kind of agent and its model.
    pub fn about(&self) -> Vec<&str> {
        let job = self.job.as_ref();
        let role = job.and_then(|job| job.role.as_deref()).or(self.role.as_deref());
        let model = job.and_then(|job| job.model.as_deref());
        [role, model].into_iter().flatten().filter(|words| !words.is_empty()).collect()
    }

    pub fn tokens(&self) -> u64 {
        self.job.as_ref().map_or(0, |job| job.tokens)
    }

    pub fn started_ms(&self) -> i64 {
        self.started_ms
    }

    /// How long it took, once it is done.
    pub fn took_ms(&self) -> Option<i64> {
        self.ended_ms.map(|end| (end - self.started_ms).max(0))
    }

    fn hear(&mut self, at_ms: i64, event: ChatEvent) {
        self.seq += 1;
        self.conversation.apply(&Event { seq: self.seq, at_ms, turn: self.turn, event });
    }

    fn begin(&mut self, at_ms: i64) {
        if !self.working {
            self.turn += 1;
            self.working = true;
            self.ended_ms = None;
        }
        self.conversation.begin_beside(self.turn, at_ms);
    }

    fn ask(&mut self, prompt: &str, at_ms: i64) {
        if !std::mem::replace(&mut self.asked, true) {
            let (id, text) = (Uuid::from_u128(self.turn as u128), prompt.to_string());
            self.hear(at_ms, ChatEvent::You { id, text, files: Vec::new(), steered: false, from: None });
        }
    }

    fn end(&mut self, at_ms: i64, end: TurnEnd) {
        if self.working {
            self.ended = match &end {
                TurnEnd::Finished => JobState::Done,
                TurnEnd::Failed { .. } => JobState::Failed,
                TurnEnd::Stopped | TurnEnd::Interrupted { .. } | TurnEnd::LimitReached { .. } => JobState::Stopped,
            };
            self.hear(at_ms, ChatEvent::TurnEnded { end });
            self.working = false;
            self.ended_ms = Some(at_ms);
        }
    }

    /// It goes on although the turn is over, `finished` or cut off: the agent
    /// needn't wait for it.
    fn goes_on(&self, finished: bool) -> bool {
        self.in_background() || (finished && self.job.as_ref().is_some_and(Job::running))
    }

    fn in_background(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.background && job.running())
    }
}

#[derive(Default)]
pub struct Subagents {
    list: Vec<Subagent>,
    /// The subagent each tool belongs to, by the tool's id.
    owners: HashMap<String, String>,
    /// All work beside the conversation, oldest first.
    jobs: Vec<Job>,
}

impl Subagents {
    pub fn get(&self, call: &str) -> Option<&Subagent> {
        self.list.iter().rev().find(|agent| agent.call == call)
    }

    /// The subagent that step `id` started.
    pub fn of_step(&self, id: &str) -> Option<&Subagent> {
        let call = id.strip_prefix("tool:")?;
        self.get(call.split('@').next().unwrap_or(call))
    }

    /// The workflow that step `id` started, once it told of its stages.
    pub fn workflow_of(&self, id: &str) -> Option<&Job> {
        let call = id.strip_prefix("tool:")?;
        let call = call.split('@').next().unwrap_or(call);
        let mut all = self.jobs.iter().rev();
        all.find(|job| job.kind == JobKind::Workflow && job.call.as_deref() == Some(call))
    }

    /// What runs while the conversation goes on without it.
    pub fn in_background(&self) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(|job| job.running() && job.background)
    }

    pub fn any_running(&self) -> bool {
        self.jobs.iter().any(Job::running)
    }

    /// Messages on their way to subagents, by the call that started each.
    /// Replaces the last list.
    pub fn set_pending(&mut self, pending: &[(String, Pending)]) {
        for agent in &mut self.list {
            let own = pending.iter().filter(|(call, _)| *call == agent.call);
            let own: Vec<Pending> = own.map(|(_, message)| message.clone()).collect();
            agent.conversation.set_pending(&own);
        }
    }

    fn find(&mut self, call: &str) -> Option<&mut Subagent> {
        self.list.iter_mut().rev().find(|agent| agent.call == call)
    }

    pub fn apply(&mut self, entry: &Event) {
        let at = entry.at_ms;
        match &entry.event {
            ChatEvent::Tool(tool) => {
                if let Some(agent) = tool.parent.as_deref().and_then(|call| self.find(call)) {
                    agent.begin(at);
                    agent.hear(at, ChatEvent::Tool(Tool { parent: None, ..tool.clone() }));
                    let owner = agent.call.clone();
                    self.owners.insert(tool.id.clone(), owner);
                }
                let step = step_from_tool(tool, false, false);
                if step.kind == StepKind::Agent && !tool.name.eq_ignore_ascii_case("workflow") {
                    self.started(tool, step.label, at);
                }
            }
            ChatEvent::ToolUpdate { id, status, .. } => {
                let owner = self.owners.get(id).cloned();
                if let Some(agent) = owner.and_then(|call| self.find(&call)) {
                    agent.hear(at, entry.event.clone());
                }
                // With a job, that says when it is done.
                if let Some(agent) = self.find(id).filter(|agent| agent.job.is_none()) {
                    match status {
                        Some(ToolStatus::Done) => agent.end(at, TurnEnd::Finished),
                        Some(ToolStatus::Failed) => {
                            agent.end(at, TurnEnd::Failed { reason: String::new() })
                        }
                        _ => {}
                    }
                }
            }
            ChatEvent::SubagentText { call, text } => {
                if let Some(agent) = self.find(call) {
                    let reply = format!("s{}", entry.seq);
                    // Its last words may come after the news that it is done.
                    agent.hear(at, ChatEvent::Text { reply, text: text.clone() });
                }
            }
            ChatEvent::Job(job) => self.job(job, at),
            ChatEvent::You { id, text, steered, .. } => {
                let Some(to) = to_subagent(text) else { return };
                if let Some(agent) = self.find(to.call) {
                    // Another agent's: a new subagent goes on instead.
                    if agent.whose.is_none() {
                        agent.begin(at);
                    }
                    let (id, text, steered) = (*id, to.words.to_string(), *steered);
                    agent.hear(at, ChatEvent::You { id, text, files: Vec::new(), steered, from: None });
                }
            }
            ChatEvent::TurnEnded { end } => {
                let over = matches!(end, TurnEnd::Finished);
                for agent in self.list.iter_mut().filter(|agent| !agent.goes_on(over)) {
                    let end = match end {
                        TurnEnd::Finished => TurnEnd::Finished,
                        _ => TurnEnd::Stopped,
                    };
                    agent.end(at, end);
                }
            }
            ChatEvent::HandedOver { from, .. } => {
                for agent in self.list.iter_mut().filter(|agent| agent.whose.is_none()) {
                    agent.whose = Some(from.clone());
                }
            }
            ChatEvent::WentBack { .. } => {
                self.list.retain(Subagent::in_background);
            }
            _ => {}
        }
    }

    fn started(&mut self, tool: &Tool, title: String, at: i64) {
        let known = self.find(&tool.id).is_some_and(|agent| agent.working);
        if !known {
            let mut agent = Subagent {
                call: tool.id.clone(),
                title: String::new(),
                whose: None,
                role: None,
                job: None,
                conversation: Conversation::beside(crate::i18n::translate("chat.agents.agent", "The agent")),
                turn: 0,
                seq: 0,
                asked: false,
                working: false,
                started_ms: at,
                ended_ms: None,
                ended: JobState::Done,
            };
            agent.begin(at);
            self.list.push(agent);
        }
        let role = input_text(tool, &["subagent_type", "agent_type"]).map(str::to_string);
        let prompt = input_text(tool, &["prompt", "message"]).map(str::to_string);
        let Some(agent) = self.find(&tool.id) else { return };
        if !title.is_empty() {
            agent.title = title;
        }
        agent.role = role.or(agent.role.take());
        if let Some(prompt) = prompt {
            agent.ask(&prompt, at);
        }
        if matches!(tool.status, ToolStatus::Done | ToolStatus::Failed) {
            agent.end(at, TurnEnd::Finished);
        }
    }

    fn job(&mut self, job: &Job, at: i64) {
        match self.jobs.iter_mut().find(|held| held.id == job.id) {
            Some(held) => *held = job.clone(),
            None => self.jobs.push(job.clone()),
        }
        if job.kind != JobKind::Agent {
            return;
        }
        // Woken by a message, its work may name that message's call instead.
        let same = |agent: &Subagent| agent.job.as_ref().is_some_and(|held| held.id == job.id);
        let at_call = |agent: &Subagent| job.call.as_deref() == Some(agent.call.as_str());
        let found = self.list.iter().rposition(at_call).or_else(|| self.list.iter().rposition(same));
        let Some(agent) = found.map(|found| &mut self.list[found]) else {
            return;
        };
        if agent.title.is_empty() {
            agent.title = job.title.clone();
        }
        agent.job = Some(job.clone());
        match job.state {
            JobState::Running => agent.begin(at),
            JobState::Done => agent.end(at, TurnEnd::Finished),
            JobState::Stopped => agent.end(at, TurnEnd::Stopped),
            JobState::Failed => {
                let reason = job.summary.clone().unwrap_or_default();
                agent.end(at, TurnEnd::Failed { reason });
            }
        }
    }
}

#[cfg(test)]
#[path = "subagents_tests.rs"]
mod tests;
