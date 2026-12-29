//! How hard each agent can think, per model, and the level it works at when
//! nobody chose one. Every picker shows a real level, never "the default".
//!
//! Agents say so themselves: some of all their models at once (asked with the
//! model list, see [`super::live_models`]), the others of the model a chat
//! has, once one ran. Until then a fixed list per agent stands in. Answers
//! are saved, so they are there at the next start.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

/// What one model takes. Empty levels: none at all.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Known {
    pub levels: Vec<String>,
    pub usual: Option<String>,
}

/// By `agent/model`; `agent/` is the model it uses when none is chosen.
type All = BTreeMap<String, Known>;

static KNOWN: Mutex<Option<All>> = Mutex::new(None);

fn file() -> PathBuf {
    dragent_paths::home().join("agent_efforts.json")
}

fn known() -> MutexGuard<'static, Option<All>> {
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if known.is_none() {
        // Small, and read once.
        let saved = (!cfg!(test)).then(|| std::fs::read(file()).ok()).flatten();
        *known = Some(saved.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default());
    }
    known
}

fn name(agent: &str, model: Option<&str>) -> String {
    let model = model.filter(|model| *model != "default").unwrap_or_default();
    format!("{agent}/{model}")
}

/// `agent` said what its models take. A model without a usual level keeps the
/// one known before.
pub(crate) fn learn(agent: &str, said: Vec<(Option<String>, Known)>) {
    let mut known = known();
    let all = known.get_or_insert_with(All::new);
    let mut news = false;
    for (model, mut now) in said {
        let name = name(agent, model.as_deref());
        let before = all.get(&name);
        now.usual = now
            .usual
            .or_else(|| before.and_then(|before| before.usual.clone()))
            .filter(|usual| now.levels.contains(usual));
        if before != Some(&now) {
            all.insert(name, now);
            news = true;
        }
    }
    if !news {
        return;
    }
    super::model_news::tell();
    if cfg!(test) {
        return;
    }
    let bytes = serde_json::to_vec_pretty(&*all);
    drop(known);
    crate::bg::detach(move || {
        if let Ok(bytes) = bytes {
            let _ = std::fs::write(file(), bytes);
        }
    });
}

/// What is known of `model`; of the agent's own one when it is `None`.
fn said(agent: &str, model: Option<&str>) -> Option<Known> {
    let own = super::usual_model::in_use(agent, model);
    let known = known();
    let all = known.as_ref()?;
    let one = |model: Option<&str>| all.get(&name(agent, model)).cloned();
    match model.filter(|model| !model.is_empty() && *model != "default") {
        Some(model) => one(Some(model)),
        None => own.and_then(|own| one(Some(&own))).or_else(|| one(None)),
    }
}

/// The model in use is known, and to have no levels.
pub(crate) fn has_none(agent: &str, model: Option<&str>) -> bool {
    let Some(model) = super::usual_model::in_use(agent, model) else { return false };
    levels(agent, Some(&model)).is_empty()
        && (said(agent, Some(&model)).is_some() || super::live_models::says_efforts(agent, &model))
}

fn list(levels: &[&str]) -> Vec<String> {
    levels.iter().map(|level| level.to_string()).collect()
}

/// The levels `agent` takes with `model`, lowest first. Empty when it has
/// none, or when it isn't known to have any.
pub(crate) fn levels(agent: &str, model: Option<&str>) -> Vec<String> {
    let model = model.filter(|model| !model.is_empty());
    if agent == "dragent" {
        return list(&["low", "medium", "high"]);
    }
    // The first call in a run has the agent asked, in the background.
    super::live_models::models(agent);
    // Asked with the list of models, so newer than what a chat said once.
    let own = super::usual_model::in_use(agent, model);
    if let Some(variants) = own.and_then(|model| super::live_models::variants(agent, &model)) {
        return variants;
    }
    if let Some(said) = said(agent, model) {
        return said.levels;
    }
    match agent {
        "claude" => crate::terminal::view::terminal_cli_chat::known_efforts("claude")
            .unwrap_or_default()
            .into_iter()
            .map(|choice| choice.id)
            .collect(),
        "codex" | "copilot" => {
            list(crate::terminal::view::agent_launch_choices::effort_levels(agent).unwrap_or(&[]))
        }
        _ => Vec::new(),
    }
}

