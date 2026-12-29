//! What the person last chose for a chat in each project: the agent, and
//! for each agent its model and effort. Access is never remembered: every
//! chat starts with full access until the person lowers it. Reading and writing the file
//! waits for the disk: background threads only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use dragent_host::chat::{Access, AgentCommand};
use serde::{Deserialize, Serialize};

const DEFAULT_AGENT: &str = "claude";

fn is_false(value: &bool) -> bool {
    !*value
}

/// `agent` takes messages into a running turn and has effort levels of its
/// own; the others speak a protocol with neither.
pub fn is_native(agent: &str) -> bool {
    dragent_acp::chat_agent(agent).is_some_and(|known| known.kind != dragent_acp::DriverKind::Acp)
}

/// What one agent is set to. Nothing chosen: the agent's own defaults, with
/// full access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub model: Option<String>,
    pub effort: Option<String>,
    #[serde(skip)]
    pub access: Access,
    /// Work faster, when the agent can.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fast: bool,
    /// Outside services the person doesn't want to be asked to sign in to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub no_sign_in: Vec<String>,
    /// The agent's `/` commands and skills, last known, for a new chat's menu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<AgentCommand>,
}

impl Default for Setup {
    fn default() -> Self {
        Setup {
            model: None,
            effort: None,
            access: Access::Full,
            fast: false,
            no_sign_in: Vec::new(),
            commands: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub agent: String,
    pub setups: BTreeMap<String, Setup>,
}

impl Default for Choices {
    fn default() -> Self {
        Choices {
            agent: DEFAULT_AGENT.to_string(),
            setups: BTreeMap::new(),
        }
    }
}

impl Choices {
    pub fn setup(&self) -> Setup {
        self.setups.get(&self.agent).cloned().unwrap_or_default()
    }

    pub fn change(&mut self, change: impl FnOnce(&mut Setup)) {
        change(self.setups.entry(self.agent.clone()).or_default());
    }

    fn checked(mut self) -> Self {
        if !dragent_acp::is_chat_agent(&self.agent) {
            self.agent = DEFAULT_AGENT.to_string();
        }
        self
    }
}

type File = BTreeMap<String, Choices>;

fn file() -> PathBuf {
    dragent_paths::home()
        .join("agent-chats")
        .join("choices.json")
}

/// Worktrees share their project's choices.
fn project(folder: &Path) -> String {
    if crate::workspace::home::is_home(folder) {
        return crate::workspace::home::folder().to_string_lossy().into_owned();
    }
    crate::workspace::project_naming::worktree_main_checkout(folder)
        .unwrap_or_else(|| folder.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// One writer at a time, or two tabs would drop each other's choices.
static WRITING: Mutex<()> = Mutex::new(());

pub fn load(folder: &Path) -> Choices {
    load_from(&file(), &project(folder))
}

/// `agent` was picked in `folder`'s project, set up as `change` leaves it.
/// Only that is written, so tabs open at once keep each other's choices.
pub fn choose(folder: &Path, agent: &str, change: impl FnOnce(&mut Setup)) {
    if let Err(error) = choose_in(&file(), &project(folder), agent, change) {
        log::warn!("[chat] couldn't remember the chat's choices: {error}");
    }
}

/// The commands `agent` offers in `folder`'s project, for a new chat's menu.
/// Nobody picked anything: the agent chosen last stays.
pub fn keep_commands(folder: &Path, agent: &str, commands: Vec<AgentCommand>) {
    let kept = change_in(&file(), &project(folder), |choices| {
        choices.setups.entry(agent.to_string()).or_default().commands = commands;
    });
    if let Err(error) = kept {
        log::warn!("[chat] couldn't remember the agent's commands: {error}");
    }
}

fn read(file: &Path) -> File {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn load_from(file: &Path, project: &str) -> Choices {
    read(file).remove(project).unwrap_or_default().checked()
}

fn choose_in(
    file: &Path,
    project: &str,
    agent: &str,
    change: impl FnOnce(&mut Setup),
) -> std::io::Result<()> {
    change_in(file, project, |choices| {
        choices.agent = agent.to_string();
        choices.change(change);
    })
}

fn change_in(file: &Path, project: &str, change: impl FnOnce(&mut Choices)) -> std::io::Result<()> {
    let _writing = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    let mut all = read(file);
    let before = all.get(project).cloned();
    let mut choices = before.clone().unwrap_or_default();
    change(&mut choices);
    if before.as_ref() == Some(&choices) {
        return Ok(());
    }
    all.insert(project.to_string(), choices);
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let fresh = file.with_extension("json.new");
    std::fs::write(&fresh, serde_json::to_vec_pretty(&all)?)?;
    std::fs::rename(fresh, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_remembers_what_was_chosen_and_always_starts_with_full_access() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("deep").join("choices.json");
        let first = load_from(&file, "/work/app");
        assert_eq!(first.agent, "claude");
        assert_eq!(first.setup().access, Access::Full);

        choose_in(&file, "/work/app", "claude", |setup| {
            setup.model = Some("opus".into())
        })
        .unwrap();
        choose_in(&file, "/work/app", "codex", |setup| {
            setup.effort = Some("high".into());
            setup.access = Access::Ask;
        })
        .unwrap();

        let mut again = load_from(&file, "/work/app");
        assert_eq!(again.agent, "codex");
        assert_eq!(again.setup().effort.as_deref(), Some("high"));
        // Lowered for one chat, not for the next.
        assert_eq!(again.setup().access, Access::Full);
        // Each agent keeps its own.
        again.agent = "claude".into();
        assert_eq!(again.setup().model.as_deref(), Some("opus"));
        // Learning an agent's commands picks nothing.
        let tidy = AgentCommand { name: "tidy".into(), ..Default::default() };
        change_in(&file, "/work/app", |choices| {
            choices.setups.entry("claude".into()).or_default().commands = vec![tidy];
        })
        .unwrap();
        let again = load_from(&file, "/work/app");
        assert_eq!(again.agent, "codex");
        assert_eq!(again.setups["claude"].commands.len(), 1);
        // Another project hasn't chosen anything.
        assert_eq!(load_from(&file, "/work/other"), Choices::default());
    }

    #[test]
    fn a_broken_file_or_unknown_agent_falls_back() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("choices.json");
        std::fs::write(&file, "{ not json").unwrap();
        assert_eq!(load_from(&file, "/work/app"), Choices::default());
        std::fs::write(&file, r#"{"/work/app":{"agent":"other","setups":{"claude":{"access":"ask","model":"opus"}}}}"#).unwrap();
        let old = load_from(&file, "/work/app");
        assert_eq!(old.agent, "claude");
        // Files from before access stopped being remembered.
        assert_eq!(old.setup().model.as_deref(), Some("opus"));
        assert_eq!(old.setup().access, Access::Full);
    }
}
