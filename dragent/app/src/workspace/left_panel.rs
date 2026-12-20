//!  session sidebar — search, tab list, context menus, colors.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ChildView, ClippedScrollStateHandle, ClippedScrollable, ConstrainedBox,
    Container, CrossAxisAlignment, Element, Empty, Expanded, Flex, MainAxisAlignment, MainAxisSize,
    OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds, PositionedElementAnchor,
    PositionedElementOffsetBounds, SavePosition, ScrollbarWidth, Shrinkable, Stack, Text,
};
use warpui::fonts::FamilyId;
use warpui::geometry::vector::vec2f;
use warpui::{
    AppContext, Entity, EntityId, TypedActionView, UpdateView, View, ViewContext, ViewHandle,
};
use warpui_core::elements::{
    AcceptedByDropTarget, DispatchEventResult, Draggable, DraggableState, DropTarget, EventHandler,
    Hoverable, MouseStateHandle,
};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_SM};
use crate::theme::Theme;

use super::sidebar::{tab_color_options, SidebarFocus, SidebarViewMode};
use super::{PaneDropZone, WorkspaceAction};

mod panel;
mod render;
mod view_impl;

pub use panel::render_left_panel;


pub(crate) const FONT_MENU: f32 = 13.0;

/// SavePosition tag for the tab list — measured every frame so row text
/// budgets use the REAL rendered panel width instead of the stale resizable
/// state (which only updates on drag-resize, not window resizes).
pub(crate) const LEFT_PANEL_ROWS_POSITION_ID: &str = "left_panel_rows";
pub(crate) const MENU_ICON_SIZE: f32 = 14.0;
pub(crate) const MENU_ICON_SLOT: f32 = 16.0;
pub(crate) const FONT_MENU_SECTION: f32 = 10.0;
pub(crate) const FONT_FOOTER: f32 = 13.5;
pub(crate) const FONT_TOGGLE: f32 = 14.0;
pub(crate) const FONT_EMPTY: f32 = 13.0;

pub(crate) fn tab_drag(
    states: &RefCell<HashMap<usize, DraggableState>>,
    tab_id: usize,
) -> DraggableState {
    states
        .borrow_mut()
        .entry(tab_id)
        .or_insert_with(DraggableState::default)
        .clone()
}

pub(crate) fn project_drag(
    states: &RefCell<HashMap<String, DraggableState>>,
    project_key: &str,
) -> DraggableState {
    states
        .borrow_mut()
        .entry(project_key.to_string())
        .or_default()
        .clone()
}

/// A project section as the sidebar lists it: a drop target for workspace
/// rows (its ungrouped bucket) and for other project headings, with the
/// accent line where a dragged project would land.
fn project_section(
    section: Box<dyn Element>,
    project_key: Option<&str>,
    landing: Option<&(String, bool)>,
    theme: &Theme,
) -> Vec<Box<dyn Element>> {
    let Some(key) = project_key else {
        return vec![section];
    };
    let section = DropTarget::new(
        DropTarget::new(
            section,
            super::panel_nav::SidebarGroupDropTarget {
                project_key: key.to_string(),
                group: None,
            },
        )
        .finish(),
        super::panel_nav::SidebarProjectDropTarget {
            project_key: key.to_string(),
        },
    )
    .finish();
    match landing {
        Some((target, below)) if target == key => {
            let line = Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_height(2.0)
                    .finish(),
            )
            .with_background_color(theme.accent)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(1.0)))
            .with_margin_left(8.0)
            .with_margin_right(8.0)
            .finish();
            if *below {
                vec![section, line]
            } else {
                vec![line, section]
            }
        }
        _ => vec![section],
    }
}

pub(crate) fn tab_mouse(
    states: &RefCell<HashMap<usize, MouseStateHandle>>,
    tab_id: usize,
) -> MouseStateHandle {
    states
        .borrow_mut()
        .entry(tab_id)
        .or_insert_with(MouseStateHandle::default)
        .clone()
}

pub(crate) fn sidebar_mouse(
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: impl Into<String>,
) -> MouseStateHandle {
    let key = key.into();
    states
        .borrow_mut()
        .entry(key)
        .or_insert_with(MouseStateHandle::default)
        .clone()
}

