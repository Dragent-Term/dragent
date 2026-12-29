//! What the sidebar needs to group a coordination's workspaces: its lead's
//! session and, for each task, the checkout and session it works in. Read
//! off the main thread with the team overview.

use std::path::PathBuf;

use dragent_host::team::{
    Task, TaskKind, TaskStatus, Team, TeamRequest, TeamResponse, TeamStatus, TeamSummary,
};

/// Coordinations looked at per poll: the most recently changed ones.
const MOST: usize = 40;

/// One coordination, as the sidebar groups it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CoordinationGroup {
    pub id: String,
    pub title: String,
    pub status: TeamStatus,
    /// Messages for the person not read yet.
    pub needs_you: usize,
    /// The checkout it was started from.
    #[serde(default)]
    pub project_root: Option<PathBuf>,
    /// The lead's session (a pane id).
    pub lead_pane: Option<String>,
    pub tasks: Vec<GroupTask>,
}

/// One task of a coordination.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GroupTask {
    pub id: String,
    pub title: String,
    pub status: TaskStatus,
    pub review: bool,
    /// The checkout it works in (canonical where it exists here).
    pub workspace: Option<PathBuf>,
    /// Its worker's session (a pane id).
    pub worker_pane: Option<String>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub started_ms: Option<i64>,
    #[serde(default)]
    pub ended_ms: Option<i64>,
    /// Its worker asks for something only the person can allow.
    #[serde(default)]
    pub asks: bool,
    /// The checkouts and sessions of its earlier attempts.
    #[serde(default)]
    pub earlier_workspaces: Vec<PathBuf>,
    #[serde(default)]
    pub earlier_panes: Vec<String>,
}

impl GroupTask {
    /// `pane` worked on it in an earlier attempt.
    fn had(&self, pane: &str) -> bool {
        self.earlier_panes.iter().any(|earlier| earlier == pane)
    }

    /// `pane` is its worker's, now or in an earlier attempt.
    pub fn is_of(&self, pane: &str) -> bool {
        self.worker_pane.as_deref() == Some(pane) || self.had(pane)
    }


    /// Its worker is there, whatever it does.
    pub fn under_way(&self) -> bool {
        matches!(self.status, TaskStatus::Starting | TaskStatus::Running | TaskStatus::Blocked)
    }
}

impl CoordinationGroup {
    /// Things only the person can settle: messages of the lead, workers'
    /// questions it left, and tasks that need a decision.
    pub fn waiting(&self) -> usize {
        let held = |task: &&GroupTask| task.asks || task.status == TaskStatus::NeedsDecision;
        self.needs_you + self.tasks.iter().filter(held).count()
    }

    /// The task `pane` works on: the one it is on now, else its last, else
    /// one it had before another worker took it.
    pub fn task_of(&self, pane: &str) -> Option<&GroupTask> {
        let own = || self.tasks.iter().filter(|task| task.worker_pane.as_deref() == Some(pane));
        own()
            .find(|task| task.under_way())
            .or_else(|| own().last())
            .or_else(|| self.tasks.iter().rfind(|task| task.had(pane)))
    }

    /// Done, and how many there are to do.
    pub fn progress(&self) -> (usize, usize) {
        let counted = self.tasks.iter().filter(|task| task.status != TaskStatus::Cancelled);
        counted.fold((0, 0), |(done, all), task| (done + usize::from(task.status == TaskStatus::Done), all + 1))
    }
}

/// The sessions that work for a team, in earlier attempts too, and those just
/// `made` for one. One that leads a team is the person's to talk to.
pub(crate) fn worker_sessions(
    groups: &[CoordinationGroup],
    made: &super::workers::Workers,
) -> std::collections::BTreeSet<uuid::Uuid> {
    let leads = |session: &str| groups.iter().any(|group| group.lead_pane.as_deref() == Some(session));
    groups
        .iter()
        .flat_map(|group| &group.tasks)
        .flat_map(|task| task.worker_pane.iter().chain(&task.earlier_panes))
        .filter_map(|session| session.parse().ok())
        .chain(made.sessions())
        .filter(|session: &uuid::Uuid| !leads(&session.to_string()))
        .collect()
}

/// Where the last grouping is kept between launches (per organisation),
/// so the sidebar groups coordination workspaces from its first frame
/// instead of waiting for the host service to answer.
fn cache_path() -> PathBuf {
    dragent_paths::home().join("cache").join(format!(
        "coordination-groups-{}.json",
        dragent_paths::organisation_id()
    ))
}

