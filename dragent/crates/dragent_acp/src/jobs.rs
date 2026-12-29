//! Work an agent runs beside the conversation: subagents and commands left
//! running in the background.

use serde::{Deserialize, Serialize};

/// News of one: only what changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobPatch {
    /// The agent's own name for it; `None` when only the call is known.
    pub id: Option<String>,
    /// The tool call that started it.
    pub call: Option<String>,
    pub kind: Option<JobKind>,
    pub title: Option<String>,
    /// What it does right now.
    pub doing: Option<String>,
    /// The kind of subagent ("Explore").
    pub role: Option<String>,
    pub model: Option<String>,
    pub tokens: Option<u64>,
    pub steps: Option<u64>,
    /// The conversation goes on without waiting for it.
    pub background: Option<bool>,
    pub state: Option<JobState>,
    /// What it came to.
    pub summary: Option<String>,
    /// The stages of a workflow and the agents in them, all of them each time.
    pub phases: Option<Vec<Phase>>,
}

/// A stage of a workflow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase {
    pub title: String,
    pub agents: Vec<Member>,
}

/// One agent of a workflow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub name: String,
    /// `None` until it starts.
    pub state: Option<JobState>,
    pub model: Option<String>,
    pub tokens: u64,
    /// The start of what it answered.
    pub said: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Agent,
    Command,
    /// Several agents, run stage by stage.
    Workflow,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
    Stopped,
}
