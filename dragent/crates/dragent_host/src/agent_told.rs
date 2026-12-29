//! Telling an agent that runs in a terminal what the person has open, with
//! each message they send it: its own hook asks, and what the hook prints is
//! read by the agent and not shown to the person.

use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent_sessions::{apply_hook, directory, load, write_atomic, HookEvent};
use crate::open_now::Told;

const FILE: &str = "open-told.json";
/// What the OpenCode plugin asks with: it takes the words as they are.
pub(crate) const ASKED: &str = "OpenNow";

#[derive(Default, Serialize, Deserialize)]
struct Kept {
    conversation: String,
    told: Told,
}

/// Note what the agent did, and tell it what the person has open.
pub(crate) fn report(pane: Uuid, generation: Uuid, event: &HookEvent, by_ancestry: bool) -> Result<(), String> {
    let noted = match event.event.as_str() {
        ASKED => Ok(()),
        _ => apply_hook(pane, generation, event, by_ancestry),
    };
    if let Some(words) = answer(pane, generation, event) {
        println!("{words}");
    }
    noted
}

/// What to print for `event` of the agent in `pane`. Never fails the hook:
/// an agent that isn't told can still ask.
fn answer(pane: Uuid, generation: Uuid, event: &HookEvent) -> Option<String> {
    if event.subagent {
        return None;
    }
    let folder = directory(pane);
    if event.event == "SessionStart" {
        // Started, cleared or summed up: what it was told is gone.
        let _ = std::fs::remove_file(folder.join(FILE));
        return None;
    }
    let session = load(pane).filter(|session| session.generation == generation && session.active)?;
    let form = form(&session.provider, &event.event)?;
    let words = news(&folder, &event.session_id, &session.cwd)?;
    Some(match form {
        Form::Plain => words,
        Form::Hook => serde_json::json!({
            "hookSpecificOutput": {"hookEventName": event.event, "additionalContext": words}
        })
        .to_string(),
    })
}

#[derive(Debug, PartialEq)]
enum Form {
    Plain,
    Hook,
}

/// How this agent takes words from its hook; `None` for one that doesn't, or
/// for an event that isn't a message.
fn form(provider: &str, event: &str) -> Option<Form> {
    match (provider, event) {
        (_, ASKED) => Some(Form::Plain),
        ("claude" | "codex" | "droid", "UserPromptSubmit") => Some(Form::Hook),
        _ => None,
    }
}

fn news(folder: &Path, conversation: &str, cwd: &Path) -> Option<String> {
    let kept = std::fs::read(folder.join(FILE)).ok().and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok());
    let mut kept = kept.filter(|kept| kept.conversation == conversation).unwrap_or_default();
    let words = kept.told.news(cwd)?;
    kept.conversation = conversation.to_string();
    let bytes = serde_json::to_vec(&kept).ok()?;
    if let Err(error) = write_atomic(folder, FILE, &bytes) {
        log::info!("[agent-hooks] couldn't note what the agent was told: {error}");
    }
    Some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_agent_is_told_the_way_it_listens() {
        assert_eq!(form("claude", "UserPromptSubmit"), Some(Form::Hook));
        assert_eq!(form("codex", "UserPromptSubmit"), Some(Form::Hook));
        assert_eq!(form("claude", "PreToolUse"), None);
        assert_eq!(form("muse", "UserPromptSubmit"), None, "unknown whether it reads what is printed");
        assert_eq!(form("opencode", ASKED), Some(Form::Plain));
        assert_eq!(form("opencode", "UserPromptSubmit"), None);
    }

    #[test]
    fn a_conversation_is_told_once_and_a_new_one_again() {
        let (kept, project) = (crate::open_now::Held::new(), crate::open_now::Held::new());
        std::fs::create_dir(project.path().join(".git")).unwrap();
        let told = |conversation: &str| news(kept.path(), conversation, project.path());
        assert!(told("a").unwrap().contains("editor_open"));
        assert_eq!(told("a"), None);
        assert!(told("b").is_some());
    }
}
