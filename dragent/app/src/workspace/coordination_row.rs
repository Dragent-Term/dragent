//! The workspaces a coordination has here. Its lead's keeps its ordinary row
//! in the sidebar; the ones its workers got are reached from the lead's chat
//! and from the Agent Coordination page, so they have no rows.

use std::collections::HashSet;

use dragent_host::team::{TaskStatus, TeamStatus};

use super::left_panel::TabData;
use crate::automations::rows::Rows;
use crate::i18n::{translate, translate_fmt};
use crate::teams::sidebar::{CoordinationGroup, GroupTask};
use crate::teams::workers::Workers;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinationState {
    Planning,
    Working,
    NeedsYou,
    Done,
    Stopped,
}

/// One coordination, as the sidebar knows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarCoordination {
    pub team_id: String,
    pub title: String,
    /// The project heading it sits under.
    pub project_key: Option<String>,
    pub state: CoordinationState,
    /// The workspaces it has here.
    pub members: Vec<CoordinationMember>,
}

/// One workspace a coordination has.
#[derive(Clone, Debug, PartialEq)]
pub struct CoordinationMember {
    /// The workspace's sidebar row.
    pub tab_id: usize,
    pub lead: bool,
    /// What the workspace is for: the task it works on, or what the lead does.
    pub title: String,
    /// Made for a worker, so it has no row. The lead's workspace and the one
    /// the coordination was started from are the person's own.
    pub hidden: bool,
}

fn same_folder(a: &str, b: &std::path::Path) -> bool {
    a.trim_end_matches('/') == b.to_string_lossy().trim_end_matches('/')
}

fn unfinished(task: &GroupTask) -> bool {
    !matches!(task.status, TaskStatus::Done | TaskStatus::Failed | TaskStatus::Cancelled)
}

/// The workspaces of `group` among `tabs`: the one its lead runs in, and the
/// ones its tasks work in (by checkout, or by the worker's session), those
/// just `made` for it too.
fn members(
    group: &CoordinationGroup,
    tabs: &[TabData],
    made: &Workers,
    taken: &mut HashSet<usize>,
) -> Vec<CoordinationMember> {
    let has = |tab: &TabData, pane: &Option<String>| {
        pane.as_deref().is_some_and(|pane| tab.agents.iter().any(|agent| agent.pane_id.to_string() == pane))
    };
    let mut members = Vec::new();
    for tab in tabs {
        if tab.workspace_id.is_none() || taken.contains(&tab.id) {
            continue;
        }
        let lead = has(tab, &group.lead_pane);
        let works_here = |task: &&GroupTask| {
            let folders = task.workspace.iter().chain(&task.earlier_workspaces);
            folders.into_iter().any(|folder| same_folder(&tab.cwd, folder))
                || tab.agents.iter().any(|agent| task.is_of(&agent.pane_id.to_string()))
        };
        let tasks: Vec<&GroupTask> = group.tasks.iter().filter(works_here).collect();
        // The task it is on now, else the last it worked on.
        let current = tasks.iter().find(|task| unfinished(task)).or(tasks.last());
        let made_for = made.team_of(&tab.cwd) == Some(group.id.as_str());
        let title = match (lead, current) {
            (true, _) => translate_fmt("workspace.panel_coordination.lead-doing", "Lead · {doing}", &[("doing", &lead_doing(group))]),
            (false, Some(task)) => task.title.clone(),
            // Its task doesn't say yet where it works.
            (false, None) if made_for => tab.title.clone(),
            (false, None) => continue,
        };
        let from_here = group.project_root.as_deref().is_some_and(|root| same_folder(&tab.cwd, root));
        let hidden = !lead && !from_here && tab.project_key.as_deref() != Some(tab.cwd.trim_end_matches('/'));
        taken.insert(tab.id);
        members.push(CoordinationMember { tab_id: tab.id, lead, title, hidden });
    }
    members.sort_by_key(|member| !member.lead);
    members
}

