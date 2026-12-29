//! How hard the agent picked for a new workspace will think.

use super::view::WorkspaceView;
use crate::teams::efforts;

impl WorkspaceView {
    /// The picked agent by its command, and the model it will use.
    fn prompt_agent_and_model(&self) -> (String, Option<&str>) {
        let agent = self.prompt_agent;
        let key = agent.cli().unwrap_or(agent.command_key()).to_string();
        (key, self.prompt_model.as_deref().or(self.prompt_lead_model.as_deref()))
    }

    /// The model it will use, picked or its own.
    pub(super) fn prompt_model_in_use(&self) -> Option<String> {
        let (agent, model) = self.prompt_agent_and_model();
        crate::teams::usual_model::in_use(&agent, model)
    }

    /// Its model is known to have no levels.
    pub(super) fn prompt_has_no_effort(&self) -> bool {
        let (agent, model) = self.prompt_agent_and_model();
        efforts::has_none(&agent, model)
    }

    /// The levels to pick from; empty when it has none.
    pub(super) fn prompt_effort_levels(&self) -> Vec<String> {
        let (agent, model) = self.prompt_agent_and_model();
        efforts::levels(&agent, model)
    }

    /// The level it will work at, picked or its own.
    pub(super) fn prompt_effort_in_use(&self) -> Option<String> {
        let (agent, model) = self.prompt_agent_and_model();
        efforts::in_use(&agent, model, self.prompt_effort.as_deref())
    }

    /// What a terminal has to tell it for that.
    pub(super) fn prompt_effort_to_start(&self) -> Option<String> {
        let (agent, model) = self.prompt_agent_and_model();
        efforts::to_start(&agent, model, self.prompt_effort.as_deref())
    }
}
