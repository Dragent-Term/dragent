//! Each agent's models as the agent itself reports them, so every model
//! picker (new workspace, coordination, the phone) offers what the person can
//! actually use: their OpenCode providers, their Codex account's models, and
//! so on, not a list fixed at build time.
//!
//! Asking is slow (it starts the agent), so it happens once per run in the
//! background, the first time an agent's models are wanted. Until the answer
//! is in, the last answer saved on disk is used, and before any answer the
//! bundled catalog. An agent that can't be asked keeps the catalog.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// (id, label) pairs, as the pickers use them.
pub(crate) type Models = Vec<(String, String)>;

#[derive(Default)]
struct State {
    /// Agent key → its models, from this run or the saved file.
    models: HashMap<String, Models>,
    /// `agent/model` → the model's variants (OpenCode's `low`…`max`), from
    /// this run or the saved file.
    variants: HashMap<String, Vec<String>>,
    /// Agents asked (or being asked) this run.
    asked: HashSet<String>,
    /// Those of them that are done, with an answer or without.
    answered: HashSet<String>,
    loaded: bool,
}

fn shared() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

fn cache_file() -> PathBuf {
    dragent_paths::home().join("agent_models.json")
}

fn variants_file() -> PathBuf {
    dragent_paths::home().join("agent_model_variants.json")
}

/// A model's variants (OpenCode's reasoning levels), when its agent listed
/// them. Asking happens with [`models`].
pub(crate) fn variants(key: &str, model: &str) -> Option<Vec<String>> {
    models(key);
    let state = shared().lock().ok()?;
    state
        .variants
        .get(&format!("{key}/{model}"))
        .cloned()
        .filter(|v| !v.is_empty())
}

/// Whether `key` said which levels its models take, `model` among them.
pub(crate) fn says_efforts(key: &str, model: &str) -> bool {
    let listed = |state: &State| state.models.get(key).is_some_and(|models| models.iter().any(|(id, _)| id == model));
    shared().lock().is_ok_and(|state| {
        let of_key = format!("{key}/");
        listed(&state) && state.variants.keys().any(|known| known.starts_with(&of_key))
    })
}

/// `key` is being asked right now.
pub(crate) fn asking(key: &str) -> bool {
    shared().lock().is_ok_and(|state| state.asked.contains(key) && !state.answered.contains(key))
}

/// The agent's own model list, when known. The first call in a run starts
/// asking the agent in the background.
pub(crate) fn models(key: &str) -> Option<Models> {
    if !can_ask(key) || cfg!(test) {
        return None;
    }
    let mut state = shared().lock().ok()?;
    if !state.loaded {
        state.loaded = true;
        if let Some(saved) = std::fs::read(cache_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HashMap<String, Models>>(&bytes).ok())
        {
            state.models = saved;
        }
        if let Some(saved) = std::fs::read(variants_file())
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HashMap<String, Vec<String>>>(&bytes).ok())
        {
            state.variants = saved;
        }
    }
    if state.asked.insert(key.to_string()) {
        let key = key.to_string();
        let _ = std::thread::Builder::new()
            .name(format!("{key}-models"))
            .spawn(move || {
                refresh(&key);
                if let Ok(mut state) = shared().lock() {
                    state.answered.insert(key);
                }
                super::model_news::tell();
            });
    }
    state.models.get(key).cloned()
}

/// Ask `key` for its models and keep them. Waits for it.
fn refresh(key: &str) {
    let (found, variants) = match key {
        "opencode" | "mimo" => match run(key, &["models", "--verbose"])
            .and_then(|text| parse_verbose_listing(&text))
        {
            Some((models, variants)) => (Some(models), Some(variants)),
            None => (ask(key), None),
        },
        _ => (ask(key), None),
    };
    let Some(found) = found.filter(|models| !models.is_empty()) else {
        return;
    };
    let Ok(mut state) = shared().lock() else {
        return;
    };
    state.models.insert(key.to_string(), found);
    if let Ok(bytes) = serde_json::to_vec_pretty(&state.models) {
        let _ = std::fs::write(cache_file(), bytes);
    }
    if let Some(variants) = variants {
        state
            .variants
            .retain(|model, _| !model.starts_with(&format!("{key}/")));
        for (model, list) in variants {
            state.variants.insert(format!("{key}/{model}"), list);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&state.variants) {
            let _ = std::fs::write(variants_file(), bytes);
        }
    }
    drop(state);
    super::model_news::tell();
    // Their list doesn't say which model they use by themselves.
    if matches!(key, "opencode" | "mimo") {
        ask_session(key);
    }
}

/// Agents that can list their models: by a `models` command, or by opening
/// a chat session (no message sent) and reading the model picker it reports.
/// Copilot and Qwen report no models that way (and Copilot records an empty
/// session), so they keep the catalog.
fn can_ask(key: &str) -> bool {
    matches!(
        key,
        "opencode" | "mimo" | "cursor-agent" | "claude" | "codex" | "gemini" | "agy"
    )
}