/// Display data for a single sidebar tab — a snapshot derived from PaneTab
/// and its panes, owned by LeftPanelView so it can render without touching WorkspaceView.
#[derive(Clone)]
pub struct TabData {
    pub id: usize,
    pub workspace_id: Option<usize>,
    /// Computed display label (custom_label if set, otherwise title).
    pub label: String,
    pub branch_subtitle: Option<String>,
    pub group: Option<String>,
    pub color: Option<ColorU>,
    pub is_running: bool,
    /// Representative pane title (used for sidebar search).
    pub title: String,
    /// Representative pane cwd string (used for sidebar search).
    pub cwd: String,
    /// Stable project container used to group related work and tool tabs.
    pub project_key: Option<String>,
    pub project_label: Option<String>,
    /// Semantic label for non-work tabs, such as Develop or Terminal.
    pub purpose_label: String,
    /// A work item remains a work item even while its dedicated surface is hidden.
    pub is_work_item: bool,
    /// Active AI tool in the representative pane, if any.
    pub ai_tool: Option<crate::console::ai_toolbar::AiTool>,
    pub last_command: Option<String>,
    /// Lifecycle status of this worktree's agents (highest priority across
    /// its panes). Drives the trailing status dot; `Idle` renders nothing.
    pub agent_status: super::worktree_status::WorktreeAgentStatus,
    pub agents: Vec<super::worktree_status::SidebarAgent>,
    /// Diff stats scoped to this worktree's checkout (0/0/0 = clean = hidden).
    pub diff_files: usize,
    pub diff_added: usize,
    pub diff_deleted: usize,
    /// PR badge for this worktree's branch. None = no PR = hidden.
    pub pr: Option<super::worktree_status::SidebarPrBadge>,
    /// Canonical worktree root these statuses were resolved for.
    pub git_root: Option<PathBuf>,
    /// Branch of that worktree (tooltip context only, never a row line).
    pub branch: Option<String>,
    /// True when this tab's pane is currently being SHARED by this host — the tab
    /// menu then offers "Stop session" instead of "Share session".
    pub is_shared: bool,
}

impl TabData {
    /// The person is looking at this workspace: what its agents finished is
    /// seen, and stays seen after a restart.
    pub(crate) fn acknowledge_activity(&mut self) {
        use super::worktree_status::WorktreeAgentStatus as Status;
        let mut seen = Vec::new();
        for agent in &mut self.agents {
            // A finish or a failure: either is seen once looked at.
            if agent.cli && matches!(agent.status, Status::Review | Status::Failed) {
                agent.status = Status::Idle;
                seen.push(agent.pane_id);
            }
        }
        if !seen.is_empty() {
            let now = super::worktree_status::now_ms() as u64;
            crate::bg::detach(move || {
                for pane in seen {
                    dragent_host::agent_sessions::mark_activity_seen(pane, now);
                }
            });
        }
        self.agent_status = self.agents.iter().fold(Status::Idle, |status, agent| {
            Status::pick_higher(status, agent.status.clone())
        });
    }

    /// The person looked at one specific pane: only that pane's finished
    /// agent counts as seen. Other panes in the same workspace keep their
    /// Review dot until their own tab is opened.
    pub(crate) fn acknowledge_pane_activity(&mut self, pane_id: uuid::Uuid) {
        use super::worktree_status::WorktreeAgentStatus as Status;
        let mut seen = false;
        for agent in &mut self.agents {
            if agent.pane_id == pane_id
                && agent.cli
                && matches!(agent.status, Status::Review | Status::Failed)
            {
                agent.status = Status::Idle;
                seen = true;
            }
        }
        if seen {
            let now = super::worktree_status::now_ms() as u64;
            crate::bg::detach(move || {
                dragent_host::agent_sessions::mark_activity_seen(pane_id, now);
            });
            self.agent_status = self.agents.iter().fold(Status::Idle, |status, agent| {
                Status::pick_higher(status, agent.status.clone())
            });
        }
    }
}

/// A project container is independent from its terminal sessions. Keeping
/// this snapshot separate lets an empty project remain visible after its last
/// terminal closes.
#[derive(Clone)]
pub struct ProjectData {
    pub key: String,
    pub label: String,
    pub groups: Vec<String>,
    /// Folder colours by group name (accent names like "orange").
    pub group_colors: std::collections::HashMap<String, String>,
    /// Folders hidden from the sidebar, by name.
    pub hidden_groups: Vec<String>,
    /// Its picture (own icon or owner's avatar); `None` shows its letter.
    pub icon: Option<std::path::PathBuf>,
    /// Pinned projects float to the front of the list (pin order kept).
    pub pinned: bool,
    /// A dev server started from this project is running.
    pub dev_running: bool,
}

/// Small view-local actions. Workspace-level mutations remain coordinated by
/// `WorkspaceView`; resize only asks this child to reread its live panel width.
#[derive(Debug, Clone)]
pub enum LeftPanelAction {
    Focus,
    Resize,
    ToggleProjectGroup {
        project_key: String,
    },
    ToggleWorkspaceGroup {
        project_key: String,
        group: String,
    },
    /// Fold or unfold a coordination's group.
    ToggleCoordinationGroup {
        team_id: String,
    },
    /// Pin or unpin a coordination group to the front of its project.
    TogglePinCoordinationGroup {
        team_id: String,
    },
    /// A subgroup heading (coordination group or folder) dropped onto
    /// another subgroup in its project: reorder the project's blocks.
    /// Block ids are `coord:<team>`, `folder:<name>` and `ungrouped`.
    CommitSubgroupDrop {
        project_key: String,
        source: String,
        target: String,
    },
    /// A coordination member card dropped onto another member: reorder
    /// the members within their group.
    CommitCoordinationMemberDrop {
        team_id: String,
        source_tab_id: usize,
        target_tab_id: usize,
    },
    PreviewWorkspaceDrop(Option<SidebarDragPreview>),
    CommitWorkspaceDrop {
        source_tab_id: usize,
        project_key: String,
        destination: Option<SidebarDropDestination>,
    },
    PreviewProjectDrop(Option<ProjectDragPreview>),
    CommitProjectDrop {
        source: String,
        target: Option<String>,
    },
    ToggleProjects,
    ToggleHiddenProjects,
    ToggleProjectsSearch,
    ClearProjectsSearch,
    /// Open or close the Projects header's sort menu.
    ToggleSortMenu,
    SetProjectSort(ProjectSortMode),
    /// Fold or unfold one status lane in one project.
    ToggleStatusLane {
        project_key: String,
        lane: super::sidebar_order::StatusLane,
    },
    SetWorkspaceSort(SidebarSortMode),
    ToggleWorkingOnTop,
    /// Show only one machine's projects (`All` shows every one).
    SetMachineFilter(super::machine_sidebar::MachineFilter),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarDragPreview {
    pub source_tab_id: usize,
    pub project_key: String,
    pub destination: SidebarDropDestination,
}

/// A project heading dragged over another project: it lands above that
/// project when moving up, below it when moving down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDragPreview {
    pub source: String,
    pub target: String,
}