/// The level the agent itself said it works at.
pub(crate) fn usual(agent: &str, model: Option<&str>) -> Option<String> {
    if agent == "dragent" {
        let set = crate::settings::AppSettings::global().selected_effort;
        return set.wire_value().map(str::to_string);
    }
    said(agent, model.filter(|model| !model.is_empty()))?.usual
}

/// The level that is in use: the one `chosen`, when `levels` has it, else the
/// agent's `usual` one, else a middling one. `None` only without levels.
pub(crate) fn settle(levels: &[String], chosen: Option<&str>, usual: Option<&str>) -> Option<String> {
    let has = |level: &str| levels.iter().find(|known| *known == level).cloned();
    chosen
        .and_then(has)
        .or_else(|| usual.and_then(has))
        .or_else(|| has("medium"))
        .or_else(|| has("high"))
        .or_else(|| levels.get(levels.len() / 2).cloned())
}

/// The level `agent` works at with `model`, `chosen` being what the person
/// picked.
pub(crate) fn in_use(agent: &str, model: Option<&str>, chosen: Option<&str>) -> Option<String> {
    settle(&levels(agent, model), chosen, usual(agent, model).as_deref())
}

/// What to start `agent` with in a terminal so it works at [`in_use`]. `None`
/// when it does so by itself.
pub(crate) fn to_start(agent: &str, model: Option<&str>, chosen: Option<&str>) -> Option<String> {
    let level = in_use(agent, model, chosen)?;
    let itself = usual(agent, model).as_ref() == Some(&level);
    (!itself || chosen == Some(level.as_str())).then_some(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn takes(levels: &[&str], usual: Option<&str>) -> Known {
        Known { levels: list(levels), usual: usual.map(str::to_string) }
    }

    #[test]
    fn a_level_is_always_a_real_one() {
        let all = list(&["low", "medium", "high"]);
        assert_eq!(settle(&all, Some("high"), Some("low")).as_deref(), Some("high"));
        assert_eq!(settle(&all, None, Some("low")).as_deref(), Some("low"));
        // One that this model doesn't have is not shown as if it had.
        assert_eq!(settle(&all, Some("max"), None).as_deref(), Some("medium"));
        assert_eq!(settle(&list(&["none", "high"]), None, None).as_deref(), Some("high"));
        assert_eq!(settle(&list(&["max"]), None, None).as_deref(), Some("max"));
        assert_eq!(settle(&[], Some("high"), Some("high")), None);
        for agent in ["claude", "codex", "copilot", "dragent"] {
            assert!(in_use(agent, None, None).is_some_and(|level| !level.is_empty()), "{agent}");
            assert!(levels(agent, None).iter().all(|level| !level.is_empty()), "{agent}");
        }
        assert_eq!(in_use("gemini", None, Some("high")), None);
    }

    #[test]
    fn what_an_agent_said_of_a_model_counts() {
        learn(
            "test-agent",
            vec![
                (None, takes(&["low", "high"], Some("low"))),
                (Some("big".into()), takes(&["high", "max", "ultra"], Some("ultra"))),
                (Some("small".into()), takes(&[], None)),
            ],
        );
        assert_eq!(in_use("test-agent", None, None).as_deref(), Some("low"));
        assert_eq!(in_use("test-agent", Some(""), None).as_deref(), Some("low"));
        assert_eq!(in_use("test-agent", Some("big"), Some("low")).as_deref(), Some("ultra"));
        assert_eq!(in_use("test-agent", Some("small"), Some("low")), None);
        // Said again without its usual level, that one is still known.
        learn("test-agent", vec![(None, takes(&["low", "high"], None))]);
        assert_eq!(in_use("test-agent", None, None).as_deref(), Some("low"));
    }

    #[test]
    fn a_terminal_is_only_told_what_it_would_not_do_itself() {
        learn("test-starts", vec![(None, takes(&["low", "high"], Some("low"))), (Some("new".into()), takes(&["low", "medium"], None))]);
        assert_eq!(to_start("test-starts", None, None), None);
        assert_eq!(to_start("test-starts", None, Some("high")).as_deref(), Some("high"));
        assert_eq!(to_start("test-starts", None, Some("low")).as_deref(), Some("low"));
        assert_eq!(to_start("test-starts", Some("new"), None).as_deref(), Some("medium"));
    }
}
