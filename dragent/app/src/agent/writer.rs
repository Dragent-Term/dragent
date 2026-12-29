//! Who writes commit messages and pull request descriptions: the person's own
//! agent, never Dragent's. The one chosen in Settings → Version Control;
//! nobody chosen, the agent they use in that workspace, then the terminal's.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use dragent_host::chat_service::aside::{ask, Aside};
use dragent_host::chat_service::InstalledAgents;

use super::terminal_helper;
use crate::chat::tab::link::host_of;
use crate::settings::WriterChoice;
use crate::workspace::PromptAgent;

/// A large change takes a while to read.
const WAIT: Duration = Duration::from_secs(150);

/// The agent last used in each folder, the newest first.
static USED: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());

/// `used`: conversations' folders and agents, the newest first.
pub(crate) fn note_used(used: impl Iterator<Item = (PathBuf, String)>) {
    let mut seen = std::collections::HashSet::new();
    let used = used.filter(|(folder, _)| seen.insert(folder.clone())).collect();
    *USED.lock().unwrap_or_else(PoisonError::into_inner) = used;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Writer {
    pub agent: PromptAgent,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Nobody picked its model: a small one will do.
    quick: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    Ready(Writer),
    /// The one chosen can't now, and nobody stands in for it.
    NotReady(PromptAgent),
    /// No agent is signed in.
    Nobody,
}

impl Who {
    /// The agent whose icon stands for it.
    pub fn agent(&self) -> Option<PromptAgent> {
        match self {
            Who::Ready(writer) => Some(writer.agent),
            Who::NotReady(agent) => Some(*agent),
            Who::Nobody => None,
        }
    }

    /// Why it can't write; `None`: it can.
    pub fn refusal(&self) -> Option<String> {
        match self {
            Who::Ready(_) => None,
            Who::NotReady(agent) => Some(crate::i18n::translate_fmt(
                "agent.writer.not-ready",
                "{agent} isn't ready to write. Sign in to it and turn it on, or choose another agent in Settings → Version Control.",
                &[("agent", agent.label())],
            )),
            Who::Nobody => Some(crate::i18n::translate(
                "agent.writer.nobody",
                "No agent is ready to write. Sign in to one, such as Claude Code or Codex, and turn it on in Settings → Agent.",
            )),
        }
    }
}

/// Who writes about the changes in `folder`.
pub(crate) fn who(folder: &Path) -> Who {
    let settings = crate::settings::AppSettings::global();
    let terminal = settings.agent.terminal_agent.clone();
    let used = USED.lock().unwrap_or_else(PoisonError::into_inner);
    let used = used_in(folder, &used);
    let terminal = terminal.agent.map(|agent| (agent, terminal.model));
    pick(settings.git.writer.as_ref(), used, terminal, &terminal_helper::able().collect::<Vec<_>>())
}

fn pick(
    chosen: Option<&WriterChoice>,
    used: Option<&str>,
    terminal: Option<(String, Option<String>)>,
    able: &[PromptAgent],
) -> Who {
    let by_key = |key: &str, among: &[PromptAgent]| among.iter().copied().find(|agent| agent.command_key() == key);
    if let Some(chosen) = chosen {
        return match (by_key(&chosen.agent, able), by_key(&chosen.agent, &PromptAgent::ALL)) {
            (Some(agent), _) => Who::Ready(Writer {
                agent,
                model: chosen.model.clone(),
                effort: chosen.effort.clone(),
                quick: chosen.model.is_none() && chosen.effort.is_none(),
            }),
            (None, Some(agent)) => Who::NotReady(agent),
            (None, None) => Who::Nobody,
        };
    }
    let agent = used
        .and_then(|used| by_key(used, able))
        .or_else(|| by_key(&terminal.as_ref()?.0, able))
        .or_else(|| able.first().copied());
    let Some(agent) = agent else {
        return Who::Nobody;
    };
    let model = terminal.filter(|(key, _)| key == agent.command_key()).and_then(|(_, model)| model);
    Who::Ready(Writer { agent, model, effort: None, quick: true })
}

/// `agent`, for something short: with the model the terminal has for it.
pub(crate) fn small(agent: PromptAgent) -> Writer {
    let terminal = crate::settings::AppSettings::global().agent.terminal_agent.clone();
    let model = terminal.model.filter(|_| terminal.agent.as_deref() == Some(agent.command_key()));
    Writer { agent, model, effort: None, quick: true }
}

/// Of `used`: the very folder's, else the nearest around it, else the newest
/// inside it.
fn used_in<'a>(folder: &Path, used: &'a [(PathBuf, String)]) -> Option<&'a str> {
    let around = |held: &&(PathBuf, String)| folder.starts_with(&held.0);
    let inside = |held: &&(PathBuf, String)| held.0.starts_with(folder);
    let nearest = used.iter().filter(around).max_by_key(|held| held.0.components().count());
    nearest.or_else(|| used.iter().find(inside)).map(|(_, agent)| agent.as_str())
}