fn ask(key: &str) -> Option<Models> {
    match key {
        // With names: the chat switches OpenCode's model by typing its name
        // into OpenCode's own model list.
        "opencode" => run(key, &["models", "--verbose"])
            .and_then(|text| parse_verbose_provider_models(&text))
            .or_else(|| parse_provider_models(&run(key, &["models"])?)),
        "mimo" => parse_provider_models(&run(key, &["models"])?),
        "cursor-agent" => {
            let text = run(key, &["models"])?;
            if let Some(usual) = cursor_usual_model(&text) {
                super::usual_model::learn(key, &usual);
            }
            parse_cursor_models(&text)
        }
        // Opening a session would leave an empty conversation in its history.
        "agy" => {
            let (models, efforts) = parse_antigravity_models(&run(key, &["models"])?)?;
            // The one it recommends comes first; a chat tells which it uses.
            if super::usual_model::of(key).is_none() {
                super::usual_model::learn(key, &models[0].0);
            }
            learn_efforts(key, efforts, None);
            Some(models)
        }
        _ => ask_session(key),
    }
}

/// Run the agent's own command (as found on the person's PATH) and return
/// what it printed, when it succeeded.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let mut command = dragent_host::host_tools::command(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .current_dir(scratch_dir());
    let output = command.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Open a chat session in a scratch folder without sending anything, and
/// read the model picker the agent offers.
fn ask_session(key: &str) -> Option<Models> {
    let (_, program, _) = dragent_acp::driver_for(key)?;
    let command = dragent_host::host_tools::command(program);
    let path = PathBuf::from(command.get_program());
    let args: Vec<String> = command
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let env: Vec<(String, String)> = command
        .get_envs()
        .filter_map(|(k, v)| {
            Some((
                k.to_string_lossy().into_owned(),
                v?.to_string_lossy().into_owned(),
            ))
        })
        .collect();
    let dir = scratch_dir();
    let driver = dragent_acp::start(key, &path, &args, &dir, &env).ok()?;
    let options = driver.open(&dir, None).ok().map(|session| session.options);
    let (efforts, usual) = (driver.efforts(), driver.usual_model());
    driver.shutdown();
    let options = options?;
    learn_efforts(key, efforts, options.effort.as_ref());
    let picker = options.model;
    let current = picker.as_ref().map(|picker| picker.current.clone()).filter(|model| model != "default");
    if let Some(usual) = current.or(usual) {
        super::usual_model::learn(key, &usual);
    }
    // "Default" is one of the others: that one is named instead.
    Some(
        picker?
            .choices
            .into_iter()
            .filter(|choice| choice.id != "default")
            .map(|choice| (choice.id, choice.name))
            .collect(),
    )
}

/// Keep what the agent said its models take, and the one it has now.
fn learn_efforts(key: &str, all: Vec<dragent_acp::ModelEfforts>, now: Option<&dragent_acp::Picker>) {
    use super::efforts::{learn, Known};
    let mut said: Vec<(Option<String>, Known)> = all
        .into_iter()
        .map(|one| (Some(one.model), Known { levels: one.levels, usual: one.usual }))
        .collect();
    if let Some(picker) = now {
        let levels = picker.choices.iter().map(|level| level.id.clone());
        let levels = levels.filter(|level| level != "default").collect();
        said.push((None, Known { levels, usual: Some(picker.current.clone()) }));
    }
    learn(key, said);
}

