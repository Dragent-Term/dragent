//! How the sidebar orders projects and the workspaces inside them: the
//! Projects header's sort menu picks a mode for each, and this module holds
//! the modes, the times they sort by and the sorting itself.
//!
//! "Recent" sorts by the last time the person started something in a
//! workspace (a command, or an agent beginning work), remembered across
//! launches. "Created" uses the folder's own creation time, which for a
//! worktree is the moment the workspace was made, so it needs no record.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use super::left_panel::{ProjectData, TabData};

/// Order of the projects in the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSortMode {
    /// The order the person dragged them into.
    #[default]
    Manual,
    /// Most recent workspace activity first.
    Recent,
    /// Newest project folder first.
    Created,
    /// Alphabetical.
    Name,
}

/// Order of the workspaces inside each project (and folder).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarSortMode {
    #[default]
    Manual,
    Recent,
    Created,
    Name,
}

impl ProjectSortMode {
    pub const ALL: [ProjectSortMode; 4] = [Self::Manual, Self::Recent, Self::Created, Self::Name];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.manual", "Manual")),
            Self::Recent => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.recent-activity", "Recent activity")),
            Self::Created => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.created", "Created")),
            Self::Name => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.name", "Name")),
        }
    }
}

impl SidebarSortMode {
    pub const ALL: [SidebarSortMode; 4] = [Self::Manual, Self::Recent, Self::Created, Self::Name];

    pub fn label(self) -> &'static str {
        match self {
            Self::Manual => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.manual", "Manual")),
            Self::Recent => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.recent-activity", "Recent activity")),
            Self::Created => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.created", "Created")),
            Self::Name => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.name", "Name")),
        }
    }
}

/// The times the sort modes read. Activity is saved; creation times are
/// read from the folders once and kept for the session.
#[derive(Default)]
pub struct SidebarTimes {
    /// Workspace root → last activity (ms since the epoch).
    active: HashMap<String, u64>,
    created: RefCell<HashMap<String, u64>>,
}

/// The identity a workspace row is remembered by (its root, as pinning
/// uses it).
pub fn tab_key(tab: &TabData) -> &str {
    &tab.cwd
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn saved_path() -> PathBuf {
    dragent_paths::home().join("cache").join(format!(
        "sidebar-activity-{}.json",
        dragent_paths::organisation_id()
    ))
}

impl SidebarTimes {
    pub fn load() -> Self {
        let active = std::fs::read(saved_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            active,
            created: RefCell::default(),
        }
    }

    fn save_later(&self) {
        if cfg!(test) {
            return;
        }
        let active = self.active.clone();
        crate::bg::detach(move || {
            let path = saved_path();
            let Ok(bytes) = serde_json::to_vec(&active) else {
                return;
            };
            if let Some(folder) = path.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let partial = path.with_extension("part");
            if std::fs::write(&partial, bytes).is_ok() {
                let _ = std::fs::rename(&partial, &path);
            }
        });
    }

    pub fn active(&self, key: &str) -> u64 {
        self.active.get(key).copied().unwrap_or(0)
    }

    /// When the folder at `path` was made; 0 when unknown (remote, gone,
    /// or a filesystem that does not record it), which sorts last.
    pub fn created(&self, path: &str) -> u64 {
        if let Some(known) = self.created.borrow().get(path) {
            return *known;
        }
        let pathbuf = std::path::Path::new(path);
        let at = if crate::remote_fs::is_remote(pathbuf) {
            0
        } else {
            std::fs::metadata(pathbuf)
                .and_then(|meta| meta.created())
                .ok()
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_millis() as u64)
                .unwrap_or(0)
        };
        self.created.borrow_mut().insert(path.to_string(), at);
        at
    }

    /// Compare the new sidebar rows with the previous ones and stamp the
    /// workspaces where the person just started something: a new command,
    /// an agent that began working, or a workspace that was just added.
    /// The first sync of a launch only learns, so restoring tabs doesn't
    /// stamp them all with the same moment.
    pub fn note_activity(&mut self, previous: &[TabData], next: &[TabData]) -> bool {
        if previous.is_empty() {
            return false;
        }
        let now = now_ms();
        let mut changed = false;
        for tab in next {
            let before = previous.iter().find(|old| old.id == tab.id);
            let started = match before {
                Some(old) => {
                    (tab.last_command.is_some() && tab.last_command != old.last_command)
                        || (super::panel_tabs::is_at_work(tab)
                            && !super::panel_tabs::is_at_work(old))
                }
                None => !self.active.contains_key(tab_key(tab)),
            };
            if started {
                self.active.insert(tab_key(tab).to_string(), now);
                changed = true;
            }
        }
        if changed {
            self.save_later();
        }
        changed
    }

    /// A project's latest activity: its most recently active workspace.
    fn project_active(&self, project: &str, tabs: &[TabData]) -> u64 {
        tabs.iter()
            .filter(|tab| tab.project_key.as_deref() == Some(project))
            .map(|tab| self.active(tab_key(tab)))
            .max()
            .unwrap_or(0)
    }
}

