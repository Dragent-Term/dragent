//! Subagents and background work, as Claude Code's `system` messages tell of
//! them (`task_started`, `task_progress`, `task_updated`,
//! `task_notification`, `background_tasks_changed`).

use serde_json::Value;

use super::tools::text;
use crate::jobs::{JobKind, JobPatch, JobState, Member, Phase};
use crate::update::Update;

fn state(status: &str) -> Option<JobState> {
    Some(match status {
        "completed" => JobState::Done,
        "failed" => JobState::Failed,
        "killed" | "stopped" => JobState::Stopped,
        "running" | "pending" => JobState::Running,
        _ => return None,
    })
}

/// What a `system` message says about it, if anything.
pub(super) fn news(message: &Value) -> Option<Update> {
    let field = |key: &str| text(message, key).filter(|t| !t.is_empty());
    let number = |pointer: &str| message.pointer(pointer).and_then(Value::as_u64);
    let patch = JobPatch {
        id: field("task_id"),
        call: field("tool_use_id"),
        ..JobPatch::default()
    };
    Some(Update::Job(match text(message, "subtype")?.as_str() {
        "task_started" => {
            // Its own housekeeping (a dream, a speculative run) isn't shown.
            if message.get("skip_transcript").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let kind = match field("task_type").as_deref() {
                Some("local_agent" | "remote_agent" | "in_process_teammate") => JobKind::Agent,
                Some("local_bash") => JobKind::Command,
                Some("local_workflow") => JobKind::Workflow,
                _ => JobKind::Other,
            };
            JobPatch {
                kind: Some(kind),
                title: field("description"),
                role: field("subagent_type").or_else(|| field("workflow_name")),
                background: message.get("is_backgrounded").and_then(Value::as_bool),
                state: Some(JobState::Running),
                ..patch
            }
        }
        "task_progress" => JobPatch {
            doing: field("description"),
            tokens: number("/usage/total_tokens"),
            steps: number("/usage/tool_uses"),
            phases: message.get("workflow_progress").and_then(Value::as_array).and_then(|all| phases(all)),
            ..patch
        },
        "task_updated" => JobPatch {
            state: message.pointer("/patch/status").and_then(Value::as_str).and_then(state),
            background: message.pointer("/patch/is_backgrounded").and_then(Value::as_bool),
            title: message.pointer("/patch/description").and_then(Value::as_str).map(str::to_string),
            ..patch
        },
        "task_notification" => JobPatch {
            state: field("status").as_deref().and_then(state).or(Some(JobState::Done)),
            summary: field("summary"),
            tokens: number("/usage/total_tokens"),
            steps: number("/usage/tool_uses"),
            ..patch
        },
        "background_tasks_changed" => {
            let running = message.get("tasks").and_then(Value::as_array)?;
            return Some(Update::BackgroundNow(running.iter().filter_map(|t| text(t, "task_id")).collect()));
        }
        "compact_boundary" => return Some(Update::Compacted),
        _ => return None,
    }))
}

/// How much of an agent's answer is kept: every bit of progress tells all of
/// them again.
const SAID: usize = 160;

/// A workflow's stages in order, its agents under them.
fn phases(all: &[Value]) -> Option<Vec<Phase>> {
    let number = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_u64);
    let mut found: Vec<(u64, Phase)> = Vec::new();
    let mut at = |index: u64, title: Option<String>| -> usize {
        let at = found.iter().position(|(held, _)| *held == index).unwrap_or_else(|| {
            found.push((index, Phase::default()));
            found.len() - 1
        });
        if let Some(title) = title.filter(|title| !title.is_empty()) {
            found[at].1.title = title;
        }
        at
    };
    let mut members = Vec::new();
    for entry in all {
        match text(entry, "type").as_deref() {
            Some("workflow_phase") => {
                at(number(entry, "index").unwrap_or(0), text(entry, "title"));
            }
            Some("workflow_agent") => {
                let stage = at(number(entry, "phaseIndex").unwrap_or(0), text(entry, "phaseTitle"));
                let started = entry.get("startedAt").is_some_and(|at| !at.is_null());
                let state = match text(entry, "state").as_deref() {
                    Some("done" | "completed") => Some(JobState::Done),
                    Some("error" | "failed") => Some(JobState::Failed),
                    Some("queued") => None,
                    Some("start") if !started => None,
                    _ => Some(JobState::Running),
                };
                let said = text(entry, "resultPreview").filter(|said| !said.trim().is_empty());
                let member = Member {
                    name: text(entry, "label").unwrap_or_default(),
                    state,
                    model: text(entry, "model").map(|id| model_name(id.split('[').next().unwrap_or(&id))),
                    tokens: number(entry, "tokens").unwrap_or(0),
                    said: said.map(|said| said.trim().chars().take(SAID).collect()),
                };
                members.push((stage, number(entry, "index").unwrap_or(u64::MAX), member));
            }
            _ => {}
        }
    }
    members.sort_by_key(|(_, index, _)| *index);
    for (stage, _, member) in members {
        found[stage].1.agents.push(member);
    }
    found.sort_by_key(|(index, _)| *index);
    (!found.is_empty()).then(|| found.into_iter().map(|(_, phase)| phase).collect())
}