/// A folder of our own for these runs, so nothing lands in a project.
fn scratch_dir() -> PathBuf {
    let dir = std::env::temp_dir().join("dragent-agent-models");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// `opencode models` / `mimo models`: one `provider/model` per line, mimo
/// adding ` — window …` details after the id.
fn parse_provider_models(text: &str) -> Option<Models> {
    let models: Models = text
        .lines()
        .filter_map(|line| {
            let id = line.split(" — ").next()?.trim();
            (id.contains('/') && !id.contains(' ')).then(|| (id.to_string(), id.to_string()))
        })
        .collect();
    (!models.is_empty()).then_some(models)
}

/// `opencode models --verbose`: each `provider/model` line followed by that
/// model's JSON (pretty-printed over several lines), whose `name` is what
/// OpenCode shows. A model without a name keeps its id.
fn parse_verbose_provider_models(text: &str) -> Option<Models> {
    parse_verbose_listing(text).map(|(models, _)| models)
}

/// [`parse_verbose_provider_models`] plus each model's variants (the keys
/// of its `variants` object, in OpenCode's order).
fn parse_verbose_listing(text: &str) -> Option<(Models, Vec<(String, Vec<String>)>)> {
    let mut models = Models::new();
    let mut variants = Vec::new();
    let mut id: Option<String> = None;
    let mut json = String::new();
    let mut depth = 0i32;
    for line in text.lines() {
        if depth == 0 {
            let trimmed = line.trim();
            if trimmed.starts_with('{') {
                json.clear();
            } else {
                if let Some(previous) = id.take() {
                    models.push((previous.clone(), previous));
                }
                let named = trimmed.split(" — ").next().unwrap_or(trimmed);
                if named.contains('/') && !named.contains(' ') {
                    id = Some(named.to_string());
                }
                continue;
            }
        }
        json.push_str(line);
        json.push('\n');
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if depth <= 0 {
            depth = 0;
            if let Some(model) = id.take() {
                let value = serde_json::from_str::<serde_json::Value>(&json).ok();
                let name = value
                    .as_ref()
                    .and_then(|value| value.get("name")?.as_str().map(str::to_string))
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| model.clone());
                // Keys come back sorted by name; show them by level.
                let mut list: Vec<String> = value
                    .as_ref()
                    .and_then(|value| {
                        value
                            .get("variants")?
                            .as_object()
                            .map(|v| v.keys().cloned().collect())
                    })
                    .unwrap_or_default();
                list.sort_by_key(|level| level_rank(level));
                if !list.is_empty() {
                    variants.push((model.clone(), list));
                }
                models.push((model, name));
            }
            json.clear();
        }
    }
    if let Some(last) = id {
        models.push((last.clone(), last));
    }
    (!models.is_empty()).then_some((models, variants))
}

