use std::path::PathBuf;

use uuid::Uuid;

use super::*;
use crate::workspace::worktree_status::{SidebarAgent, WorktreeAgentStatus};

fn tab(id: usize, cwd: &str, panes: &[Uuid]) -> TabData {
    TabData {
        id,
        workspace_id: Some(id),
        label: format!("workspace {id}"),
        branch_subtitle: None,
        group: None,
        color: None,
        is_running: false,
        title: String::new(),
        cwd: cwd.to_string(),
        project_key: Some("/work/app".into()),
        project_label: Some("app".into()),
        purpose_label: String::new(),
        is_work_item: true,
        ai_tool: None,
        last_command: None,
        agent_status: WorktreeAgentStatus::Idle,
        agents: panes
            .iter()
            .map(|pane| SidebarAgent {
                image: None,
                pane_id: *pane,
                tool: None,
                status: WorktreeAgentStatus::Idle,
                base_status: WorktreeAgentStatus::Idle,
                cli: true,
                activity_known: false,
                now: Default::default(),
            })
            .collect(),
        diff_files: 0,
        diff_added: 0,
        diff_deleted: 0,
        committed: false,
        pr: None,
        git_root: None,
        branch: None,
        is_shared: false,
    }
}

fn task(
    id: &str,
    status: TaskStatus,
    workspace: Option<&str>,
    pane: Option<Uuid>,
) -> GroupTask {
    GroupTask {
        id: id.into(),
        title: format!("Task {id}"),
        status,
        review: false,
        workspace: workspace.map(PathBuf::from),
        worker_pane: pane.map(|pane| pane.to_string()),
        earlier_workspaces: Vec::new(),
        earlier_panes: Vec::new(),
        agent: None,
        started_ms: None,
        ended_ms: None,
        asks: false,
    }
}

fn team(id: &str, lead: Option<Uuid>, tasks: Vec<GroupTask>) -> CoordinationGroup {
    CoordinationGroup {
        id: id.into(),
        title: "Add login".into(),
        status: TeamStatus::Running,
        needs_you: 0,
        project_root: None,
        lead_pane: lead.map(|pane| pane.to_string()),
        tasks,
    }
}