/// Pinned projects first, in pin order (most recently pinned first);
/// the rest keep the order `order_projects` gave them. Applies in both
/// sort modes — pinning is an explicit order the sort must not undo.
pub(crate) fn order_pinned_first(projects: &mut [ProjectData], pinned: &[String]) {
    if pinned.is_empty() {
        return;
    }
    projects.sort_by_key(|project| {
        pinned
            .iter()
            .position(|key| *key == project.key)
            .unwrap_or(usize::MAX)
    });
}

/// Coordination groups in sidebar order: pinned first (pin order), then
/// the order the person dragged them into, then the order they arrived in.
pub(crate) fn order_coordination_groups(
    mut groups: Vec<super::panel_coordination::SidebarCoordination>,
    pinned: &[String],
    order: &[String],
) -> Vec<super::panel_coordination::SidebarCoordination> {
    groups.sort_by_key(|group| {
        (
            pinned
                .iter()
                .position(|key| *key == group.team_id)
                .unwrap_or(usize::MAX),
            order
                .iter()
                .position(|key| *key == group.team_id)
                .unwrap_or(usize::MAX),
        )
    });
    groups
}

/// Is this workspace row pinned? Identity is its root path (`cwd`), the
/// stable string the tab snapshot carries.
pub(crate) fn tab_is_pinned(tab: &TabData, pinned: &[String]) -> bool {
    pinned.iter().any(|root| root == &tab.cwd)
        || tab.git_root.as_ref().is_some_and(|root| {
            pinned
                .iter()
                .any(|pinned| pinned == &root.to_string_lossy().to_string())
        })
}

/// `projects` in the order the person arranged (`order`, project keys).
/// Projects not in it keep their own order after the arranged ones.
pub(crate) fn order_projects(projects: &mut [ProjectData], order: &[String]) {
    if order.is_empty() {
        return;
    }
    projects.sort_by_key(|project| {
        order
            .iter()
            .position(|key| *key == project.key)
            .unwrap_or(usize::MAX)
    });
}

/// Move `item` onto `target`'s place in `items` (a drag and drop): it lands
/// after the target when moving down or right, before it when moving up or
/// left. False when either is missing or nothing moves.
pub(crate) fn move_onto<T: PartialEq>(items: &mut Vec<T>, item: &T, target: &T) -> bool {
    let (Some(from), Some(to)) = (
        items.iter().position(|candidate| candidate == item),
        items.iter().position(|candidate| candidate == target),
    ) else {
        return false;
    };
    if from == to {
        return false;
    }
    let moved = items.remove(from);
    items.insert(to, moved);
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarDropDestination {
    Group(Option<String>),
    Tab {
        tab_id: usize,
        group: Option<String>,
    },
}

fn preview_bucket_tabs<'a>(
    tabs: &[&'a TabData],
    named_groups: &[String],
    bucket: Option<&str>,
    collapsed: bool,
    project_key: Option<&str>,
    preview: Option<&SidebarDragPreview>,
) -> Vec<&'a TabData> {
    let mut bucket_tabs: Vec<_> = tabs
        .iter()
        .copied()
        .filter(|tab| {
            if collapsed {
                return false;
            }
            match bucket {
                Some(name) => tab.group.as_deref() == Some(name),
                None => tab
                    .group
                    .as_deref()
                    .is_none_or(|name| !named_groups.iter().any(|group| group == name)),
            }
        })
        .collect();
    let Some(preview) = preview.filter(|preview| project_key == Some(preview.project_key.as_str()))
    else {
        return bucket_tabs;
    };
    bucket_tabs.retain(|tab| tab.id != preview.source_tab_id);
    let destination_group = match &preview.destination {
        SidebarDropDestination::Group(group) => group.as_deref(),
        SidebarDropDestination::Tab { group, .. } => group.as_deref(),
    };
    if bucket == destination_group {
        if let Some(source) = tabs
            .iter()
            .copied()
            .find(|tab| tab.id == preview.source_tab_id)
        {
            let insert_at = match &preview.destination {
                SidebarDropDestination::Group(_) => bucket_tabs.len(),
                SidebarDropDestination::Tab { tab_id, .. } => {
                    let target = bucket_tabs
                        .iter()
                        .position(|tab| tab.id == *tab_id)
                        .unwrap_or(bucket_tabs.len());
                    let source_was_above = tabs.iter().position(|tab| tab.id == source.id)
                        < tabs.iter().position(|tab| tab.id == *tab_id);
                    target + usize::from(source_was_above && target < bucket_tabs.len())
                }
            };
            bucket_tabs.insert(insert_at, source);
        }
    }
    bucket_tabs
}