/// Where a reasoning level sits, lowest first; unknown names after them.
fn level_rank(level: &str) -> usize {
    ["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        .iter()
        .position(|known| *known == level)
        .unwrap_or(usize::MAX)
}

/// `cursor-agent models`: `id - Label` lines under a heading, the current
/// one marked `(current, default)`.
fn parse_cursor_models(text: &str) -> Option<Models> {
    let models: Models = text
        .lines()
        .filter_map(|line| {
            let (id, label) = line.split_once(" - ")?;
            let id = id.trim();
            if id.is_empty() || id.contains(' ') {
                return None;
            }
            let label = label.split(" (").next().unwrap_or(label).trim();
            Some((id.to_string(), label.to_string()))
        })
        .collect();
    (!models.is_empty()).then_some(models)
}

/// The one of them it uses by itself: `id - Label (current, default)`.
fn cursor_usual_model(text: &str) -> Option<String> {
    let marked = |mark: &str| {
        let mut lines = text.lines().filter_map(|line| line.split_once(" - "));
        lines.find(|(_, label)| label.split_once(" (").is_some_and(|(_, marks)| marks.contains(mark)))
    };
    marked("current").or_else(|| marked("default")).map(|(id, _)| id.trim().to_string())
}

/// `agy models`: `id<tab>Name`, once for each effort it takes, named at the
/// end of both: `gemini-x-high<tab>Gemini X (High)`. The usual one is first.
fn parse_antigravity_models(text: &str) -> Option<(Models, Vec<dragent_acp::ModelEfforts>)> {
    const LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];
    let mut models = Models::new();
    let mut efforts: Vec<dragent_acp::ModelEfforts> = Vec::new();
    for (id, name) in text.lines().filter_map(|line| line.split_once('\t')) {
        let (id, name) = (id.trim(), name.trim());
        if id.is_empty() || id.contains(' ') {
            continue;
        }
        let split = id.rsplit_once('-').filter(|(_, level)| LEVELS.contains(level));
        let Some(((model, level), (name, _))) = split.zip(name.rsplit_once(" (")) else {
            models.push((id.to_string(), name.to_string()));
            continue;
        };
        if let Some(known) = efforts.iter_mut().find(|known| known.model == model) {
            known.levels.push(level.to_string());
            continue;
        }
        models.push((model.to_string(), name.to_string()));
        efforts.push(dragent_acp::ModelEfforts {
            model: model.to_string(),
            levels: vec![level.to_string()],
            usual: Some(level.to_string()),
        });
    }
    for known in &mut efforts {
        known.levels.sort_by_key(|level| LEVELS.iter().position(|one| one == level));
    }
    (!models.is_empty()).then_some((models, efforts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn antigravitys_models_are_named_once_with_the_efforts_they_take() {
        let text = "Fetching available models...\ngemini-x-high\tGemini X (High)\ngemini-x-xhigh\tGemini X (XHigh)\n\
                    gemini-x-low\tGemini X (Low)\nclaude-y\tClaude Y (Thinking)\n";
        let (models, efforts) = parse_antigravity_models(text).unwrap();
        let named = |id: &str, name: &str| (id.to_string(), name.to_string());
        assert_eq!(models, [named("gemini-x", "Gemini X"), named("claude-y", "Claude Y (Thinking)")]);
        assert_eq!(efforts.len(), 1);
        assert_eq!(efforts[0].levels, ["low", "high", "xhigh"]);
        assert_eq!(efforts[0].usual.as_deref(), Some("high"));
        assert!(parse_antigravity_models("Error: Please sign in to view available models.").is_none());
    }

    #[test]
    fn provider_lists_read_ids_and_drop_details() {
        let opencode = "openai/gpt-5.5\nopenrouter/anthropic/claude-sonnet-4.5\n\n";
        assert_eq!(
            parse_provider_models(opencode).unwrap(),
            vec![
                ("openai/gpt-5.5".into(), "openai/gpt-5.5".into()),
                (
                    "openrouter/anthropic/claude-sonnet-4.5".into(),
                    "openrouter/anthropic/claude-sonnet-4.5".into()
                ),
            ]
        );
        let mimo = "amazon-bedrock/amazon.nova-lite-v1:0 — window 300K, compacts at 270K\nnot a model line";
        assert_eq!(
            parse_provider_models(mimo).unwrap()[0].0,
            "amazon-bedrock/amazon.nova-lite-v1:0"
        );
        assert_eq!(parse_provider_models(mimo).unwrap().len(), 1);
        assert!(parse_provider_models("Error: not signed in").is_none());
    }

    #[test]
    fn opencode_verbose_list_reads_names() {
        let text = "opencode/big-pickle\n{\n  \"id\": \"big-pickle\",\n  \"api\": { \"id\": \"x\" },\n  \"name\": \"Big Pickle\"\n}\nanthropic/claude-x\n{\n  \"id\": \"claude-x\"\n}\nlocal/raw\n";
        assert_eq!(
            parse_verbose_provider_models(text).unwrap(),
            vec![
                ("opencode/big-pickle".into(), "Big Pickle".into()),
                ("anthropic/claude-x".into(), "anthropic/claude-x".into()),
                ("local/raw".into(), "local/raw".into()),
            ]
        );
        assert!(parse_verbose_provider_models("Error: nope").is_none());
        let detailed = "acme/m1 — window 1M, compacts at 944K\n{\n  \"name\": \"M1\"\n}\n";
        assert_eq!(parse_verbose_provider_models(detailed).unwrap(), vec![("acme/m1".into(), "M1".into())]);
        let with_variants = "opencode/fable\n{\n  \"name\": \"Fable\",\n  \"variants\": {\n    \"low\": {},\n    \"high\": { \"x\": 1 }\n  }\n}\n";
        let (models, variants) = parse_verbose_listing(with_variants).unwrap();
        assert_eq!(models, vec![("opencode/fable".into(), "Fable".into())]);
        assert_eq!(variants.len(), 1);
        assert_eq!(variants[0].0, "opencode/fable");
        assert_eq!(
            variants[0].1,
            vec!["low".to_string(), "high".to_string()],
            "by level, not by name"
        );
    }

    #[test]
    fn cursor_list_reads_ids_and_labels() {
        let text = "Available models\n\nauto - Auto (current, default)\ngpt-5.3-codex-low - Codex 5.3 Low\n";
        assert_eq!(
            parse_cursor_models(text).unwrap(),
            vec![
                ("auto".into(), "Auto".into()),
                ("gpt-5.3-codex-low".into(), "Codex 5.3 Low".into())
            ]
        );
        assert_eq!(cursor_usual_model(text).as_deref(), Some("auto"));
        assert_eq!(cursor_usual_model("a - A (new)"), None);
    }

    #[test]
    fn only_agents_that_can_list_are_asked() {
        assert!(
            can_ask("opencode") && can_ask("codex") && can_ask("claude") && can_ask("cursor-agent")
        );
        assert!(!can_ask("droid") && !can_ask("copilot"));
        // Tests never start agents.
        assert!(models("opencode").is_none());
    }
}

/// Asks the agents installed on this machine; run by hand:
/// `cargo test -p dragent --lib live_models::probe -- --ignored --nocapture`
#[cfg(test)]
#[test]
#[ignore]
fn probe() {
    for key in [
        "opencode",
        "mimo",
        "cursor-agent",
        "claude",
        "codex",
        "gemini",
        "agy",
    ] {
        let started = std::time::Instant::now();
        let found = ask(key);
        println!(
            "{key}: {} models in {:?}, first: {:?}",
            found.as_ref().map_or(0, Vec::len),
            started.elapsed(),
            found.as_ref().and_then(|m| m.first())
        );
        if matches!(key, "opencode" | "mimo") {
            ask_session(key);
        }
        let usual = super::usual_model::of(key);
        let levels = super::efforts::has_none(key, usual.as_deref());
        println!("{key}: uses {usual:?} by itself, no effort levels: {levels}");
    }
}