/// "claude-haiku-5-5-20260201" as the chat names it: "Haiku 5.5".
pub(super) fn model_name(id: &str) -> String {
    let rest = id.strip_prefix("claude-").unwrap_or(id);
    let mut words = rest.split('-').filter(|part| !(part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit())));
    let Some(family) = words.next() else { return id.to_string() };
    let version: Vec<&str> = words.collect();
    if rest == id || family.is_empty() || !version.iter().all(|v| v.bytes().all(|b| b.is_ascii_digit())) {
        return id.to_string();
    }
    let family = family[..1].to_uppercase() + &family[1..];
    format!("{family} {}", version.join(".")).trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_background_commands_life_reads_as_one_job() {
        let started = json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "t1", "description": "Wait", "is_backgrounded": true, "task_type": "local_bash"});
        let Some(Update::Job(job)) = news(&started) else { panic!() };
        assert_eq!((job.kind, job.background, job.state), (Some(JobKind::Command), Some(true), Some(JobState::Running)));
        let killed = json!({"subtype": "task_updated", "task_id": "b1", "patch": {"status": "killed"}});
        let Some(Update::Job(job)) = news(&killed) else { panic!() };
        assert_eq!((job.id.as_deref(), job.state, job.title), (Some("b1"), Some(JobState::Stopped), None));
        let left = json!({"subtype": "background_tasks_changed", "tasks": [{"task_id": "b2"}]});
        assert_eq!(news(&left), Some(Update::BackgroundNow(vec!["b2".into()])));
        assert_eq!(news(&json!({"subtype": "status", "status": "requesting"})), None);
    }

    #[test]
    fn a_workflow_tells_its_stages_and_who_works_in_them() {
        let started = json!({"subtype": "task_started", "task_id": "w", "task_type": "local_workflow", "workflow_name": "review", "description": "Review the change"});
        let Some(Update::Job(job)) = news(&started) else { panic!() };
        assert_eq!((job.kind, job.role.as_deref()), (Some(JobKind::Workflow), Some("review")));
        let progress = json!({"subtype": "task_progress", "task_id": "w", "description": "Find: two", "workflow_progress": [
            {"type": "workflow_phase", "index": 2, "title": "Check"},
            {"type": "workflow_phase", "index": 1, "title": "Find"},
            {"type": "workflow_agent", "index": 2, "label": "two", "phaseIndex": 1, "state": "start", "startedAt": 5},
            {"type": "workflow_agent", "index": 1, "label": "one", "phaseIndex": 1, "state": "done", "model": "claude-haiku-5-5[1m]", "tokens": 40, "resultPreview": "Fine"},
            {"type": "workflow_agent", "index": 3, "label": "three", "phaseIndex": 2, "state": "start"},
        ]});
        let Some(Update::Job(job)) = news(&progress) else { panic!() };
        let phases = job.phases.unwrap();
        assert_eq!(phases.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Find", "Check"]);
        let [one, two] = &phases[0].agents[..] else { panic!() };
        assert_eq!((one.name.as_str(), one.state, one.model.as_deref()), ("one", Some(JobState::Done), Some("Haiku 5.5")));
        assert_eq!((two.name.as_str(), two.state), ("two", Some(JobState::Running)));
        assert_eq!(phases[1].agents[0].state, None, "not begun yet");
        // Progress that leaves the stages out says nothing about them.
        let bare = json!({"subtype": "task_progress", "task_id": "w", "description": "Find"});
        let Some(Update::Job(job)) = news(&bare) else { panic!() };
        assert_eq!(job.phases, None);
    }

    #[test]
    fn models_read_as_people_say_them() {
        assert_eq!(model_name("claude-haiku-5-5"), "Haiku 5.5");
        assert_eq!(model_name("claude-opus-4-1-20250805"), "Opus 4.1");
        assert_eq!(model_name("glm-4.6"), "glm-4.6");
    }
}