pub use super::sidebar_order::{ProjectSortMode, SidebarSortMode};

/// The sidebar as a first-class View peer of the terminal pane area.
///
/// Owns all sidebar UI state (focus, menus, search/rename editors, scroll) and
/// a snapshot of the tab display data synced from WorkspaceView.  Rendering is
/// delegated to the existing `render_left_panel` function.
pub struct LeftPanelView {
    /// EntityId of the parent WorkspaceView — used for action dispatch targets.
    pub workspace_view_id: EntityId,
    pub ui_font: FamilyId,
    pub theme: Theme,
    /// Tab display snapshots — synced by WorkspaceView after every tab mutation.
    pub tabs: Vec<TabData>,
    pub projects: Vec<ProjectData>,
    pub hidden_projects: Vec<ProjectData>,
    /// Selected workspace row; standalone pages have no workspace selection.
    pub active_tab_id: Option<usize>,
    /// The active workspace's setup-script card, synced from the
    /// workspace view (config trust + init outcome).
    pub setup_card: Option<super::workspace_setup::SetupCardState>,
    /// The active workspace's launch profiles with running state.
    pub launch_profiles: Vec<super::workspace_setup::LaunchProfileRow>,
    /// The active workspace's named actions with running state.
    pub project_actions: Vec<super::workspace_setup::ProjectActionRow>,
    /// The active workspace's root (the Scripts section's root).
    pub scripts_root: Option<PathBuf>,
    /// The Scripts section is folded.
    pub scripts_collapsed: bool,
    /// When the active workspace has no saved profiles/actions, the
    /// package.json dev/start script offered instead (see
    /// `package_scripts`); synced alongside the rows above.
    pub dev_script_fallback: Option<super::package_scripts::DevScriptSuggestion>,
    // Sidebar UI state
    pub sidebar_focus: SidebarFocus,
    pub sidebar_menu_tab_id: Option<usize>,
    /// Open subgroup (folder) context menu: (project root, group name).
    pub sidebar_group_menu: Option<(String, String)>,
    /// The group menu's colour submenu is expanded.
    pub group_color_submenu_open: bool,
    pub sidebar_view_mode: SidebarViewMode,
    pub sidebar_search_editor: ViewHandle<crate::workspace::InputEditor>,
    pub sidebar_rename_editor: ViewHandle<crate::workspace::InputEditor>,
    pub tab_mouse_states: RefCell<HashMap<usize, MouseStateHandle>>,
    /// Per-tab drag state for dragging a tab into a split (one per tab_id).
    pub tab_drag_states: RefCell<HashMap<usize, DraggableState>>,
    pub sidebar_mouse_states: RefCell<HashMap<String, MouseStateHandle>>,
    /// Independently collapsed project containers, keyed by canonical root.
    pub collapsed_project_groups: HashSet<String>,
    pub collapsed_workspace_groups: HashSet<(String, String)>,
    /// Agent Coordination groups, and those folded (by team id).
    pub coordination: Vec<super::panel_coordination::SidebarCoordination>,
    pub collapsed_coordination: HashSet<String>,
    /// Coordination groups pinned to the front of their project (pin order,
    /// most recently pinned first), like pinned projects.
    pub pinned_coordination: Vec<String>,
    /// Coordination groups in the order the person dragged them into.
    pub coordination_order: Vec<String>,
    /// Per-team member order the person dragged members into.
    pub coordination_member_order: HashMap<String, Vec<usize>>,
    /// Per-team drag state for reordering coordination headings.
    pub coordination_drag_states: RefCell<HashMap<String, DraggableState>>,
    /// Per-project drag state for reordering folder headings.
    pub workspace_group_drag_states: RefCell<HashMap<String, DraggableState>>,
    /// Per-project order of its blocks (coordination groups, the
    /// ungrouped workspaces and named folders) as dragged into place.
    pub project_child_order: HashMap<String, Vec<String>>,
    pub sidebar_drag_preview: Option<SidebarDragPreview>,
    pub sidebar_drag_target_state: Arc<Mutex<Option<SidebarDragPreview>>>,
    /// Per-project drag state for reordering project headings.
    pub project_drag_states: RefCell<HashMap<String, DraggableState>>,
    pub project_drag_preview: Option<ProjectDragPreview>,
    /// Project keys in the order the person dragged them into; empty until
    /// they do.
    pub project_order: Vec<String>,
    /// Project roots pinned to the front, most recently pinned first.
    /// Uncapped: pinning is cheap and the lists are short.
    pub pinned_project_roots: Vec<String>,
    /// Workspace roots pinned into the Pinned section, pin order.
    pub pinned_workspace_roots: Vec<String>,
    /// Whole project list collapsed (the Projects section header stays).
    pub projects_collapsed: bool,
    pub hidden_projects_collapsed: bool,
    /// The Projects-header search icon expands into the filter input.
    pub projects_search_expanded: bool,
    /// Workspace ordering within each project group.
    pub sidebar_sort: SidebarSortMode,
    /// Order of the projects themselves.
    pub project_sort: ProjectSortMode,
    /// Workspaces whose agents are at work rise to the top of their list.
    pub working_on_top: bool,
    /// Which machine's projects show (the Projects header's machine filter).
    pub machine_filter: super::machine_sidebar::MachineFilter,
    /// The Projects header's sort menu is open.
    pub sort_menu_open: bool,
    /// Status lanes the person folded or unfolded against their default
    /// (Settled starts folded when Settings says so; the rest open).
    pub toggled_lanes: HashSet<(String, super::sidebar_order::StatusLane)>,
    /// Last activity and creation times the sort modes read.
    pub sidebar_times: super::sidebar_order::SidebarTimes,
    /// Generation guard for the agent-spinner tick loop below.
    pub spinner_tick_gen: u64,
    /// Frame counter for a running script action's spinner; advanced by
    /// the same tick loop while any action is running.
    pub script_spin_frame: usize,
    activity_notifications: HashMap<uuid::Uuid, (uuid::Uuid, u64, String)>,
    pub left_panel_scroll_state: ClippedScrollStateHandle,
    /// The panel's Resizable state — read at render time so text budgets track
    /// the CURRENT width and rows degrade gracefully instead of overflowing.
    pub panel_state: warpui::elements::ResizableStateHandle,
    /// This view's host window — used to read last-frame element positions
    /// from the position cache for width measurement.
    pub window_id: warpui_core::WindowId,
    /// The organisation menu anchored to the footer is open.
    pub org_menu_open: bool,
}