/// Have `writer` answer `question` about the changes in `folder`. The secrets
/// in it are hidden first. Starts the agent and waits: background threads only.
pub(crate) fn write(writer: &Writer, folder: &Path, question: &str) -> Result<String, String> {
    let agent = writer.agent.command_key();
    let account = host_of(folder).account(agent, folder).unwrap_or_else(|_| "system".to_string());
    let question = terminal_helper::masked(question, folder);
    let aside = Aside { wait: WAIT, ..aside_of(writer, &account, question) };
    ask(&InstalledAgents, &aside)
}

fn aside_of(writer: &Writer, account: &str, question: String) -> Aside {
    let agent = writer.agent.command_key();
    let quick = Aside::quick(agent, account, writer.model.clone(), question);
    if writer.quick {
        return quick;
    }
    let effort = crate::teams::efforts::to_start(agent, writer.model.as_deref(), writer.effort.as_deref());
    Aside { model: writer.model.clone(), effort, ..quick }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABLE: [PromptAgent; 3] = [PromptAgent::Claude, PromptAgent::Codex, PromptAgent::OpenCode];

    fn ready(who: Who) -> Writer {
        match who {
            Who::Ready(writer) => writer,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_chosen_agent_writes_or_nobody_does() {
        let choice = |agent: &str| WriterChoice { agent: agent.into(), model: Some("big".into()), effort: None };
        let who = pick(Some(&choice("codex")), Some("claude"), None, &ABLE);
        assert_eq!(who.refusal(), None);
        let aside = aside_of(&ready(who), "work", "?".into());
        assert_eq!((aside.agent.as_str(), aside.account.as_str(), aside.model.as_deref()), ("codex", "work", Some("big")));
        let away = pick(Some(&choice("gemini")), Some("claude"), None, &ABLE);
        assert_eq!(away, Who::NotReady(PromptAgent::Gemini), "no other stands in");
        assert!(away.refusal().unwrap().contains("Gemini"));
    }

    #[test]
    fn nobody_chosen_the_agent_in_use_writes() {
        let terminal = || Some(("opencode".to_string(), Some("savant".to_string())));
        assert_eq!(ready(pick(None, Some("codex"), terminal(), &ABLE)).agent, PromptAgent::Codex);
        // Used there, but signed out since.
        let writer = ready(pick(None, Some("gemini"), terminal(), &ABLE));
        assert_eq!((writer.agent, writer.model.as_deref()), (PromptAgent::OpenCode, Some("savant")));
        assert_eq!(aside_of(&writer, "system", "?".into()).effort.as_deref(), Some("low"));
        let writer = ready(pick(None, None, None, &ABLE));
        assert_eq!(writer.agent, PromptAgent::Claude);
        assert_eq!(aside_of(&writer, "system", "?".into()).model.as_deref(), Some("haiku"));
        assert_eq!(pick(None, Some("codex"), terminal(), &[]), Who::Nobody);
    }

    #[test]
    fn the_agent_of_the_nearest_folder_counts() {
        let used: Vec<(PathBuf, String)> = [
            ("/work/shop", "claude"),
            ("/work/shop/trees/totals", "codex"),
            ("/work/task/api", "gemini"),
        ]
        .map(|(folder, agent)| (folder.into(), agent.into()))
        .into();
        assert_eq!(used_in(Path::new("/work/shop/trees/totals"), &used), Some("codex"));
        assert_eq!(used_in(Path::new("/work/shop/trees/other"), &used), Some("claude"));
        assert_eq!(used_in(Path::new("/work/task"), &used), Some("gemini"));
        assert_eq!(used_in(Path::new("/work/shopping"), &used), None);
    }
}
