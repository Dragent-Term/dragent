//! What a lead's own chat shows of its team.

use std::collections::HashMap;
use std::path::PathBuf;

use dragent_host::team::{Change, Message, MessageKind, Party, Task, TaskStatus, Team, TeamStatus, Verdict};

use super::{prompts, summary, WorkerState};
use crate::chat::workers::{Ask, Crew, Over, Standing, Worker};

/// What the worker on `task` does, in the words of the team's page.
fn doing(task: &Task, state: WorkerState) -> (String, Standing) {
    use crate::i18n::translate;
    match (task.status, state) {
        (TaskStatus::Done, _) => (came_back_with(task), Standing::Done),
        (TaskStatus::Cancelled, _) => (translate("teams.task.cancelled", "cancelled"), Standing::Stopped),
        (TaskStatus::Failed, _) => {
            let failed = translate("teams.task.failed", "failed");
            (task.reason.clone().filter(|why| !why.is_empty()).unwrap_or(failed), Standing::Failed)
        }
        (TaskStatus::NeedsDecision, _) => {
            (translate("teams.task.needs-decision", "needs decision"), Standing::Undecided)
        }
        (TaskStatus::Blocked, _) => (translate("teams.task.blocked", "blocked"), Standing::Quiet),
        (TaskStatus::Starting, _) => (translate("teams.task.starting", "starting"), Standing::Working),
        (_, WorkerState::NeedsApproval) => {
            (translate("teams.task.waiting-approval", "waiting for your approval"), Standing::NeedsYou)
        }
        (_, WorkerState::AsksLead) => (translate("teams.task.asks-lead", "asking the lead"), Standing::Working),
        (_, WorkerState::Idle) => (translate("teams.task.idle", "idle"), Standing::Quiet),
        (_, WorkerState::Working) => (translate("teams.task.working", "working"), Standing::Working),
        (_, WorkerState::Unknown) => (translate("teams.task.running", "running"), Standing::Working),
    }
}

/// A finished task's result in one plain line.
fn came_back_with(task: &Task) -> String {
    let Some(result) = &task.result else { return String::new() };
    if result.verdict == Some(Verdict::Changes) {
        return crate::i18n::translate("teams.task.asked-changes", "asked for changes");
    }
    summary::headline(&result.summary, task.branch.as_deref())
}

/// What the lead asked the person, oldest first, and whether each still waits.
fn asked_person(team: &Team) -> impl Iterator<Item = (&Message, bool)> {
    let last_said = team.messages.iter().filter(|said| said.from == Party::User).map(|said| said.id).max();
    team.messages
        .iter()
        .filter(|said| said.from == Party::Lead && said.to == Party::User)
        .filter(|said| matches!(said.kind, MessageKind::Question | MessageKind::NeedsUser))
        .map(move |said| (said, last_said.is_none_or(|last| last < said.id)))
}

fn at_work(team: &Team) -> bool {
    matches!(team.status, TeamStatus::Planning | TeamStatus::Running)
}

/// How a team that isn't at work any more ended, and when.
fn over(team: &Team) -> Option<Over> {
    if at_work(team) || team.tasks.is_empty() {
        return None;
    }
    let ended = team.events.iter().rev().find_map(|event| {
        matches!(&event.change, Change::Team { status } if *status == team.status).then_some(event.at_ms)
    });
    let last = || team.tasks.iter().filter_map(|task| task.finished_at_ms).max();
    Some(Over {
        team: team.id.clone(),
        said: summary::standing(team),
        at_ms: ended.or_else(last).unwrap_or(team.updated_at_ms),
    })
}

/// What waits for the person: `unread` messages, or the question they read
/// and haven't answered.
pub(super) fn waits(team: &Team, unread: usize) -> usize {
    let open = at_work(team) && asked_person(team).any(|(_, open)| open);
    unread.max(usize::from(open))
}

/// Whether the worker on `task` asks for something the person has to allow.
pub(super) fn asks_person(
    task: &Task,
    led: bool,
    now_ms: i64,
    report: impl Fn(&str) -> (WorkerState, i64),
) -> bool {
    let session = task.worker.as_ref().and_then(|worker| worker.pane.as_deref());
    let Some(session) = session.filter(|_| task.under_way()) else { return false };
    let (state, since) = report(session);
    prompts::seen(state, since, led, now_ms) == WorkerState::NeedsApproval
}