/// What the sidebar tells the workspace view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftPanelEvent {
    /// Redraw: the workspace's own drawing (overlays, phone catalog) reads
    /// sidebar state.
    Changed,
    /// A sidebar preference changed (sort): redraw and save it.
    PreferencesChanged,
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod truncate_tests {
    use std::collections::HashSet;

    use super::TabData;
    use super::{
        move_onto, order_pinned_first, order_projects, preview_bucket_tabs,
        project_group_is_collapsed, sort_group_tabs, tab_is_pinned, truncate_px, ProjectData,
        SidebarDragPreview, SidebarDropDestination, SidebarSortMode, SidebarUiState,
    };

    #[test]
    fn a_dropped_item_takes_the_targets_place_from_either_side() {
        let mut items = vec!["a", "b", "c", "d"];
        // Down/right: lands after the target.
        assert!(move_onto(&mut items, &"a", &"c"));
        assert_eq!(items, ["b", "c", "a", "d"]);
        // Up/left: lands before it.
        assert!(move_onto(&mut items, &"d", &"b"));
        assert_eq!(items, ["d", "b", "c", "a"]);
        assert!(!move_onto(&mut items, &"b", &"b"));
        assert!(!move_onto(&mut items, &"x", &"b"));
        assert_eq!(items, ["d", "b", "c", "a"]);
    }

    #[test]
    fn projects_follow_the_arranged_order_and_new_ones_come_after() {
        let project = |key: &str| ProjectData {
            key: key.to_string(),
            label: key.to_string(),
            groups: Vec::new(),
            group_colors: std::collections::HashMap::new(),
            hidden_groups: Vec::new(),
            icon: None,
            pinned: false,
            dev_running: false,
        };
        let mut projects = vec![project("/a"), project("/new"), project("/b"), project("/c")];
        order_projects(
            &mut projects,
            &["/c".to_string(), "/a".to_string(), "/b".to_string()],
        );
        let keys: Vec<&str> = projects
            .iter()
            .map(|project| project.key.as_str())
            .collect();
        assert_eq!(keys, ["/c", "/a", "/b", "/new"]);
        // Nothing arranged yet: the order they were opened in.
        let mut projects = vec![project("/b"), project("/a")];
        order_projects(&mut projects, &[]);
        assert_eq!(projects[0].key, "/b");
    }

    #[test]
    fn the_arranged_project_order_is_saved_and_older_saves_still_load() {
        let older: SidebarUiState = serde_json::from_str(r#"{"compact":true}"#).unwrap();
        assert!(older.project_order.is_empty() && older.compact);
        let saved = SidebarUiState {
            project_order: vec!["/c".into(), "/a".into()],
            ..Default::default()
        };
        let restored: SidebarUiState =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored.project_order, ["/c", "/a"]);
    }

    #[test]
    fn pinned_projects_float_first_in_pin_order_and_survive_a_round_trip() {
        let project = |key: &str| ProjectData {
            key: key.to_string(),
            label: key.to_string(),
            groups: Vec::new(),
            group_colors: std::collections::HashMap::new(),
            hidden_groups: Vec::new(),
            icon: None,
            pinned: false,
            dev_running: false,
        };
        let mut projects = vec![project("/a"), project("/b"), project("/c"), project("/d")];
        // "/c" pinned most recently, then "/a".
        order_pinned_first(&mut projects, &["/c".to_string(), "/a".to_string()]);
        let keys: Vec<&str> = projects
            .iter()
            .map(|project| project.key.as_str())
            .collect();
        assert_eq!(keys, ["/c", "/a", "/b", "/d"]);

        let saved = SidebarUiState {
            pinned_projects: vec!["/c".into()],
            pinned_workspaces: vec!["/work/wt/x".into()],
            ..Default::default()
        };
        let restored: SidebarUiState =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(restored.pinned_projects, ["/c"]);
        assert_eq!(restored.pinned_workspaces, ["/work/wt/x"]);

        let mut tab = test_tab(1, "WS");
        tab.cwd = "/work/wt/x".into();
        assert!(tab_is_pinned(&tab, &restored.pinned_workspaces));
        assert!(!tab_is_pinned(&tab, &[]));
    }

    pub(crate) fn test_tab(id: usize, label: &str) -> TabData {
        TabData {
            id,
            label: label.to_string(),
            workspace_id: None,
            branch_subtitle: None,
            group: None,
            color: None,
            is_running: false,
            title: label.to_string(),
            cwd: String::new(),
            project_key: None,
            project_label: None,
            purpose_label: String::new(),
            is_work_item: false,
            ai_tool: None,
            last_command: None,
            is_shared: false,
            agent_status: crate::workspace::worktree_status::WorktreeAgentStatus::Idle,
            agents: Vec::new(),
            diff_files: 0,
            diff_added: 0,
            diff_deleted: 0,
            pr: None,
            git_root: None,
            branch: None,
        }
    }

    #[test]
    fn opening_workspace_acknowledges_completion_without_clearing_live_attention() {
        use crate::workspace::worktree_status::{SidebarAgent, WorktreeAgentStatus as Status};
        let mut tab = test_tab(1, "Workspace");
        tab.agents = [
            Status::Review,
            Status::Permission,
            Status::Working {
                label: String::new(),
            },
        ]
        .into_iter()
        .map(|status| SidebarAgent {
            image: None,
            pane_id: uuid::Uuid::new_v4(),
            tool: None,
            base_status: Status::Idle,
            status,
            cli: true,
            activity_known: true,
        })
        .collect();
        tab.acknowledge_activity();
        assert_eq!(tab.agents[0].status, Status::Idle);
        assert_eq!(tab.agents[1].status, Status::Permission);
        assert!(matches!(tab.agents[2].status, Status::Working { .. }));
        assert_eq!(tab.agent_status, Status::Permission);
        assert_eq!(
            tab.agents[0].status.after_cli_event(Some("Stop"), false),
            Status::Idle
        );
    }

    #[test]
    fn opening_one_tab_only_clears_that_panes_review() {
        use crate::workspace::worktree_status::{SidebarAgent, WorktreeAgentStatus as Status};
        let mut tab = test_tab(1, "Workspace");
        let first = uuid::Uuid::new_v4();
        let second = uuid::Uuid::new_v4();
        tab.agents = [first, second]
            .into_iter()
            .map(|pane_id| SidebarAgent {
                image: None,
                pane_id,
                tool: None,
                base_status: Status::Idle,
                status: Status::Review,
                cli: true,
                activity_known: true,
            })
            .collect();
        tab.agent_status = Status::Review;
        tab.acknowledge_pane_activity(first);
        assert_eq!(tab.agents[0].status, Status::Idle);
        assert_eq!(tab.agents[1].status, Status::Review);
        assert_eq!(tab.agent_status, Status::Review);
    }

    #[test]
    fn drag_preview_moves_out_of_and_back_into_a_folder() {
        let mut source = test_tab(1, "Source");
        source.group = Some("Backend".into());
        let root = test_tab(2, "Root");
        let mut sibling = test_tab(3, "Sibling");
        sibling.group = Some("Backend".into());
        let tabs = [source, root, sibling];
        let refs: Vec<_> = tabs.iter().collect();
        let groups = ["Backend".to_string()];
        let ids = |bucket: Option<&str>, preview: &SidebarDragPreview| -> Vec<_> {
            preview_bucket_tabs(
                &refs,
                &groups,
                bucket,
                false,
                Some("/project"),
                Some(preview),
            )
            .iter()
            .map(|tab| tab.id)
            .collect()
        };
        let out = SidebarDragPreview {
            source_tab_id: 1,
            project_key: "/project".into(),
            destination: SidebarDropDestination::Tab {
                tab_id: 2,
                group: None,
            },
        };
        assert_eq!(ids(None, &out), [2, 1]);
        assert_eq!(ids(Some("Backend"), &out), [3]);
        let back = SidebarDragPreview {
            destination: SidebarDropDestination::Tab {
                tab_id: 3,
                group: Some("Backend".into()),
            },
            ..out
        };
        assert_eq!(ids(None, &back), [2]);
        assert_eq!(ids(Some("Backend"), &back), [3, 1]);
    }

    #[test]
    fn sort_manual_preserves_insertion_order() {
        let tabs = vec![
            test_tab(1, "zebra"),
            test_tab(2, "apple"),
            test_tab(3, "Mango"),
        ];
        let refs: Vec<&TabData> = tabs.iter().collect();
        let mut sorted = refs.clone();
        sort_group_tabs(
            &mut sorted,
            SidebarSortMode::Manual,
            true,
            &Default::default(),
        );
        let labels: Vec<_> = sorted.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(labels, ["zebra", "apple", "Mango"]);
    }

    #[test]
    fn sort_name_orders_case_insensitively() {
        let tabs = vec![
            test_tab(1, "zebra"),
            test_tab(2, "apple"),
            test_tab(3, "Mango"),
        ];
        let refs: Vec<&TabData> = tabs.iter().collect();
        let mut sorted = refs.clone();
        sort_group_tabs(
            &mut sorted,
            SidebarSortMode::Name,
            true,
            &Default::default(),
        );
        let labels: Vec<_> = sorted.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(labels, ["apple", "Mango", "zebra"]);
    }

    #[test]
    fn working_workspaces_rise_to_the_top_and_keep_their_order() {
        use super::super::worktree_status::WorktreeAgentStatus;
        let working = || WorktreeAgentStatus::Working {
            label: "Working".into(),
        };
        let mut tabs = vec![
            test_tab(1, "zebra"),
            test_tab(2, "apple"),
            test_tab(3, "Mango"),
            test_tab(4, "kiwi"),
        ];
        tabs[2].agent_status = working();
        tabs[3].agent_status = WorktreeAgentStatus::Permission;
        tabs[1].agent_status = WorktreeAgentStatus::Review;
        let refs: Vec<&TabData> = tabs.iter().collect();

        let mut manual = refs.clone();
        sort_group_tabs(
            &mut manual,
            SidebarSortMode::Manual,
            true,
            &Default::default(),
        );
        let labels: Vec<_> = manual.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Mango", "kiwi", "zebra", "apple"],
            "working, then the rest in their own order"
        );

        let mut by_name = refs.clone();
        sort_group_tabs(
            &mut by_name,
            SidebarSortMode::Name,
            true,
            &Default::default(),
        );
        let labels: Vec<_> = by_name.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(
            labels,
            ["kiwi", "Mango", "apple", "zebra"],
            "each part still by name"
        );

        // Done: back in its place.
        tabs[2].agent_status = WorktreeAgentStatus::Idle;
        tabs[3].agent_status = WorktreeAgentStatus::Idle;
        let mut settled: Vec<&TabData> = tabs.iter().collect();
        sort_group_tabs(
            &mut settled,
            SidebarSortMode::Manual,
            true,
            &Default::default(),
        );
        let labels: Vec<_> = settled.iter().map(|tab| tab.label.as_str()).collect();
        assert_eq!(labels, ["zebra", "apple", "Mango", "kiwi"]);
    }

    #[test]
    fn short_strings_pass_through() {
        assert_eq!(truncate_px("~", 200.0, 15.5), "~");
        assert_eq!(truncate_px("dragent", 200.0, 15.5), "dragent");
    }

    #[test]
    fn long_titles_ellipsize_at_min_panel_width() {
        // MIN_PANEL_WIDTH (180) leaves ~76px for the title → must shrink.
        let t = truncate_px("betahealthtech-ui", 76.0, 15.5);
        assert!(t.ends_with('…'), "expected ellipsis: {t}");
        assert!(t.chars().count() < "betahealthtech-ui".chars().count());
    }

    #[test]
    fn subtitle_fits_one_line_at_min_width() {
        // The exact string from the bug screenshot that wrapped onto 3 lines.
        let s = truncate_px("git pull origin c...", 78.0, 11.5);
        // ~78px at 11.5px font ≈ 12 chars — must be truncated, not wrapped.
        assert!(s.chars().count() <= 13, "still too long: {s}");
        assert!(s.ends_with('…'));
    }

    #[test]
    fn budget_never_underflows() {
        // Degenerate widths keep a minimum 4-char budget instead of panicking.
        let t = truncate_px("abcdefgh", 1.0, 15.5);
        assert_eq!(t.chars().count(), 4); // 3 chars + ellipsis
    }

    #[test]
    fn project_groups_collapse_independently_and_search_reveals_matches() {
        let collapsed = HashSet::from(["/project/a".to_string()]);

        assert!(project_group_is_collapsed(
            Some("/project/a"),
            "",
            &collapsed
        ));
        assert!(!project_group_is_collapsed(
            Some("/project/b"),
            "",
            &collapsed
        ));
        assert!(!project_group_is_collapsed(
            Some("/project/a"),
            "develop",
            &collapsed
        ));
    }
}

