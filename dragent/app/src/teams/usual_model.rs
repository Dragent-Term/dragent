//! The model an agent uses when nobody chose one, so every picker names a
//! real model, never "the default". Agents say so when their models are asked
//! for (see [`super::live_models`]) and when a chat runs; answers are saved.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// By the agent's command.
type All = BTreeMap<String, String>;

static KNOWN: Mutex<Option<All>> = Mutex::new(None);

fn file() -> PathBuf {
    dragent_paths::home().join("agent_usual_models.json")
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

fn key(agent: &str) -> &str {
    if agent == "cursor" { "cursor-agent" } else { agent }
}

/// `agent` said it uses `model`.
pub(crate) fn learn(agent: &str, model: &str) {
    if model.is_empty() || model == "default" {
        return;
    }
    let mut known = known();
    let before = known.get_or_insert_with(All::new).insert(key(agent).to_string(), model.to_string());
    if before.as_deref() == Some(model) {
        return;
    }
    super::model_news::tell();
    if cfg!(test) {
        return;
    }
    let bytes = serde_json::to_vec_pretty(&*known);
    drop(known);
    crate::bg::detach(move || {
        if let Ok(bytes) = bytes {
            let _ = std::fs::write(file(), bytes);
        }
    });
}

/// The model `agent` uses by itself, once it said so.
pub(crate) fn of(agent: &str) -> Option<String> {
    if agent == "dragent" {
        let model = crate::settings::AppSettings::global().selected_model.clone();
        return Some(model).filter(|model| !model.is_empty());
    }
    known().as_ref()?.get(key(agent)).cloned()
}

/// What stands where the model's name goes while it isn't known.
pub(crate) fn unknown(agent: &str, agent_name: &str) -> String {
    if super::live_models::asking(key(agent)) {
        return crate::i18n::translate("teams.models.loading", "Loading model…");
    }
    agent_name.to_string()
}

/// What that model is called.
pub(crate) fn name_of(agent: &str) -> Option<String> {
    name_of_choice(agent, None)
}

/// What the model in use is called: the one `chosen`, else the agent's own.
pub(crate) fn name_of_choice(agent: &str, chosen: Option<&str>) -> Option<String> {
    let model = in_use(agent, chosen)?;
    let known = super::models::choices_for_key(agent).into_iter().find(|(id, _)| *id == model);
    Some(known.map_or(model, |(_, name)| name))
}

/// The model in use: the one `chosen`, else the agent's own.
pub(crate) fn in_use(agent: &str, chosen: Option<&str>) -> Option<String> {
    let chosen = chosen.filter(|model| !model.is_empty() && *model != "default");
    chosen.map(str::to_string).or_else(|| of(agent))
}

/// `models` with the one `agent` uses by itself on top, in the list even when
/// the agent didn't list it.
pub(crate) fn first(agent: &str, mut models: Vec<(String, String)>) -> Vec<(String, String)> {
    let Some(usual) = of(agent) else { return models };
    let row = match models.iter().position(|(id, _)| *id == usual) {
        Some(at) => models.remove(at),
        // Nothing is known of its models: the list isn't there yet.
        None if models.is_empty() => return models,
        None => (usual.clone(), usual),
    };
    models.insert(0, row);
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agents_own_model_is_named_and_comes_first() {
        let rows = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), id.to_uppercase())).collect::<Vec<_>>();
        assert_eq!(in_use("test-usual", None), None);
        assert_eq!(first("test-usual", rows(&["a", "b"])), rows(&["a", "b"]));
        learn("test-usual", "default");
        assert_eq!(of("test-usual"), None);
        learn("test-usual", "b");
        assert_eq!(in_use("test-usual", Some("default")).as_deref(), Some("b"));
        assert_eq!(in_use("test-usual", Some("a")).as_deref(), Some("a"));
        assert_eq!(first("test-usual", rows(&["a", "b"])), rows(&["b", "a"]));
        assert_eq!(first("test-usual", rows(&["a"]))[0].0, "b");
        assert!(first("test-usual", Vec::new()).is_empty());
    }
}