/// Re-order `projects` (already in the manual order) by `mode`. Ties keep
/// the manual order. Pinned projects are placed first afterwards by the
/// caller, whatever the mode.
pub fn sort_projects(
    projects: &mut [ProjectData],
    mode: ProjectSortMode,
    tabs: &[TabData],
    times: &SidebarTimes,
) {
    match mode {
        ProjectSortMode::Manual => {}
        ProjectSortMode::Recent => projects
            .sort_by_key(|project| std::cmp::Reverse(times.project_active(&project.key, tabs))),
        ProjectSortMode::Created => {
            projects.sort_by_key(|project| std::cmp::Reverse(times.created(&project.key)))
        }
        ProjectSortMode::Name => {
            projects.sort_by_cached_key(|project| project.label.to_lowercase())
        }
    }
}

/// Re-order one project's (or folder's) workspaces by `mode`; with
/// `working_on_top`, workspaces whose agents are at work then rise above
/// the rest. Both sorts are stable, so ties keep the manual order and a
/// workspace goes back to its place when its agents stop.
pub fn sort_workspaces(
    tabs: &mut [&TabData],
    mode: SidebarSortMode,
    working_on_top: bool,
    times: &SidebarTimes,
) {
    match mode {
        SidebarSortMode::Manual => {}
        SidebarSortMode::Recent => {
            tabs.sort_by_key(|tab| std::cmp::Reverse(times.active(tab_key(tab))))
        }
        SidebarSortMode::Created => tabs.sort_by_key(|tab| {
            let root = tab
                .git_root
                .as_ref()
                .map(|root| root.to_string_lossy().to_string())
                .unwrap_or_else(|| tab.cwd.clone());
            std::cmp::Reverse(times.created(&root))
        }),
        SidebarSortMode::Name => tabs.sort_by_cached_key(|tab| tab.label.to_lowercase()),
    }
    if working_on_top {
        tabs.sort_by_key(|tab| !super::panel_tabs::is_at_work(tab));
    }
}

/// A status lane inside a project when "Group workspaces by status" is on
/// (Settings → General → Sidebar). Worked out from live agent and PR
/// state, never set by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusLane {
    /// Waiting for permission, finished and not looked at, or failed.
    NeedsYou,
    Working,
    /// The branch's pull request merged.
    Done,
    Settled,
}

impl StatusLane {
    /// Lanes in sidebar order.
    pub const ALL: [StatusLane; 4] = [Self::NeedsYou, Self::Working, Self::Done, Self::Settled];

    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.needs-you", "Needs you")),
            Self::Working => crate::i18n::intern_label(crate::i18n::translate("workspace.panel_tabs.status-working", "Working")),
            Self::Done => crate::i18n::intern_label(crate::i18n::translate("automations.agent-state.done", "Done")),
            Self::Settled => crate::i18n::intern_label(crate::i18n::translate("workspace.sidebar_order.settled", "Settled")),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs-you",
            Self::Working => "working",
            Self::Done => "done",
            Self::Settled => "settled",
        }
    }
}

/// The status-lane options from Settings, when lanes are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaneOptions {
    pub done_lane: bool,
    pub fold_settled: bool,
}

impl LaneOptions {
    /// From the saved settings; `None` when grouping by status is off.
    pub fn current() -> Option<Self> {
        let general = &crate::settings::AppSettings::global().general;
        general.sidebar_status_lanes.then_some(Self {
            done_lane: general.sidebar_done_lane,
            fold_settled: general.sidebar_fold_settled,
        })
    }

    /// Whether `lane` starts folded (before the person toggles it).
    pub fn folded_by_default(self, lane: StatusLane) -> bool {
        lane == StatusLane::Settled && self.fold_settled
    }
}

/// Which lane `tab` belongs in. Anything asking for the person wins over
/// work in progress, which wins over a merged PR.
pub fn status_lane(tab: &TabData, options: LaneOptions) -> StatusLane {
    use super::worktree_status::WorktreeAgentStatus::{Failed, Permission, Review, Working};
    let statuses =
        || std::iter::once(&tab.agent_status).chain(tab.agents.iter().map(|agent| &agent.status));
    if statuses().any(|status| matches!(status, Permission | Review | Failed)) {
        return StatusLane::NeedsYou;
    }
    if statuses().any(|status| matches!(status, Working { .. })) {
        return StatusLane::Working;
    }
    if options.done_lane
        && tab
            .pr
            .as_ref()
            .is_some_and(|pr| pr.state.eq_ignore_ascii_case("merged"))
    {
        return StatusLane::Done;
    }
    StatusLane::Settled
}