/// Re-exported area modules; existing super::left_panel paths keep
/// working. Canonical homes are the panel modules.
pub(crate) use super::panel_nav::*;
pub(crate) use super::panel_tabs::*;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct SidebarUiState {
    project_order: Vec<String>,
    #[serde(default)]
    pinned_projects: Vec<String>,
    #[serde(default)]
    pinned_workspaces: Vec<String>,
    collapsed_projects: HashSet<String>,
    collapsed_groups: HashSet<(String, String)>,
    projects_collapsed: bool,
    hidden_projects_collapsed: bool,
    /// Older saves: workspaces sorted by name (before the sort menu).
    #[serde(default)]
    sort_by_name: bool,
    #[serde(default)]
    workspace_sort: Option<SidebarSortMode>,
    #[serde(default)]
    project_sort: ProjectSortMode,
    #[serde(default = "working_on_top_default")]
    working_on_top: bool,
    #[serde(default)]
    machine_filter: super::machine_sidebar::MachineFilter,
    scroll: f32,
    search_expanded: bool,
    compact: bool,
}

fn working_on_top_default() -> bool {
    true
}

impl LeftPanelView {
    /// `projects` in sidebar order: the person's arranged order, then the
    /// chosen sort mode, then pinned projects first (pins win in every mode).
    pub(crate) fn arrange_projects(&self, projects: &mut [ProjectData]) {
        order_projects(projects, &self.project_order);
        super::sidebar_order::sort_projects(
            projects,
            self.project_sort,
            &self.tabs,
            &self.sidebar_times,
        );
        order_pinned_first(projects, &self.pinned_project_roots);
    }

