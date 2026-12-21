//! What the sidebar needs to group a coordination's workspaces: its lead's
//! session and, for each task, the checkout and session it works in. Read
//! off the main thread with the team overview.

use std::path::PathBuf;

use dragent_host::team::{
    TaskKind, TaskStatus, Team, TeamRequest, TeamResponse, TeamStatus, TeamSummary,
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

/// The coordinations behind `summaries`, in the same order.
pub fn groups(summaries: &[TeamSummary]) -> Vec<CoordinationGroup> {
    summaries
        .iter()
        .take(MOST)
        .filter_map(|summary| {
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
            Some(group_of(&team, summary.needs_user))
        })
        .collect()
}

fn group_of(team: &Team, needs_you: usize) -> CoordinationGroup {
    CoordinationGroup {
        id: team.id.clone(),
        title: team.title.clone(),
        status: team.status,
        needs_you,
        lead_pane: team.lead.as_ref().and_then(|lead| lead.pane.clone()),
        tasks: team
            .tasks
            .iter()
            .map(|task| GroupTask {
                id: task.id.clone(),
                title: task.title.clone(),
                status: task.status,
                review: task.kind == TaskKind::Review,
                workspace: task.workspace.as_deref().map(|path| {
                    let path = PathBuf::from(path);
                    if crate::remote_fs::is_remote(&path) {
                        path
                    } else {
                        path.canonicalize().unwrap_or(path)
                    }
                }),
                worker_pane: task.worker.as_ref().and_then(|worker| worker.pane.clone()),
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
            lead_pane: Some("pane-lead".into()),
            tasks: vec![GroupTask {
                id: "t1".into(),
                title: "API".into(),
                status: TaskStatus::Running,
                review: false,
                workspace: Some(PathBuf::from("/tmp/ws")),
                worker_pane: Some("pane-1".into()),
            }],
        }];
        let bytes = serde_json::to_vec(&groups).unwrap();
        let back: Vec<CoordinationGroup> = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(back, groups);
    }
}
