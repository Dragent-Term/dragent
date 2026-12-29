//! The model and effort last picked for each agent on the creation screen,
//! so they are there again when the person comes back to that agent, also
//! after a restart.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::view::WorkspaceView;
use super::PromptAgent;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Picked {
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// By the agent's command key.
type All = BTreeMap<String, Picked>;

static PICKED: Mutex<Option<All>> = Mutex::new(None);

fn file() -> PathBuf {
    dragent_paths::home().join("agent_last_picks.json")
}

fn picked() -> MutexGuard<'static, Option<All>> {
    let mut picked = PICKED.lock().unwrap_or_else(PoisonError::into_inner);
    if picked.is_none() {
        // Small, and read once.
        let saved = (!cfg!(test)).then(|| std::fs::read(file()).ok()).flatten();
        *picked = Some(saved.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default());
    }
    picked
}

/// What was last picked for `agent`.
pub(crate) fn last(agent: PromptAgent) -> Picked {
    picked().as_ref().and_then(|all| all.get(agent.command_key()).cloned()).unwrap_or_default()
}

pub(crate) fn keep(agent: PromptAgent, pick: Picked) {
    let mut all = picked();
    let before = all.get_or_insert_with(All::new).insert(agent.command_key().to_string(), pick.clone());
    if before.as_ref() == Some(&pick) || cfg!(test) {
        return;
    }
    let bytes = serde_json::to_vec_pretty(&*all);
    drop(all);
    crate::bg::detach(move || {
        if let Ok(bytes) = bytes {
            let _ = std::fs::write(file(), bytes);
        }
    });
}

impl WorkspaceView {
    /// Turn the creation screen to `agent`, with what was last picked for it:
    /// another agent's model is never left behind.
    pub(crate) fn turn_prompt_to(&mut self, agent: PromptAgent) {
        if self.prompt_agent != agent {
            let last = last(agent);
            self.prompt_lead_model = last.model.clone();
            self.prompt_model = last.model;
            self.prompt_effort = last.effort;
        }
        self.prompt_agent = agent;
    }

    /// The person picked a model or an effort for the agent.
    pub(crate) fn keep_prompt_picks(&self) {
        let model = self.prompt_lead_model.clone().or_else(|| self.prompt_model.clone());
        keep(self.prompt_agent, Picked { model, effort: self.prompt_effort.clone() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_agent_keeps_its_own_last_pick() {
        let pick = Picked { model: Some("a/b".into()), effort: Some("high".into()) };
        keep(PromptAgent::Hermes, pick.clone());
        assert_eq!(last(PromptAgent::Hermes), pick);
        assert_eq!(last(PromptAgent::Cline), Picked::default());
    }
}