    /// Take the new sidebar rows, stamping the workspaces where something
    /// just started (feeds the "Recent activity" sort).
    pub(crate) fn set_tabs(&mut self, tabs: Vec<TabData>) {
        self.sidebar_times.note_activity(&self.tabs, &tabs);
        self.tabs = tabs;
    }

    pub(crate) fn persist_ui(&self) -> String {
        serde_json::to_string(&SidebarUiState {
            project_order: self.project_order.clone(),
            pinned_projects: self.pinned_project_roots.clone(),
            pinned_workspaces: self.pinned_workspace_roots.clone(),
            collapsed_projects: self.collapsed_project_groups.clone(),
            collapsed_groups: self.collapsed_workspace_groups.clone(),
            projects_collapsed: self.projects_collapsed,
            hidden_projects_collapsed: self.hidden_projects_collapsed,
            sort_by_name: self.sidebar_sort == SidebarSortMode::Name,
            workspace_sort: Some(self.sidebar_sort),
            project_sort: self.project_sort,
            working_on_top: self.working_on_top,
            machine_filter: self.machine_filter.clone(),
            scroll: self.left_panel_scroll_state.scroll_start().as_f32(),
            search_expanded: self.projects_search_expanded,
            compact: self.sidebar_view_mode == SidebarViewMode::Compact,
        })
        .unwrap_or_default()
    }

