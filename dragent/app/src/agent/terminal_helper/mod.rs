//! The person's own agent, working where they are in the terminal.
//!
//! "Fix with agent" and what is typed after it go to a chat with the agent
//! chosen in Settings, run by the host like any other. The chat belongs to
//! the terminal tab and is kept out of the lists; what it does is shown on the
//! card above the command line. Its process starts when first needed and
//! the host stops it once it is quiet for a while.

use std::path::{Path, PathBuf};

use dragent_agent::autonomy::{TerminalAccess, TerminalAgentSettings};
use dragent_host::chat::Access;
use uuid::Uuid;

use crate::workspace::PromptAgent;

pub(crate) mod back;
mod reading;
pub(crate) mod secrets;
mod suggest;
mod turn;
pub(crate) mod typed;
#[cfg(test)]
mod turn_tests;
pub(crate) mod rules;
mod work;
#[cfg(test)]
mod work_tests;

pub(crate) use suggest::{suggest, Ask, Stop};
pub(crate) use turn::{answer, cancel, choose, forget, launch, rearrange, tell, tell_now, Note, Reply};
pub(crate) use work::{end_job, undo, work, News};

/// Who works in a terminal tab, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Helper {
    pub pane: Uuid,
    /// Where the terminal is.
    pub folder: PathBuf,
    /// By command key.
    pub agent: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub access: Access,
    /// Files that hold secrets are closed to it.
    pub secrets_closed: bool,
    /// Its questions reach nobody and are turned down: it only suggests.
    pub alone: bool,
    /// What was said before in this tab is another matter.
    pub anew: bool,
}

impl Helper {
    /// The agent's own name.
    pub fn name(&self) -> &'static str {
        name(&self.agent)
    }
}

pub(crate) fn name(agent: &str) -> &'static str {
    dragent_acp::agents::chat_agent(agent).map_or("The agent", |agent| agent.name)
}

fn settings() -> TerminalAgentSettings {
    crate::settings::AppSettings::global().agent.terminal_agent.clone()
}

/// Agents that can help in a terminal now: signed in, switched on, and able
/// to be a chat.
pub(crate) fn able() -> impl Iterator<Item = PromptAgent> {
    PromptAgent::ALL.into_iter().filter(|agent| {
        let key = agent.command_key();
        dragent_acp::agents::is_chat_agent(key) && crate::agent_offer::offered(key)
    })
}

/// The agent that helps in terminals: the one chosen, ready or not. Nobody
/// chose one: the first able.
pub(crate) fn agent() -> Option<PromptAgent> {
    let settings = settings();
    settings.enabled.then(|| chosen(settings.agent.as_deref(), able())).flatten()
}

/// Never another than `wanted`: what the terminal shows goes to nobody the
/// person didn't choose.
fn chosen(wanted: Option<&str>, mut able: impl Iterator<Item = PromptAgent>) -> Option<PromptAgent> {
    match wanted.and_then(|wanted| PromptAgent::ALL.into_iter().find(|agent| agent.command_key() == wanted)) {
        Some(agent) => Some(agent),
        None => able.next(),
    }
}

/// Who works in tab `pane` with its terminal in `folder`; why nobody does.
/// `read_only`: it may look and plan, whatever Settings allows.
pub(crate) fn of(pane: Uuid, folder: &Path, read_only: bool) -> Result<Helper, String> {
    let settings = settings();
    if !settings.enabled {
        return Err(crate::i18n::translate(
            "agent.helper.off",
            "Help in the terminal is off. Turn it on in Settings → Agent.",
        ));
    }
    let Some(agent) = chosen(settings.agent.as_deref(), able()) else {
        return Err(crate::i18n::translate(
            "agent.helper.no-agent",
            "No agent is ready to help. Sign in to one, such as Claude Code or Codex, and turn it on in Settings → Agent.",
        ));
    };
    let agent = agent.command_key().to_string();
    if !crate::agent_offer::offered(&agent) {
        return Err(crate::i18n::translate_fmt(
            "agent.helper.not-ready",
            "{agent} isn't ready to help. Sign in to it and turn it on, or choose another agent in Settings → Agent.",
            &[("agent", name(&agent))],
        ));
    }
    // The model and effort were chosen for that agent.
    let own = settings.agent.as_deref() == Some(agent.as_str());
    let access = match settings.access {
        _ if read_only => Access::Plan,
        TerminalAccess::ReadOnly => Access::Plan,
        // It asks for everything, and what may go on is let through here: an
        // agent's own idea of what is safe may take in deleting files.
        TerminalAccess::Ask | TerminalAccess::AcceptEdits | TerminalAccess::Risky => Access::Ask,
        TerminalAccess::Full => Access::Full,
    };
    let model = settings.model.filter(|_| own);
    let levels = crate::teams::efforts::levels(&agent, model.as_deref());
    let effort = settings.effort.filter(|level| own && levels.contains(level));
    Ok(Helper {
        pane,
        folder: folder.to_path_buf(),
        access: access.for_agent(&agent),
        agent,
        model,
        effort,
        secrets_closed: settings.close_secrets,
        alone: read_only,
        anew: false,
    })
}

/// What the agent `agent` may do unasked, as Settings has it: the nearest
/// level that agent can be held to.
pub(crate) fn access_of(agent: &str) -> TerminalAccess {
    let wanted = settings().access;
    match offers(agent).contains(&wanted) {
        true => wanted,
        false => TerminalAccess::Full,
    }
}