/// `tabs` split into lanes, in lane order, keeping each lane's rows in
/// the order given. Empty lanes are left out.
pub fn split_into_lanes<'a>(
    tabs: &[&'a TabData],
    options: LaneOptions,
) -> Vec<(StatusLane, Vec<&'a TabData>)> {
    StatusLane::ALL
        .iter()
        .filter_map(|lane| {
            let rows: Vec<&TabData> = tabs
                .iter()
                .copied()
                .filter(|tab| status_lane(tab, options) == *lane)
                .collect();
            (!rows.is_empty()).then_some((*lane, rows))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: usize, label: &str, cwd: &str) -> TabData {
        let mut tab = super::super::left_panel::truncate_tests::test_tab(id, label);
        tab.cwd = cwd.into();
        tab.project_key = Some("/p".into());
        tab
    }

    fn project(key: &str, label: &str) -> ProjectData {
        ProjectData {
            key: key.into(),
            label: label.into(),
            groups: Vec::new(),
            group_colors: HashMap::new(),
            hidden_groups: Vec::new(),
            icon: None,
            pinned: false,
            dev_running: false,
        }
    }

    #[test]
    fn recent_follows_new_commands_and_ignores_the_first_sync() {
        let mut times = SidebarTimes::default();
        let first = vec![tab(1, "b", "/w/b"), tab(2, "a", "/w/a")];
        assert!(!times.note_activity(&[], &first));
        let mut next = first.clone();
        next[1].last_command = Some("cargo test".into());
        assert!(times.note_activity(&first, &next));
        let mut rows: Vec<&TabData> = next.iter().collect();
        sort_workspaces(&mut rows, SidebarSortMode::Recent, false, &times);
        assert_eq!(rows[0].id, 2);
    }

    #[test]
    fn lanes_put_waiting_work_first_and_merged_in_done() {
        use super::super::worktree_status::{SidebarPrBadge, SidebarPrChecks, WorktreeAgentStatus};
        let options = LaneOptions {
            done_lane: true,
            fold_settled: true,
        };
        let mut waiting = tab(1, "waiting", "/w/1");
        waiting.agent_status = WorktreeAgentStatus::Permission;
        let mut working = tab(2, "working", "/w/2");
        working.agent_status = WorktreeAgentStatus::Working {
            label: String::new(),
        };
        let mut merged = tab(3, "merged", "/w/3");
        merged.pr = Some(SidebarPrBadge {
            number: 7,
            title: String::new(),
            state: "MERGED".into(),
            is_draft: false,
            checks: SidebarPrChecks::default(),
        });
        let idle = tab(4, "idle", "/w/4");
        let rows = vec![&idle, &merged, &working, &waiting];
        let lanes = split_into_lanes(&rows, options);
        let order: Vec<StatusLane> = lanes.iter().map(|(lane, _)| *lane).collect();
        assert_eq!(order, StatusLane::ALL.to_vec());
        let without_done = split_into_lanes(
            &rows,
            LaneOptions {
                done_lane: false,
                ..options
            },
        );
        assert_eq!(
            without_done.last().unwrap().1.len(),
            2,
            "merged falls back to Settled"
        );
        assert!(options.folded_by_default(StatusLane::Settled));
        assert!(!options.folded_by_default(StatusLane::NeedsYou));
    }

    #[test]
    fn name_sorts_case_blind_and_manual_keeps_order() {
        let times = SidebarTimes::default();
        let tabs = vec![
            tab(1, "beta", "/b"),
            tab(2, "Alpha", "/a"),
            tab(3, "gamma", "/g"),
        ];
        let mut rows: Vec<&TabData> = tabs.iter().collect();
        sort_workspaces(&mut rows, SidebarSortMode::Manual, false, &times);
        assert_eq!(rows.iter().map(|t| t.id).collect::<Vec<_>>(), vec![1, 2, 3]);
        sort_workspaces(&mut rows, SidebarSortMode::Name, false, &times);
        assert_eq!(rows.iter().map(|t| t.id).collect::<Vec<_>>(), vec![2, 1, 3]);
    }

    #[test]
    fn projects_sort_by_name_and_recent_activity() {
        let mut times = SidebarTimes::default();
        let mut projects = vec![project("/z", "zeta"), project("/a", "Alpha")];
        sort_projects(&mut projects, ProjectSortMode::Name, &[], &times);
        assert_eq!(projects[0].key, "/a");
        let mut zeta = tab(1, "w", "/z/w");
        zeta.project_key = Some("/z".into());
        let before = vec![zeta.clone()];
        zeta.last_command = Some("ls".into());
        times.note_activity(&before, std::slice::from_ref(&zeta));
        sort_projects(&mut projects, ProjectSortMode::Recent, &[zeta], &times);
        assert_eq!(projects[0].key, "/z");
    }
}