    /// Pin or unpin one root in a pin list: pinning puts it first (most
    /// recently pinned first), unpinning removes it. Returns the new state.
    fn toggle_pin(list: &mut Vec<String>, root: &str) -> bool {
        if let Some(position) = list.iter().position(|pinned| pinned == root) {
            list.remove(position);
            false
        } else {
            list.insert(0, root.to_string());
            true
        }
    }

    pub(crate) fn toggle_pin_project(&mut self, root: &str) -> bool {
        Self::toggle_pin(&mut self.pinned_project_roots, root)
    }

    pub(crate) fn toggle_pin_workspace(&mut self, root: &str) -> bool {
        Self::toggle_pin(&mut self.pinned_workspace_roots, root)
    }

    pub(crate) fn project_is_pinned(&self, root: &str) -> bool {
        self.pinned_project_roots
            .iter()
            .any(|pinned| pinned == root)
    }

    pub(crate) fn workspace_is_pinned(&self, root: &str) -> bool {
        self.pinned_workspace_roots
            .iter()
            .any(|pinned| pinned == root)
    }

    /// Move project `source` onto `target`'s place in the sidebar. Hidden
    /// projects keep their place in the saved order after the shown ones.
    pub(crate) fn move_project(&mut self, source: &str, target: &str) -> bool {
        // Dragging arranges by hand: the order on screen becomes the manual
        // order the drop then edits.
        self.project_sort = ProjectSortMode::Manual;
        let mut order: Vec<String> = self
            .projects
            .iter()
            .map(|project| project.key.clone())
            .collect();
        if !move_onto(&mut order, &source.to_string(), &target.to_string()) {
            return false;
        }
        order.extend(
            self.project_order
                .iter()
                .filter(|key| !order.contains(key))
                .cloned()
                .collect::<Vec<_>>(),
        );
        self.project_order = order;
        let mut projects = std::mem::take(&mut self.projects);
        self.arrange_projects(&mut projects);
        self.projects = projects;
        true
    }

    pub(crate) fn restore_ui(&mut self, json: &str) {
        let Ok(state) = serde_json::from_str::<SidebarUiState>(json) else {
            return;
        };
        self.project_order = state.project_order;
        self.pinned_project_roots = state.pinned_projects;
        self.pinned_workspace_roots = state.pinned_workspaces;
        self.collapsed_project_groups = state.collapsed_projects;
        self.collapsed_workspace_groups = state.collapsed_groups;
        self.projects_collapsed = state.projects_collapsed;
        self.hidden_projects_collapsed = state.hidden_projects_collapsed;
        self.projects_search_expanded = state.search_expanded;
        self.sidebar_view_mode = if state.compact {
            SidebarViewMode::Compact
        } else {
            SidebarViewMode::List
        };
        self.left_panel_scroll_state
            .scroll_to(warpui_core::units::Pixels::new(state.scroll));
        self.sidebar_sort = state.workspace_sort.unwrap_or(if state.sort_by_name {
            SidebarSortMode::Name
        } else {
            SidebarSortMode::Manual
        });
        self.project_sort = state.project_sort;
        self.working_on_top = state.working_on_top;
        self.machine_filter = state.machine_filter;
    }
}