/// The coordinations that have workspaces among `tabs`. A workspace belongs
/// to one at most.
pub(crate) fn assign(groups: &[CoordinationGroup], tabs: &[TabData], made: &Workers) -> Vec<SidebarCoordination> {
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    for group in groups {
        let members = members(group, tabs, made, &mut taken);
        let Some(first) = members.first() else { continue };
        let first = tabs.iter().find(|tab| tab.id == first.tab_id);
        let state = match group.status {
            _ if group.waiting() > 0 => CoordinationState::NeedsYou,
            TeamStatus::Planning => CoordinationState::Planning,
            TeamStatus::Running => CoordinationState::Working,
            TeamStatus::Done => CoordinationState::Done,
            TeamStatus::Stopped => CoordinationState::Stopped,
        };
        out.push(SidebarCoordination {
            team_id: group.id.clone(),
            title: group.title.clone(),
            project_key: first.and_then(|tab| tab.project_key.clone()),
            state,
            members,
        });
    }
    out
}

/// What the lead is doing, from where its coordination stands: the plan
/// being written, the tasks under way, the person's answer awaited, the
/// finished work being checked.
pub(crate) fn lead_doing(group: &CoordinationGroup) -> String {
    match group.status {
        TeamStatus::Planning => translate("workspace.panel_coordination.lead-writes-plan", "writes the plan"),
        TeamStatus::Done => translate("teams.task.done", "done"),
        TeamStatus::Stopped => translate("workspace.panel_coordination.lead-stopped", "stopped"),
        TeamStatus::Running if group.waiting() > 0 => {
            translate("workspace.panel_coordination.lead-waits-for-you", "waits for you")
        }
        TeamStatus::Running => {
            let at_work = |task: &&GroupTask| matches!(task.status, TaskStatus::Starting | TaskStatus::Running);
            let under_way: Vec<&GroupTask> = group.tasks.iter().filter(at_work).collect();
            let ids = under_way.iter().map(|task| task.id.as_str()).collect::<Vec<_>>().join(", ");
            let over = |task: &GroupTask| matches!(task.status, TaskStatus::Done | TaskStatus::Cancelled);
            if !under_way.is_empty() && under_way.iter().all(|task| task.review) {
                translate_fmt("workspace.panel_coordination.lead-checks", "checks {ids}", &[("ids", &ids)])
            } else if !under_way.is_empty() {
                translate_fmt("workspace.panel_coordination.lead-runs", "runs {ids}", &[("ids", &ids)])
            } else if !group.tasks.is_empty() && group.tasks.iter().all(over) {
                translate("workspace.panel_coordination.lead-checks-work", "checks the work")
            } else {
                translate("workspace.panel_coordination.lead-starts-next", "starts the next task")
            }
        }
    }
}

/// The workspaces that have no row of their own: those of the teams' workers,
/// and any `made` for a worker, whether or not its team is known here yet.
pub(crate) fn without_rows(teams: &[SidebarCoordination], tabs: &[TabData], made: &Workers) -> HashSet<usize> {
    let members = teams.iter().flat_map(|team| &team.members);
    let hidden = members.filter(|member| member.hidden).map(|member| member.tab_id);
    let new = tabs.iter().filter(|tab| made.team_of(&tab.cwd).is_some()).map(|tab| tab.id);
    hidden.chain(new).collect()
}

/// The workspaces automation runs made: they open from the Automations page.
/// A project's own checkout always keeps its row.
pub(crate) fn made_by_runs(runs: &Rows, tabs: &[TabData]) -> HashSet<usize> {
    let own = |tab: &TabData| tab.project_key.as_deref() == Some(tab.cwd.trim_end_matches('/'));
    tabs.iter().filter(|tab| runs.made(&tab.cwd) && !own(tab)).map(|tab| tab.id).collect()
}

/// The row to light for `tab`: its own, or its lead's where a worker's
/// workspace has none.
pub(crate) fn row_of(teams: &[SidebarCoordination], tab: Option<usize>) -> Option<usize> {
    let tab = tab?;
    let team = teams.iter().find(|team| team.members.iter().any(|member| member.hidden && member.tab_id == tab));
    let lead = team.and_then(|team| team.members.iter().find(|member| member.lead));
    Some(lead.map_or(tab, |lead| lead.tab_id))
}

#[cfg(test)]
#[path = "coordination_row_tests.rs"]
mod tests;