/// The grouping saved by the last run; empty when there is none. A small
/// file read, done once at window start.
pub fn load_cached() -> Vec<CoordinationGroup> {
    std::fs::read(cache_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Keep `groups` for the next launch (written beside, then swapped in).
pub fn save_cached(groups: &[CoordinationGroup]) {
    let path = cache_path();
    let Ok(bytes) = serde_json::to_vec(groups) else {
        return;
    };
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let partial = path.with_extension("part");
    if std::fs::write(&partial, bytes).is_ok() {
        let _ = std::fs::rename(&partial, &path);
    }
}

/// The coordinations behind `summaries`, in the same order, each with how
/// many messages wait for the person.
pub fn load(summaries: &[TeamSummary]) -> Vec<(Team, usize)> {
    let wanted = summaries
        .iter()
        .enumerate()
        .filter(|(at, summary)| *at < MOST || summary.status == TeamStatus::Running);
    wanted
        .filter_map(|(_, summary)| {
            let (machine, raw) = crate::team_source::split(&summary.id);
            let client = crate::team_source::client(&summary.id).ok()?;
            let TeamResponse::Team(team) = client
                .team(TeamRequest::Get {
                    team: raw.to_string(),
                })
                .ok()?
            else {
                return None;
            };
            let team = *team;
            let team = match machine {
                Some(machine) => crate::team_source::display_team(team, machine),
                None => team,
            };
            Some((team, summary.needs_user))
        })
        .collect()
}

fn checkout(path: &str) -> PathBuf {
    let path = PathBuf::from(path);
    if crate::remote_fs::is_remote(&path) {
        return path;
    }
    path.canonicalize().unwrap_or(path)
}

/// `asks`: whether a task's worker asks for something only the person can
/// allow.
pub fn group_of(team: &Team, needs_you: usize, asks: impl Fn(&Task) -> bool) -> CoordinationGroup {
    CoordinationGroup {
        id: team.id.clone(),
        title: team.title.clone(),
        status: team.status,
        needs_you,
        project_root: Some(checkout(&team.project_root)),
        lead_pane: team.lead.as_ref().and_then(|lead| lead.pane.clone()),
        tasks: team
            .tasks
            .iter()
            .map(|task| GroupTask {
                id: task.id.clone(),
                title: task.title.clone(),
                status: task.status,
                review: task.kind == TaskKind::Review,
                workspace: task.workspace.as_deref().map(checkout),
                worker_pane: task.worker.as_ref().and_then(|worker| worker.pane.clone()),
                agent: task.agent.clone(),
                started_ms: task.started_at_ms,
                ended_ms: task.finished_at_ms.filter(|_| !task.under_way()),
                asks: asks(task),
                earlier_workspaces: task.earlier.iter().filter_map(|seat| seat.workspace.as_deref()).map(checkout).collect(),
                earlier_panes: task.earlier.iter().filter_map(|seat| seat.pane.clone()).collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    /// The saved grouping reads back exactly as it was shown.
    #[test]
    fn grouping_survives_a_round_trip() {
        let groups = vec![CoordinationGroup {
            id: "team-1".into(),
            title: "Ship it".into(),
            status: TeamStatus::Running,
            needs_you: 2,
            project_root: Some(PathBuf::from("/tmp/app")),
            lead_pane: Some("pane-lead".into()),
            tasks: vec![GroupTask {
                id: "t1".into(),
                title: "API".into(),
                status: TaskStatus::Running,
                review: false,
                workspace: Some(PathBuf::from("/tmp/ws")),
                worker_pane: Some("pane-1".into()),
                agent: Some("codex".into()),
                started_ms: Some(1),
                ended_ms: None,
                asks: true,
                earlier_workspaces: vec![PathBuf::from("/tmp/ws-0")],
                earlier_panes: vec!["pane-0".into()],
            }],
        }];
        let bytes = serde_json::to_vec(&groups).unwrap();
        let back: Vec<CoordinationGroup> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back, groups);
        assert_eq!(groups[0].waiting(), 3);
        assert_eq!(groups[0].progress(), (0, 1));
        assert!(groups[0].task_of("pane-0").is_some(), "an earlier attempt's worker is the team's too");
    }

    /// One saved before a task said who works on it.
    #[test]
    fn an_older_grouping_is_still_read() {
        let saved = r#"[{"id":"t","title":"T","status":"running","needs_you":0,"lead_pane":null,
            "tasks":[{"id":"t1","title":"A","status":"done","review":false,"workspace":null,"worker_pane":"p"},
                     {"id":"t2","title":"B","status":"running","review":true,"workspace":null,"worker_pane":"p"}]}]"#;
        let groups: Vec<CoordinationGroup> = serde_json::from_str(saved).unwrap();
        let on = |pane| groups[0].task_of(pane).map(|task| task.id.as_str());
        assert_eq!((on("p"), on("q")), (Some("t2"), None));
    }
}
