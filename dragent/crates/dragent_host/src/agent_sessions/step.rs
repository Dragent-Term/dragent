//! The step a terminal agent reported last. Kept beside its activity and not
//! in it: a new step is no new activity (nothing began or ended).

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::{directory, AgentActivity, HookEvent};
use crate::chat::{Tool, ToolStatus};
use crate::now::{Asking, Now};

const STEP: &str = "step.json";

#[derive(Serialize, Deserialize)]
struct Kept {
    generation: Uuid,
    conversation_id: String,
    step: Tool,
}

/// The tool a hook's report is about, when its agent says.
pub(super) fn in_report(report: &Value) -> Option<Tool> {
    let name = report.get("tool_name")?.as_str().filter(|name| !name.is_empty())?;
    let done = report.get("hook_event_name").and_then(Value::as_str) == Some("PostToolUse");
    let status = if done { ToolStatus::Done } else { ToolStatus::Running };
    Some(Now::reported(name, report.get("tool_input").unwrap_or(&Value::Null), status))
}

/// Best effort: without it the agent is simply "Working".
pub(super) fn keep(dir: &Path, generation: Uuid, event: &HookEvent) {
    let path = dir.join(STEP);
    let Some(step) = &event.step else {
        // A report without a tool: a new turn, or the end of one.
        let _ = fs::remove_file(path);
        return;
    };
    let kept = Kept {
        generation,
        conversation_id: event.session_id.clone(),
        step: step.clone(),
    };
    // Swapped in whole, but not forced to the disk as the records are: it is
    // out of date in seconds.
    let part = dir.join(format!("{}.tmp", Uuid::new_v4()));
    let written = serde_json::to_vec(&kept).is_ok_and(|bytes| write_private(&part, &bytes).is_ok());
    if !written || fs::rename(&part, &path).is_err() {
        let _ = fs::remove_file(part);
    }
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

/// What the agent with this `activity` is doing. Read on a worker.
pub fn now(pane: Uuid, activity: &AgentActivity) -> Now {
    now_in(&directory(pane), activity)
}

pub(crate) fn now_in(dir: &Path, activity: &AgentActivity) -> Now {
    let asks = match activity.event.as_str() {
        "Start" => false,
        "PermissionRequest" => true,
        _ => return Now::default(),
    };
    let kept = fs::read(dir.join(STEP)).ok().and_then(|bytes| serde_json::from_slice::<Kept>(&bytes).ok());
    let Some(kept) = kept.filter(|kept| {
        kept.generation == activity.generation && kept.conversation_id == activity.conversation_id
    }) else {
        return Now::default();
    };
    match asks {
        false => Now { step: Some(kept.step), asks: Vec::new() },
        // Answered in its terminal: a key pressed from elsewhere could meet
        // another prompt than the one that was read.
        true => {
            let ask = Asking { id: String::new(), tool: Some(kept.step), words: None, allow: None };
            Now { step: None, asks: vec![ask] }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(text: &str) -> HookEvent {
        HookEvent::parse(text).unwrap()
    }

    #[test]
    fn the_last_reported_step_is_what_it_does() {
        let dir = std::env::temp_dir().join(format!("dragent-step-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let generation = Uuid::new_v4();
        let activity = |event: &str| AgentActivity {
            generation,
            conversation_id: "talk".into(),
            event: event.into(),
            at_ms: 1,
        };
        assert_eq!(now_in(&dir, &activity("Start")), Now::default());

        let edit = r#"{"session_id":"talk","hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"/w/a.rs","new_string":"secret text"}}"#;
        keep(&dir, generation, &report(edit));
        let step = now_in(&dir, &activity("Start")).step.unwrap();
        assert_eq!((step.name.as_str(), step.status), ("Edit", ToolStatus::Running));
        let saved = fs::read_to_string(dir.join(STEP)).unwrap();
        assert!(!saved.contains("secret text"));

        // The same tool, asked about: never answered from outside.
        let asked = now_in(&dir, &activity("PermissionRequest"));
        assert_eq!((asked.step, asked.asks[0].allow.as_ref()), (None, None));
        assert_eq!(asked.asks[0].tool.as_ref().unwrap().name, "Edit");

        // Another launch, or a turn that ended: nothing.
        let other = AgentActivity { generation: Uuid::new_v4(), ..activity("Start") };
        assert_eq!(now_in(&dir, &other), Now::default());
        assert_eq!(now_in(&dir, &activity("Stop")), Now::default());

        keep(&dir, generation, &report(r#"{"session_id":"talk","hook_event_name":"UserPromptSubmit"}"#));
        assert_eq!(now_in(&dir, &activity("Start")), Now::default());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        fs::remove_dir(&dir).unwrap();
    }
}