#[test]
fn only_the_leads_workspace_of_a_team_keeps_its_row() {
    let (lead, worker, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let tabs = vec![
        tab(2, "/work/wt/t1/", &[worker]),
        tab(1, "/work/app", &[lead]),
        tab(3, "/work/wt/t2", &[]),
        tab(4, "/work/unrelated", &[other]),
    ];
    let mut group = team(
        "team-1",
        Some(lead),
        vec![
            task("t1", TaskStatus::Running, Some("/work/wt/t1"), Some(worker)),
            task("t2", TaskStatus::Pending, Some("/work/wt/t2"), None),
            task("t3", TaskStatus::Cancelled, None, None),
        ],
    );
    let shown = |group: &CoordinationGroup| assign(std::slice::from_ref(group), &tabs, &Default::default()).remove(0);
    let row = shown(&group);
    let members: Vec<_> = row.members.iter().map(|m| (m.tab_id, m.title.as_str(), m.hidden)).collect();
    assert_eq!(members, [(1, "Lead · runs t1", false), (2, "Task t1", true), (3, "Task t2", true)]);
    assert_eq!(row.project_key.as_deref(), Some("/work/app"));
    assert_eq!(row.state, CoordinationState::Working);
    let teams = [row];
    assert_eq!(without_rows(&teams, &tabs, &Default::default()), HashSet::from([2, 3]));
    // In a worker's workspace the lead's row is lit; any other lights its own.
    assert_eq!([Some(2), Some(1), Some(4), None].map(|tab| row_of(&teams, tab)), [Some(1), Some(1), Some(4), None]);
    // What only the person can settle comes first.
    group.tasks[0].asks = true;
    assert_eq!(shown(&group).state, CoordinationState::NeedsYou);
}

#[test]
fn the_persons_own_checkouts_keep_their_rows_without_a_lead() {
    let tabs = vec![tab(1, "/work/app", &[]), tab(2, "/work/wt/mine", &[]), tab(3, "/work/wt/t3", &[])];
    let on = |id, folder| task(id, TaskStatus::Done, Some(folder), None);
    let mut group = team("team-1", None, vec![on("t1", "/work/app"), on("t2", "/work/wt/mine"), on("t3", "/work/wt/t3")]);
    group.project_root = Some(PathBuf::from("/work/wt/mine"));
    let teams = assign(&[group], &tabs, &Default::default());
    assert_eq!(without_rows(&teams, &tabs, &Default::default()), HashSet::from([3]));
    assert_eq!(row_of(&teams, Some(3)), Some(3));
}

#[test]
fn a_shared_checkout_is_named_after_the_task_it_is_on_now() {
    let tabs = vec![tab(5, "/work/wt/lane", &[])];
    let tasks = vec![
        task("t1", TaskStatus::Done, Some("/work/wt/lane"), None),
        task("t2", TaskStatus::NeedsDecision, Some("/work/wt/lane"), None),
    ];
    let rows = assign(&[team("team-2", None, tasks)], &tabs, &Default::default());
    assert_eq!(rows[0].members[0].title, "Task t2");
    assert_eq!(rows[0].state, CoordinationState::NeedsYou);
}

#[test]
fn a_workspace_joins_one_team_and_teams_without_any_are_left_out() {
    let tabs = vec![tab(1, "/work/wt/a", &[])];
    let one = |id| team(id, None, vec![task("t1", TaskStatus::Done, Some("/work/wt/a"), None)]);
    let rows = assign(&[one("first"), one("second"), team("empty", None, Vec::new())], &tabs, &Default::default());
    assert_eq!(rows.iter().map(|row| row.team_id.as_str()).collect::<Vec<_>>(), ["first"]);
}

#[test]
fn a_task_done_again_elsewhere_keeps_its_first_checkout_in_the_team() {
    let (first, own) = (Uuid::new_v4(), Uuid::new_v4());
    let tabs = vec![
        tab(1, "/work/wt/t5", &[]),
        tab(2, "/work/wt/moved", &[first]),
        tab(3, "/work/wt/t5-2", &[]),
        tab(4, "/work/app", &[own]),
    ];
    let mut again = task("t5", TaskStatus::Done, Some("/work/wt/t5-2"), Some(Uuid::new_v4()));
    again.earlier_workspaces = vec![PathBuf::from("/work/wt/t5")];
    again.earlier_panes = vec![first.to_string()];
    let rows = assign(&[team("team-3", None, vec![again])], &tabs, &Default::default());
    let members: Vec<_> = rows[0].members.iter().map(|member| member.tab_id).collect();
    assert_eq!(members, [1, 2, 3]);
}

/// From its first moment a worker's workspace has no row: before its task says
/// where it works, and before the team itself is known here.
#[test]
fn a_new_workers_workspace_never_has_a_row() {
    let lead = Uuid::new_v4();
    let tabs = vec![tab(1, "/work/app", &[lead]), tab(2, "/work/wt/new", &[]), tab(3, "/work/wt/mine", &[])];
    let made = Workers::with_folder("/work/wt/new", "team-1");
    assert_eq!(without_rows(&assign(&[], &tabs, &made), &tabs, &made), HashSet::from([2]));

    let starting = team("team-1", Some(lead), vec![task("t1", TaskStatus::Starting, None, None)]);
    let teams = assign(&[starting], &tabs, &made);
    let members: Vec<_> = teams[0].members.iter().map(|m| (m.tab_id, m.hidden)).collect();
    assert_eq!(members, [(1, false), (2, true)]);
    assert_eq!(without_rows(&teams, &tabs, &made), HashSet::from([2]));
    assert_eq!(row_of(&teams, Some(2)), Some(1));
}

#[test]
fn what_an_automation_run_made_has_no_row() {
    let tabs = [tab(1, "/work/app", &[]), tab(2, "/wt/nightly", &[]), tab(3, "/wt/mine", &[])];
    let runs = Rows::with_folder("/wt/nightly");
    assert_eq!(made_by_runs(&runs, &tabs), HashSet::from([2]));
    // The project's own checkout is the person's, whatever ran in it.
    assert_eq!(made_by_runs(&Rows::with_folder("/work/app"), &tabs), HashSet::new());
}