/// `report` says what a session last did, and when; `asked` what it asks to
/// do. `led`: the lead answers workers' prompts.
pub(super) fn of(
    team: &Team,
    led: bool,
    now_ms: i64,
    report: impl Fn(&str) -> (WorkerState, i64),
    asked: impl Fn(&str) -> Option<String>,
) -> Crew {
    let counted = team.tasks.iter().filter(|task| task.status != TaskStatus::Cancelled);
    let (mut done, mut total) = (0, 0);
    for task in counted {
        total += 1;
        done += usize::from(task.status == TaskStatus::Done);
    }
    let workers = team
        .tasks
        .iter()
        .filter_map(|task| {
            let session = task.worker.as_ref()?.pane.clone()?;
            let (state, since) = match task.under_way() {
                true => report(&session),
                false => (WorkerState::Unknown, 0),
            };
            let (doing, standing) = doing(task, prompts::seen(state, since, led, now_ms));
            Some(Worker {
                team: team.id.clone(),
                task: task.id.clone(),
                asks: (standing == Standing::NeedsYou).then(|| asked(&session)).flatten(),
                session,
                folder: task.workspace.as_ref().map(PathBuf::from),
                agent: task.agent.clone().unwrap_or_default(),
                title: task.title.clone(),
                doing,
                standing,
                started_ms: task.started_at_ms.unwrap_or(task.created_at_ms),
                ended_ms: (!task.under_way()).then(|| task.finished_at_ms.unwrap_or(task.updated_at_ms)),
            })
        })
        .collect();
    Crew {
        team: team.id.clone(),
        running: at_work(team),
        over: over(team),
        done,
        total,
        messages: team.unread(&Party::User),
        workers,
        asks: asked_person(team)
            .map(|(said, open)| Ask {
                id: said.id,
                text: said.body.clone(),
                choices: said.choices.clone(),
                at_ms: said.at_ms,
                open: open && at_work(team),
            })
            .collect(),
    }
}

/// By the lead's chat.
pub type Crews = HashMap<uuid::Uuid, Vec<Crew>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_waits_until_the_person_says_something() {
        let said = |id: u64, from: &str, to: &str, kind: &str| {
            serde_json::json!({"id": id, "from": from, "to": to, "kind": kind, "body": "Start it?", "at_ms": id,
                "read": true, "choices": ["Start", "Change the plan"]})
        };
        let team = |messages: Vec<serde_json::Value>, status: &str| -> Team {
            serde_json::from_value(serde_json::json!({
                "id": "team-1", "title": "T", "project_root": "/w/app", "status": status, "tasks": [], "events": [],
                "created_at_ms": 0, "updated_at_ms": 0, "messages": messages,
            }))
            .unwrap()
        };
        let open = |team: &Team| {
            let crew = of(team, true, 0, |_| (WorkerState::Unknown, 0), |_| None);
            crew.asks.into_iter().map(|ask| ask.open).collect::<Vec<_>>()
        };
        let plan = said(1, "lead", "user", "needs_user");
        let asked = team(vec![plan.clone(), said(2, "lead", "user", "note")], "planning");
        // Read, and still not answered.
        assert_eq!((open(&asked), waits(&asked, 0), waits(&asked, 3)), (vec![true], 1, 3));
        let answered = team(vec![plan.clone(), said(2, "user", "lead", "answer")], "running");
        assert_eq!((open(&answered), waits(&answered, 0)), (vec![false], 0));
        let over = team(vec![plan], "done");
        assert_eq!((open(&over), waits(&over, 0)), (vec![false], 0));
    }

    #[test]
    fn a_lead_sees_who_is_at_work_and_how_far_the_plan_is() {
        let task = |id: &str, status: &str| {
            serde_json::json!({
                "id": id, "title": format!("Do {id}"), "prompt": "", "kind": "work", "status": status,
                "agent": "codex", "worker": {"pane": id}, "created_at_ms": 0, "updated_at_ms": 9_000,
                "result": {"summary": "Invites work. More words."},
            })
        };
        let team: Team = serde_json::from_value(serde_json::json!({
            "id": "team-1", "title": "T", "project_root": "/w/app", "status": "running",
            "created_at_ms": 0, "updated_at_ms": 0, "messages": [], "events": [],
            "tasks": [task("t1", "done"), task("t2", "running"), task("t3", "running"), task("t4", "cancelled"),
                {"id": "t5", "title": "Do t5", "prompt": "", "kind": "work", "status": "pending", "created_at_ms": 0, "updated_at_ms": 0}],
        }))
        .unwrap();
        let report = |pane: &str| match pane {
            "t2" => (WorkerState::Working, 1_000),
            _ => (WorkerState::NeedsApproval, 1_000),
        };
        let shown = |now| {
            let crew = of(&team, true, now, report, |_| Some("cargo test".into()));
            assert_eq!((crew.done, crew.total), (1, 4));
            // Whoever worked stays listed, with what came of it.
            let first = &crew.workers[0];
            assert_eq!((first.standing, first.doing.as_str(), first.ended_ms), (Standing::Done, "Invites work.", Some(9_000)));
            assert_eq!(crew.workers.len(), 4);
            let asking = crew.workers.iter().filter(|worker| worker.asks.is_some()).count();
            assert_eq!(asking, usize::from(now > 100_000));
            crew.workers[1..3].to_vec().into_iter().map(|worker| (worker.title, worker.standing)).collect::<Vec<_>>()
        };
        let named = |standing| vec![("Do t2".to_string(), Standing::Working), ("Do t3".to_string(), standing)];
        assert_eq!(over(&team), None);
        let mut ended = team.clone();
        ended.status = TeamStatus::Done;
        ended.tasks.truncate(1);
        let line = over(&ended).unwrap();
        assert_eq!(line.said, "All 1 task finished.");
        // A prompt is the lead's first, then the person's.
        assert_eq!(shown(5_000), named(Standing::Working));
        assert_eq!(shown(500_000), named(Standing::NeedsYou));
        assert!(asks_person(&team.tasks[2], true, 500_000, report) && !asks_person(&team.tasks[2], true, 5_000, report));
    }
}
