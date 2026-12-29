//! Which agents are offered: the ones the person switched on (Settings →
//! Agent) that are signed in on this computer. Being installed isn't enough.
//! A workspace's own agent row still has every installed one: a terminal asks
//! for its sign-in itself.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::workspace::PromptAgent;

/// The agents that said they aren't signed in, by command key. `None` until
/// first wanted; saved, so they don't show for a moment at the next start.
static OUT: Mutex<Option<BTreeSet<String>>> = Mutex::new(None);

fn file() -> PathBuf {
    dragent_paths::home().join("agents_signed_out.json")
}

fn out() -> MutexGuard<'static, Option<BTreeSet<String>>> {
    let mut out = OUT.lock().unwrap_or_else(PoisonError::into_inner);
    if out.is_none() {
        // Small, and read once.
        let saved = (!cfg!(test)).then(|| std::fs::read(file()).ok()).flatten();
        *out = Some(saved.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default());
    }
    out
}

/// The person switched it on, or it is on from the start.
pub(crate) fn is_on(agent: &str) -> bool {
    !crate::settings::AppSettings::global().agent.is_agent_disabled(agent)
}

/// Dragent's own agent, which needs no installing, when it can be chosen.
pub(crate) fn is_own(agent: PromptAgent) -> bool {
    agent == PromptAgent::Dragent && dragent_agent::autonomy::DRAGENT_OFFERED
}

/// Known not to be signed in on this computer.
pub(crate) fn is_out(agent: &str) -> bool {
    out().as_ref().is_some_and(|out| out.contains(agent))
}

pub(crate) fn offered(agent: &str) -> bool {
    is_on(agent) && !is_out(agent)
}

/// Those that aren't signed in on this computer.
pub(crate) fn all_out() -> HashSet<PromptAgent> {
    PromptAgent::ALL.into_iter().filter(|agent| is_out(agent.command_key())).collect()
}

/// `agent` was found signed in, or not. Whether that is news.
pub(crate) fn told(agent: &str, is_out: bool) -> bool {
    let mut known = out();
    let all = known.get_or_insert_with(BTreeSet::new);
    let news = if is_out { all.insert(agent.to_string()) } else { all.remove(agent) };
    if news && !cfg!(test) {
        let bytes = serde_json::to_vec_pretty(&*all);
        drop(known);
        crate::bg::detach(move || {
            if let Ok(bytes) = bytes {
                let _ = std::fs::write(file(), bytes);
            }
        });
    }
    news
}

pub(crate) fn switch(agent: &str, on: bool) {
    let mut settings = crate::settings::AppSettings::load();
    settings.agent.switch_agent(agent, on);
    settings.save();
}

/// Ask `agent` whether it is signed in with any of its accounts. Starts
/// programs: background threads only. Whether the answer is news.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn ask(agent: &str, again: bool) -> bool {
    use dragent_host::agent_accounts::Registry;
    if !dragent_acp::is_chat_agent(agent) {
        return false;
    }
    let profiles = Registry::load().map(|registry| registry.profiles).unwrap_or_default();
    let profiles = profiles.into_iter().filter(|profile| profile.provider == agent && profile.enabled);
    let mut accounts = std::iter::once(None).chain(profiles.map(|profile| Some(profile.id)));
    let out = accounts.all(|account| crate::chat::tab::known_signed_out(agent, account, again));
    told(agent, out)
}

/// The agents the person already uses, before they had to be switched on:
/// those stay on. Reads the disk: background threads only.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn carry_over() {
    let mut settings = crate::settings::AppSettings::load();
    if settings.agent.agents_carried_over {
        return;
    }
    let mut used = in_chats(&dragent_paths::home().join("chats"));
    used.extend(settings.agent.default_agent.clone());
    used.extend(settings.agent_model_favorites.iter().map(|favorite| favorite.agent.clone()));
    if let Ok(registry) = dragent_host::agent_accounts::Registry::load() {
        used.extend(registry.profiles.into_iter().filter(|profile| profile.enabled).map(|profile| profile.provider));
    }
    for agent in PromptAgent::ALL.into_iter().map(PromptAgent::command_key) {
        if used.contains(agent) && !settings.agent.disabled_agents.iter().any(|off| off == agent) {
            settings.agent.switch_agent(agent, true);
        }
    }
    settings.agent.agents_carried_over = true;
    settings.save();
}

/// The agents of the chats saved in `folder`.
#[cfg(not(target_family = "wasm"))]
fn in_chats(folder: &std::path::Path) -> BTreeSet<String> {
    let chats = std::fs::read_dir(folder).into_iter().flatten().flatten();
    chats
        .filter_map(|chat| {
            let bytes = std::fs::read(chat.path().join("chat.json")).ok()?;
            let saved: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
            let agent = saved.pointer("/chat/agent").or_else(|| saved.get("agent"))?;
            agent.as_str().map(str::to_string)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_that_is_signed_out_is_not_offered() {
        assert!(is_on("claude") && !is_on("droid"), "installed isn't enough");
        assert!(told("test-offer", true));
        assert!(!told("test-offer", true), "no news");
        assert!(is_out("test-offer") && !offered("test-offer"));
        assert!(told("test-offer", false));
        assert!(!is_out("test-offer"));
    }

    #[test]
    fn agents_in_saved_chats_are_found() {
        let folder = tempfile::tempdir().unwrap();
        for (name, text) in [("a", r#"{"chat":{"agent":"opencode"}}"#), ("b", r#"{"agent":"hermes"}"#), ("c", "{ no")] {
            std::fs::create_dir(folder.path().join(name)).unwrap();
            std::fs::write(folder.path().join(name).join("chat.json"), text).unwrap();
        }
        assert_eq!(in_chats(folder.path()), BTreeSet::from(["hermes".to_string(), "opencode".to_string()]));
        assert!(in_chats(&folder.path().join("none")).is_empty());
    }
}
