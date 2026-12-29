//! How each agent is offered to somebody who has never used one: by the plan
//! or account they already have.

use dragent_host::provider_accounts::{sign_in, Flow};

use crate::i18n::translate;
use crate::workspace::PromptAgent;

/// The ones most people already pay for, or can use for nothing.
pub(super) const FIRST: [PromptAgent; 3] = [PromptAgent::Claude, PromptAgent::Codex, PromptAgent::Antigravity];

const MORE: [PromptAgent; 9] = [
    PromptAgent::Cursor,
    PromptAgent::Copilot,
    PromptAgent::OpenCode,
    PromptAgent::Grok,
    PromptAgent::Kimi,
    PromptAgent::Amp,
    PromptAgent::Muse,
    PromptAgent::Auggie,
    PromptAgent::Autohand,
];

pub(crate) struct Offer {
    pub agent: PromptAgent,
    /// What the person has to bring.
    pub with: String,
}

/// Whether Dragent can install `agent` and sign in without a terminal.
pub(crate) fn alone(agent: PromptAgent) -> bool {
    agent.install_command().is_some()
        && (agent == PromptAgent::OpenCode
            || sign_in(agent.command_key()).is_some_and(|how| how.flow == Flow::Browser))
}

pub(super) fn offer(agent: PromptAgent) -> Offer {
    let with = match agent {
        PromptAgent::Claude => translate("agent-setup.with.claude", "Use your Claude plan"),
        PromptAgent::Codex => translate("agent-setup.with.codex", "Use your ChatGPT plan"),
        PromptAgent::Antigravity => translate("agent-setup.with.antigravity", "Use your Google account"),
        PromptAgent::Cursor => translate("agent-setup.with.cursor", "Use your Cursor plan"),
        PromptAgent::Copilot => translate("agent-setup.with.copilot", "Use your GitHub Copilot plan"),
        PromptAgent::OpenCode => translate("agent-setup.with.opencode", "Free models, no account needed"),
        PromptAgent::Grok => translate("agent-setup.with.grok", "Use your Grok account"),
        PromptAgent::Kimi => translate("agent-setup.with.kimi", "Use your Kimi account"),
        _ if alone(agent) => translate("agent-setup.with.other", "Use the account you have with it"),
        _ => translate("agent-setup.with.terminal", "Signs in inside its own terminal window"),
    };
    Offer { agent, with }
}

/// Those behind "More agents". `all`: also the ones that need a terminal.
pub(super) fn more(all: bool) -> Vec<PromptAgent> {
    let rest = PromptAgent::ALL.into_iter().filter(|agent| {
        all && *agent != PromptAgent::Dragent
            && agent.install_command().is_some()
            && !FIRST.contains(agent)
            && !MORE.contains(agent)
    });
    MORE.into_iter().filter(|agent| alone(*agent)).chain(rest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_starting_out_is_sent_to_a_terminal() {
        assert!(FIRST.into_iter().chain(more(false)).all(alone));
        assert_eq!(more(false).len(), MORE.len());
    }

    #[test]
    fn every_agent_that_can_be_installed_is_listed_once() {
        let mut listed: Vec<_> = FIRST.into_iter().chain(more(true)).map(PromptAgent::command_key).collect();
        let count = listed.len();
        listed.sort();
        listed.dedup();
        assert_eq!(listed.len(), count);
        assert!(listed.contains(&"cline") && !alone(PromptAgent::Cline));
    }
}