/// The levels `agent` can be held to.
pub(crate) fn offers(agent: &str) -> Vec<TerminalAccess> {
    use TerminalAccess::*;
    let kept = |access: &TerminalAccess| match access {
        // Held to it by never being let loose: what it suggests is written here.
        ReadOnly | Full => true,
        Ask => Access::Ask.kept_by(agent),
        AcceptEdits | Risky => Access::AcceptEdits.kept_by(agent),
    };
    [ReadOnly, Ask, AcceptEdits, Risky, Full].into_iter().filter(kept).collect()
}

/// A command that went wrong, as the terminal shows it.
#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub command: String,
    pub folder: PathBuf,
    pub exit_code: Option<i32>,
    pub output: String,
    /// What an earlier look at it found.
    pub found: Option<String>,
    /// The person asked to have it put right, in so few words that the agent
    /// is told what that means.
    pub fix: bool,
}

impl Failure {
    pub fn of(block: &dragent_agent::block::BlockContextSnapshot, found: Option<String>, fix: bool) -> Self {
        Self {
            command: block.command.clone(),
            folder: block.cwd.clone(),
            exit_code: block.exit_code,
            output: block.output_text.clone(),
            found,
            fix,
        }
    }
}

/// The most of a command's output an agent is told; its end says the most.
const MAX_OUTPUT: usize = 24 * 1024;

/// What the agent is told beside the person's words, with the secrets taken
/// out when Settings says so. Reads the disk: background threads only.
pub(crate) fn told(failures: &[Failure]) -> Told {
    if failures.is_empty() {
        return Told::default();
    }
    let known = settings().protect_secrets.then(|| {
        let mut known = Vec::new();
        for failure in failures {
            known.extend(secrets::known_in(&failure.folder));
        }
        known
    });
    told_with(failures, known.as_deref())
}

/// `words` highlighted in the terminal, which is in `folder`, without the
/// secrets in them. Reads the project's: background threads only.
pub(crate) fn masked(words: &str, folder: &Path) -> String {
    match settings().protect_secrets {
        true => secrets::mask(words, &secrets::known_in(folder)).text,
        false => words.to_string(),
    }
}

/// `known`: the project's own secrets; `None`: hide nothing.
fn told_with(failures: &[Failure], known: Option<&[secrets::Known]>) -> Told {
    let mut text = String::new();
    let mut hidden = 0;
    for failure in failures {
        let command = match known {
            Some(_) => {
                let (command, found) = typed::hide(&failure.command);
                hidden += found;
                command
            }
            None => failure.command.clone(),
        };
        let mut from = failure.output.len().saturating_sub(MAX_OUTPUT);
        while !failure.output.is_char_boundary(from) {
            from += 1;
        }
        let cut = if from > 0 { "(its end)" } else { "" };
        let code = failure.exit_code.map(|code| format!("\nExit code: {code}")).unwrap_or_default();
        text += &format!(
            "Command: {}\nFolder: {}{code}\nOutput {cut}:\n````\n{}\n````\n",
            command,
            failure.folder.display(),
            failure.output[from..].trim_end(),
        );
        if let Some(found) = &failure.found {
            text += &format!("An earlier look at it found: {found}\n");
        }
    }
    if failures.iter().any(|failure| failure.fix) {
        text += "\nIt failed. Find out why, put it right, run it again to check, and say in a few words what you did.\n";
    }
    match known {
        Some(known) => {
            let masked = secrets::mask(&text, known);
            Told { text: masked.text, hidden: hidden + masked.hidden }
        }
        None => Told { text, hidden: 0 },
    }
}

/// See [`told`]. It travels to the turn as the launch request's `system`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Told {
    pub text: String,
    /// How many secrets were taken out.
    pub hidden: usize,
}

/// Ends it, before anything the engine adds of its own.
const END: char = '\u{1e}';

impl Told {
    pub fn packed(&self) -> String {
        format!("{}{END}", serde_json::to_string(self).unwrap_or_default())
    }

    fn unpacked(system: &str) -> Self {
        let own = system.split(END).next().unwrap_or_default();
        serde_json::from_str(own).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_agent_helps_and_never_another() {
        let able = || [PromptAgent::Claude, PromptAgent::Codex].into_iter();
        assert_eq!(chosen(Some("codex"), able()), Some(PromptAgent::Codex));
        assert_eq!(chosen(Some("opencode"), able()), Some(PromptAgent::OpenCode), "not ready is said, not worked around");
        assert_eq!(chosen(None, able()), Some(PromptAgent::Claude));
        assert_eq!(chosen(None, std::iter::empty()), None);
    }

    #[test]
    fn the_agent_is_told_the_end_of_the_output_without_its_secrets() {
        let failure = Failure {
            command: "curl -u me:hunter2 https://x.dev".into(), // made up; gitleaks:allow
            folder: "/work".into(),
            exit_code: Some(22),
            output: format!("{}\nerror: 401", "é".repeat(MAX_OUTPUT)),
            found: None,
            fix: true,
        };
        let told = told_with(&[failure.clone()], Some(&[]));
        assert!(told.text.contains("me:[hidden password]") && !told.text.contains("hunter2"));
        assert!(told.text.contains("error: 401") && told.text.contains("(its end)"));
        assert!(told.text.contains("put it right"));
        assert!(told.text.len() < MAX_OUTPUT + 500);
        assert_eq!(told.hidden, 1);
        let open = told_with(&[failure], None);
        assert!(open.text.contains("hunter2") && open.hidden == 0);
        assert_eq!(Told::unpacked(&format!("{}\n\nmore", told.packed())), told);
        assert_eq!(Told::unpacked("nothing of ours"), Told::default());
    }
}
