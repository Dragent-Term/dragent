// Panel tab rows, menus, and helpers.
//!
//! Moved verbatim; same behavior.

//!  session sidebar — search, tab list, context menus, colors.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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
    AcceptedByDropTarget, DispatchEventResult, Draggable, DraggableState, EventHandler, Hoverable,
    MouseStateHandle,
};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon, ICON_SIZE_SM};
use crate::theme::Theme;

use super::left_panel::{
    sidebar_mouse, tab_drag, LeftPanelAction, ProjectData, SidebarDragPreview,
    SidebarDropDestination, SidebarSortMode, TabData, FONT_MENU_SECTION,
};
use super::panel_nav::{menu_item, menu_separator, render_color_strip};
pub(crate) use super::panel_tabs_preview::{hover_card_preview, project_menus_preview};
use super::sidebar::{tab_color_options, SidebarFocus, SidebarViewMode};
use super::WorkspaceAction;

pub struct LeftPanelProps<'a> {
    pub ui_font: FamilyId,
    pub theme: &'a Theme,
    pub workspace_view_id: EntityId,
    pub tabs: &'a [TabData],
    pub projects: &'a [ProjectData],
    /// The active workspace's setup-script card, when it has one.
    pub setup_card: Option<&'a super::workspace_setup::SetupCardState>,
    /// The tab its last run is in, while that is open.
    pub setup_terminal: Option<usize>,
    /// The active workspace's launch profiles (Scripts section).
    pub launch_profiles: &'a [super::workspace_setup::LaunchProfileRow],
    /// The active workspace's named actions (Scripts section).
    pub project_actions: &'a [super::workspace_setup::ProjectActionRow],
    /// Spinner frame for a running Scripts-section action row.
    pub script_spin_frame: usize,
    /// The active workspace's root (the Scripts section's root).
    pub scripts_root: Option<&'a std::path::Path>,
    /// The Scripts section is folded.
    pub scripts_collapsed: bool,
    /// The package.json dev/start script offered when the active
    /// workspace has no saved profiles or actions (Scripts section).
    pub dev_script_fallback: Option<&'a super::package_scripts::DevScriptSuggestion>,
    pub hidden_projects: &'a [ProjectData],
    pub active_tab_id: Option<usize>,
    pub search: &'a str,
    pub view_mode: SidebarViewMode,
    pub menu_tab_id: Option<usize>,
    pub sidebar_focus: SidebarFocus,
    pub search_editor: &'a ViewHandle<crate::workspace::InputEditor>,
    pub rename_editor: &'a ViewHandle<crate::workspace::InputEditor>,
    /// The subgroup currently being renamed inline, if any.
    pub renaming_group: Option<&'a (String, String)>,
    pub tab_mouse_states: &'a RefCell<HashMap<usize, MouseStateHandle>>,
    pub tab_drag_states: &'a RefCell<HashMap<usize, DraggableState>>,
    pub sidebar_mouse_states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub collapsed_project_groups: &'a HashSet<String>,
    pub collapsed_workspace_groups: &'a HashSet<(String, String)>,
    pub coordination: &'a [super::coordination_row::SidebarCoordination],
    pub without_rows: &'a HashSet<usize>,
    /// Per-project block order (the ungrouped workspaces and
    /// named folders) as dragged into place.
    pub project_child_order: &'a HashMap<String, Vec<String>>,
    /// Per-folder drag state for reordering folder headings.
    pub workspace_group_drag_states: &'a RefCell<HashMap<String, DraggableState>>,
    pub drag_preview: Option<&'a super::left_panel::SidebarDragPreview>,
    pub drag_target_state: &'a Arc<Mutex<Option<SidebarDragPreview>>>,
    pub project_drag_states: &'a RefCell<HashMap<String, DraggableState>>,
    pub project_drag_preview: Option<&'a super::left_panel::ProjectDragPreview>,
    /// Workspace roots pinned into the Pinned section (pin order).
    pub pinned_workspace_roots: &'a [String],
    pub(crate) chats: &'a super::chat_list::Shown,
    pub(crate) chats_folded: bool,
    pub(crate) chats_state: &'a super::chat_list::SectionState,
    pub(crate) custom_agents: &'a [super::CustomAgentDefinition],
    pub projects_collapsed: bool,
    pub hidden_projects_collapsed: bool,
    pub projects_search_expanded: bool,
    pub sort_mode: SidebarSortMode,
    pub working_on_top: bool,
    /// Which machine's projects show (the Projects header's machine filter).
    pub machine_filter: &'a super::machine_sidebar::MachineFilter,
    /// The sort button lights up: its menu is open or a sort is chosen.
    pub sort_active: bool,
    pub sidebar_times: &'a super::sidebar_order::SidebarTimes,
    /// Status lanes inside each project, when Settings turns them on.
    pub status_lanes: Option<super::sidebar_order::LaneOptions>,
    pub toggled_lanes: &'a HashSet<(String, super::sidebar_order::StatusLane)>,
    pub scroll_state: ClippedScrollStateHandle,
    /// Fallback panel width (from the resizable state) used until the first
    /// real measurement lands in the position cache.
    pub panel_width: f32,
    /// Host window id — lets render read last-frame element bounds so rows
    /// size against the REAL rendered width, not a stale resizable value.
    pub window_id: warpui_core::WindowId,
}

/// Truncate `s` with an ellipsis so it fits roughly `avail_px` at `font_px`.
/// Uses an average glyph width of ~0.55 × font size (sans-serif heuristic).
/// NOTE: tab rows no longer pre-trim with this — they rely on the framework's
/// pixel-exact ellipsis clip. Kept for potential non-critical labels + tests.
#[allow(dead_code)]
pub(crate) fn truncate_px(s: &str, avail_px: f32, font_px: f32) -> String {
    let char_w = (font_px * 0.55).max(1.0);
    let budget = ((avail_px / char_w).floor() as usize).max(4);
    if s.chars().count() <= budget {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(budget.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

pub(crate) fn tab_matches_search(tab: &TabData, search: &str) -> bool {
    if search.is_empty() {
        return true;
    }
    contains_lowercased(&tab.label, search)
        || contains_lowercased(&tab.purpose_label, search)
        || contains_lowercased(&tab.title, search)
        || contains_lowercased(&tab.cwd, search)
}

/// `haystack.to_lowercase().contains(needle)` for an already-lowercased
/// needle, without allocating when the haystack is ASCII (the sidebar filter
/// runs this for every row on every sidebar render).
pub(crate) fn contains_lowercased(haystack: &str, needle: &str) -> bool {
    if !haystack.is_ascii() {
        return haystack.to_lowercase().contains(needle);
    }
    let (hay, pat) = (haystack.as_bytes(), needle.as_bytes());
    if pat.is_empty() {
        return true;
    }
    if pat.len() > hay.len() {
        return false;
    }
    hay.windows(pat.len()).any(|window| {
        window
            .iter()
            .zip(pat)
            .all(|(h, p)| h.to_ascii_lowercase() == *p)
    })
}

pub(crate) fn sort_group_tabs(
    tabs: &mut Vec<&TabData>,
    sort_mode: SidebarSortMode,
    working_on_top: bool,
    times: &super::sidebar_order::SidebarTimes,
) {
    // Workspaces whose agents are at work rise to the top of their project
    // (and folder) when asked; the sorts are stable, so a workspace goes
    // back to its place when its agents stop.
    super::sidebar_order::sort_workspaces(tabs, sort_mode, working_on_top, times);
}

/// An agent in the workspace is working, or stopped mid-task for the
/// person's permission.
pub(crate) fn is_at_work(tab: &TabData) -> bool {
    use super::worktree_status::WorktreeAgentStatus::{Permission, Working};
    matches!(tab.agent_status, Working { .. } | Permission)
        || tab
            .agents
            .iter()
            .any(|agent| matches!(agent.status, Working { .. } | Permission))
}

pub(crate) fn project_group_is_collapsed(
    project_key: Option<&str>,
    search: &str,
    collapsed_project_groups: &HashSet<String>,
) -> bool {
    search.is_empty() && project_key.is_some_and(|key| collapsed_project_groups.contains(key))
}

/// Compact status dot; the workspace icon tile owns the working animation.
pub(crate) fn worktree_activity_indicator(
    status: &super::worktree_status::WorktreeAgentStatus,
    theme: &Theme,
) -> Box<dyn Element> {
    Container::new(
        ConstrainedBox::new(Empty::new().finish())
            .with_width(6.0)
            .with_height(6.0)
            .finish(),
    )
    .with_background_color(status.color(theme))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
    .finish()
}

/// Checkout-scoped details; rendering never runs Git or host I/O.
/// Compact: the title with its status, the branch with its changes, the
/// agents, and the pull request when there is one, one line each.
pub(crate) fn worktree_hover_card(
    tab: &TabData,
    theme: &Theme,
    font: FamilyId,
    workspace_id: EntityId,
    branch_mouse: MouseStateHandle,
) -> Box<dyn Element> {
    use super::worktree_status::{SidebarPrChecks, WorktreeAgentStatus};
    let line = |value: String, size: f32, color: ColorU| -> Box<dyn Element> {
        Text::new(value, font, crate::theme::text_size(size))
            .with_color(color)
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish()
    };
    // The card exists to show what the row cuts short: these wrap.
    let wrap = |value: String, size: f32, color: ColorU| -> Box<dyn Element> {
        Text::new(value, font, crate::theme::text_size(size))
            .with_color(color)
            .soft_wrap(true)
            .finish()
    };
    let dot = |color: ColorU| -> Box<dyn Element> {
        Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(6.0)
                .with_height(6.0)
                .finish(),
        )
        .with_background_color(color)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
        .finish()
    };
    let (status, status_color) = match &tab.agent_status {
        WorktreeAgentStatus::Idle => (crate::i18n::translate("workspace.panel_tabs.status-idle", "Idle"), theme.sub_text()),
        WorktreeAgentStatus::Working { .. } => (crate::i18n::translate("workspace.panel_tabs.status-working", "Working"), super::worktree_status::WORKING_AMBER),
        WorktreeAgentStatus::Permission => (
            crate::i18n::translate("workspace.panel_tabs.status-needs-input", "Needs input"),
            super::worktree_status::needs_input_color(theme),
        ),
        WorktreeAgentStatus::Failed => (crate::i18n::translate("workspace.panel_tabs.status-failed", "Failed"), theme.ui_red()),
        WorktreeAgentStatus::Review => (crate::i18n::translate("workspace.panel_tabs.status-review", "Review"), theme.ui_green()),
    };
    let status_pill = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(4.0)
            .with_child(dot(status_color))
            .with_child(line(status.into(), 10.0, theme.sub_text()))
            .finish(),
    )
    .with_padding_left(6.0)
    .with_padding_right(7.0)
    .with_padding_top(2.0)
    .with_padding_bottom(2.0)
    .with_background_color(theme.surface_1())
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
    .finish();
    let mut content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(7.0)
        .with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(8.0)
                .with_child(
                    Expanded::new(1.0, wrap(tab.label.clone(), 12.5, theme.main_text())).finish(),
                )
                .with_child(status_pill)
                .finish(),
        );

    // What it does or asks, which the row may have cut.
    let folder = std::path::Path::new(&tab.cwd);
    let mut says = tab
        .agents
        .iter()
        .filter(|agent| agent.status == tab.agent_status)
        .filter_map(|agent| super::agent_now::Says::of(&agent.status, &agent.now.now, folder));
    if let Some(says) = says.next() {
        content = content.with_child(wrap(says.words().to_string(), 11.0, theme.sub_text()));
    }

    // Branch (click to rename) and its changes.
    let clean = tab.diff_files == 0 && tab.diff_added == 0 && tab.diff_deleted == 0;
    let changes: Box<dyn Element> = if clean {
        Empty::new().finish()
    } else {
        Flex::row()
            .with_spacing(4.0)
            .with_child(line(format!("+{}", tab.diff_added), 10.5, theme.ui_green()))
            .with_child(line(format!("−{}", tab.diff_deleted), 10.5, theme.ui_red()))
            .finish()
    };
    let branch_label = tab.branch.clone().unwrap_or_else(|| crate::i18n::translate("workspace.panel_tabs.no-branch", "No branch").into());
    let root = tab.git_root.clone();
    let has_branch = tab.branch.is_some();
    let branch = Hoverable::new(branch_mouse, move |state| {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(5.0)
            .with_child(
                Container::new(render_icon(AppIcon::GitBranch, theme.disabled_text(), 11.0))
                    .with_padding_top(2.0)
                    .finish(),
            )
            .with_child(
                Expanded::new(1.0, wrap(branch_label.clone(), 11.0, theme.sub_text())).finish(),
            );
        if has_branch && state.is_hovered() {
            row = row.with_child(render_icon(AppIcon::Edit, theme.sub_text(), 11.0));
        }
        Container::new(row.finish())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
            .with_background_color(if has_branch && state.is_hovered() {
                theme.accent_overlay()
            } else {
                ColorU::transparent_black()
            })
            .finish()
    })
    .on_click({
        let branch = tab.branch.clone().unwrap_or_default();
        move |ctx, _, _| {
            if let Some(root) = root.as_ref().filter(|_| !branch.is_empty()) {
                ctx.dispatch_typed_action_for(
                    workspace_id,
                    WorkspaceAction::RenameWorktreeBranch {
                        root: root.clone(),
                        branch: branch.clone(),
                    },
                );
            }
        }
    })
    .with_cursor(Cursor::PointingHand)
    .finish();
    content = content.with_child(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(8.0)
            .with_child(Expanded::new(1.0, branch).finish())
            .with_child(changes)
            .finish(),
    );

    if let Some(root) = &tab.git_root {
        if let Some(remote) = crate::remote_fs::resolve(root) {
            let machine = crate::remote_fs::machine_name(root).unwrap_or(remote.machine_id);
            content = content.with_child(wrap(crate::i18n::translate_fmt("workspace.panel_tabs.on-machine", "On {machine}", &[("machine", machine.as_str())]), 10.5, theme.sub_text()));
        }
    }

    // Agents: a small overlapping pile and a count.
    if !tab.agents.is_empty() {
        const VISIBLE: usize = 4;
        const SIDE: f32 = 18.0;
        const STEP: f32 = 13.0;
        let count = tab.agents.len().min(VISIBLE);
        let mut pile = Stack::new().with_child(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(SIDE + (count - 1) as f32 * STEP)
                .with_height(SIDE)
                .finish(),
        );
        for (index, agent) in tab.agents.iter().take(VISIBLE).enumerate() {
            use warpui_core::assets::asset_cache::AssetSource;
            use warpui_core::image_cache::CacheOption;
            let source = match &agent.image {
                Some(super::AgentImage::Bundled(path)) => Some(AssetSource::Bundled { path }),
                Some(super::AgentImage::File(path)) => {
                    Some(AssetSource::LocalFile { path: path.clone() })
                }
                None => None,
            };
            let artwork = match source {
                Some(source) => ConstrainedBox::new(
                    warpui::elements::Image::new(source, CacheOption::BySize)
                        .contain()
                        .finish(),
                )
                .with_width(11.0)
                .with_height(11.0)
                .finish(),
                None => match agent.tool {
                    Some(tool) => render_icon(
                        crate::console::ai_toolbar::brand_icon(tool),
                        theme.main_text(),
                        10.0,
                    ),
                    None => render_icon(AppIcon::Agent, theme.sub_text(), 10.0),
                },
            };
            let avatar = Container::new(
                ConstrainedBox::new(Align::new(artwork).finish())
                    .with_width(SIDE - 2.0)
                    .with_height(SIDE - 2.0)
                    .finish(),
            )
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.surface_2()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(SIDE / 2.0)))
            .finish();
            // Each opens its own tab.
            let pane = agent.pane_id.to_string();
            let root = std::path::PathBuf::from(&tab.cwd);
            let avatar = EventHandler::new(avatar)
                .on_left_mouse_down(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::OpenCoordinationPane {
                            pane: pane.clone(),
                            workspace: Some(root.clone()),
                        },
                    );
                    DispatchEventResult::StopPropagation
                })
                .finish();
            pile = pile.with_positioned_child(
                avatar,
                OffsetPositioning::offset_from_parent(
                    vec2f(index as f32 * STEP, 0.0),
                    ParentOffsetBounds::Unbounded,
                    ParentAnchor::TopLeft,
                    ChildAnchor::TopLeft,
                ),
            );
        }
        let working = tab
            .agents
            .iter()
            .filter(|agent| matches!(agent.status, WorktreeAgentStatus::Working { .. }))
            .count();
        let sessions = tab.agents.len();
        let label = match (working, sessions) {
            (0, 1) => crate::i18n::translate("workspace.panel_tabs.1-agent", "1 agent").to_string(),
            (0, n) => crate::i18n::translate_fmt("workspace.panel_tabs.agents-other", "{count} agents", &[("count", &n.to_string())]),
            (w, n) if w == n => crate::i18n::translate_fmt("workspace.status_awake.working-other", "{count} working", &[("count", &w.to_string())]),
            (w, n) => crate::i18n::translate_fmt("workspace.panel_tabs.working-agents", "{working} working · {total} agents", &[("working", &w.to_string()), ("total", &n.to_string())]),
        };
        content = content.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(7.0)
                .with_child(pile.finish())
                .with_child(Expanded::new(1.0, line(label, 10.5, theme.sub_text())).finish())
                .finish(),
        );
    }

    // The pull request on one line, its checks as a dot.
    if let Some(pr) = &tab.pr {
        let checks = match pr.checks {
            SidebarPrChecks::Passing => theme.ui_green(),
            SidebarPrChecks::Failing => theme.ui_red(),
            SidebarPrChecks::Pending => super::worktree_status::WORKING_AMBER,
            SidebarPrChecks::None => theme.disabled_text(),
        };
        let draft = if pr.is_draft { crate::i18n::translate("workspace.panel_tabs.draft-suffix", " · draft") } else { "".to_string() };
        content = content.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Start)
                .with_spacing(5.0)
                .with_child(
                    Container::new(render_icon(AppIcon::PullRequest, theme.sub_text(), 11.0))
                        .with_padding_top(2.0)
                        .finish(),
                )
                .with_child(
                    Expanded::new(
                        1.0,
                        wrap(
                            format!("#{} {}{draft}", pr.number, pr.title),
                            11.0,
                            theme.main_text(),
                        ),
                    )
                    .finish(),
                )
                .with_child(Container::new(dot(checks)).with_padding_top(5.0).finish())
                .finish(),
        );
    }
    let card = Container::new(
        ConstrainedBox::new(content.finish())
            .with_width(crate::theme::scaled(236.0))
            .finish(),
    )
    .with_padding_left(12.0)
    .with_padding_right(12.0)
    .with_padding_top(10.0)
    .with_padding_bottom(10.0)
    .with_background_color(theme.popover_background())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
    .finish();
    EventHandler::new(card)
        .on_mouse_in(|_, _, _| DispatchEventResult::StopPropagation, None)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .on_left_mouse_up(|_, _, _| DispatchEventResult::StopPropagation)
        .finish()
}

pub(crate) fn render_tab_row(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    tab: &TabData,
    is_active: bool,
    is_renaming: bool,
    menu_open: bool,
    view_mode: SidebarViewMode,
    rename_editor: &ViewHandle<crate::workspace::InputEditor>,
    mouse_state: MouseStateHandle,
    drag_state: DraggableState,
    drag_target_state: Arc<Mutex<Option<SidebarDragPreview>>>,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    depth: usize,
) -> Box<dyn Element> {
    // Soft-card metrics: full-bleed rows, no dividers. Text is NOT pre-trimmed
    // by character estimates — the title/subtitle receive the remaining flex
    // width and the framework's ellipsis clip cuts only when text overflows.
    let tab_id = tab.id;
    let navigation_workspace_id = tab.workspace_id;
    let project_key = tab.project_key.clone();
    let accepted_project_key = project_key.clone();
    let preview_project_key = project_key.clone();
    let preview_target_state = drag_target_state.clone();
    let label = tab.label.clone();
    let branch_subtitle = if navigation_workspace_id.is_some() {
        None
    } else {
        tab.branch_subtitle.clone()
    };
    let running = tab.is_running && navigation_workspace_id.is_none();
    let is_shared = tab.is_shared;
    let v_pad = if view_mode == SidebarViewMode::Compact {
        5.0
    } else {
        7.0
    };
    let text_color = theme.main_text();

    // Resolve the card's content once; the Hoverable closure below rebuilds
    // the subtree on hover so the row actions can reveal themselves.
    let (tile_icon, tile_icon_color, title_text) = if navigation_workspace_id.is_some() {
        (AppIcon::GitBranch, None, label.clone())
    } else if let Some(ai_tool) = &tab.ai_tool {
        let (icon, color) = match ai_tool {
            crate::console::ai_toolbar::AiTool::Claude => {
                (AppIcon::ClaudeLogo, ColorU::new(204, 120, 92, 255))
            }
            other => (crate::console::ai_toolbar::brand_icon(*other), text_color),
        };
        (icon, Some(color), label.clone())
    } else {
        let is_settings_tab = tab.last_command.as_deref() == Some("settings");
        let (icon, purpose) = if tab.is_work_item {
            (AppIcon::Agent, label.clone())
        } else if is_settings_tab {
            (AppIcon::Settings, crate::i18n::translate("workspace.panel_tabs.settings", "Settings").to_string())
        } else {
            let purpose = tab.purpose_label.clone();
            let icon = match purpose.as_str() {
                "Agent" => AppIcon::Agent,
                "Terminal" | "SSH" => AppIcon::Terminal,
                "GitHub" => AppIcon::GitBranch,
                _ => AppIcon::Code,
            };
            let purpose = match purpose.as_str() {
                "Agent" => crate::i18n::translate("workspace.panel_tabs.purpose-agent", "Agent"),
                "Terminal" => crate::i18n::translate("workspace.panel_tabs.purpose-terminal", "Terminal"),
                _ => purpose,
            };
            (icon, purpose)
        };
        (icon, None, purpose)
    };

    let menu_key = format!("menu_{tab_id}");
    let close_key = format!("close_{tab_id}");
    // A workspace shows as the same card a coordination's workspaces use.
    let card_agents = super::panel_coordination::one_per_kind(&tab.agents);
    let card_agent_mice: Vec<MouseStateHandle> = card_agents
        .iter()
        .map(|agent| {
            sidebar_mouse(
                sidebar_mouse_states,
                &format!("coordination_agent:{}", agent.pane_id),
            )
        })
        .collect();
    let card_menu_mouse = sidebar_mouse(sidebar_mouse_states, &menu_key);
    let card_close_mouse = sidebar_mouse(sidebar_mouse_states, &close_key);
    let card_answer_mice = ["allow", "open"]
        .map(|button| sidebar_mouse(sidebar_mouse_states, &format!("{button}_{tab_id}")));
    let card_root = std::path::PathBuf::from(&tab.cwd);

    let row_click = Hoverable::new(mouse_state, move |state| {
        let hovered = state.is_hovered();
        if navigation_workspace_id.is_some() && !is_renaming {
            let card = super::panel_coordination::workspace_card(
                &super::panel_coordination::CardFace {
                    theme: *theme,
                    ui: ui_font,
                    workspace_id,
                    tab_id,
                    navigation: navigation_workspace_id,
                    is_active,
                    menu_open,
                    hovered,
                    title: &label,
                    status: &tab.agent_status,
                    stage: super::work_stage::Stage::of(tab),
                    diff: (tab.diff_added, tab.diff_deleted),
                    agents: &card_agents,
                    workspace_root: &card_root,
                    depth,
                },
                &super::panel_coordination::CardMice {
                    menu: &card_menu_mouse,
                    close: &card_close_mouse,
                    agents: &card_agent_mice,
                    answer: &card_answer_mice,
                },
            );
            return if hovered && !menu_open {
                Stack::new()
                    .with_child(card)
                    .with_positioned_overlay_child(
                        worktree_hover_card(
                            tab,
                            theme,
                            ui_font,
                            workspace_id,
                            sidebar_mouse(sidebar_mouse_states, &format!("hover_branch_{tab_id}")),
                        ),
                        OffsetPositioning::offset_from_parent(
                            vec2f(0.0, 0.0),
                            ParentOffsetBounds::WindowByPosition,
                            ParentAnchor::TopRight,
                            ChildAnchor::TopLeft,
                        ),
                    )
                    .finish()
            } else {
                card
            };
        }
        let bg = if is_active || hovered {
            theme.sidebar_row_hover()
        } else {
            ColorU::transparent_black()
        };

        // Accent edge flush with the card's left side.
        let accent_pill = Container::new(
            ConstrainedBox::new(Empty::new().finish())
                .with_width(3.0)
                .with_height(24.0)
                .finish(),
        )
        .with_background_color(ColorU::transparent_black())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
        // The icon tile starts under its project's or folder's icon.
        .with_margin_right(super::panel_nav::tree_lead(depth) - 3.0)
        .finish();

        // Icon tile gives the card its visual anchor.
        let tile_bg = theme.surface_2();
        let tile_icon_tint = tile_icon_color.unwrap_or(text_color);
        let icon_tile = if navigation_workspace_id.is_some() {
            super::workspace_activity::workspace_icon_tile(
                tile_icon,
                tile_icon_tint,
                tile_bg,
                &tab.agent_status,
                theme.accent,
                theme,
            )
        } else {
            Container::new(
                ConstrainedBox::new(
                    Align::new(render_icon(
                        tile_icon,
                        tile_icon_tint,
                        super::workspace_activity::TILE_ICON,
                    ))
                    .finish(),
                )
                .with_width(super::workspace_activity::TILE_SIDE)
                .with_height(super::workspace_activity::TILE_SIDE)
                .finish(),
            )
            .with_background_color(tile_bg)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .finish()
        };

        // Title line: directory name, then the share glyph and the running
        // indicator (glow ring + dot). The title gets the flexible portion of
        // this row, while trailing status icons retain their fixed width.
        let title_text_el = Expanded::new(
            1.0,
            Text::new(
                title_text.clone(),
                ui_font,
                crate::theme::type_scale::body(),
            )
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .with_color(text_color)
            .finish(),
        )
        .finish();
        let mut title_row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(6.0)
            .with_child(title_text_el);
        if is_shared && !is_renaming {
            title_row = title_row.with_child(
                Container::new(render_icon(AppIcon::Share, theme.ui_green(), 11.0)).finish(),
            );
        }
        if running && !is_renaming {
            let glow = theme.ui_green();
            title_row = title_row.with_child(
                Container::new(
                    Container::new(
                        ConstrainedBox::new(Empty::new().finish())
                            .with_width(5.0)
                            .with_height(5.0)
                            .finish(),
                    )
                    .with_background_color(glow)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                    .finish(),
                )
                .with_background_color(ColorU::new(glow.r, glow.g, glow.b, 40))
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_padding_left(2.5)
                .with_padding_right(2.5)
                .with_padding_top(2.5)
                .with_padding_bottom(2.5)
                .finish(),
            );
        }

        let mut text_col = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0)
            .with_child(title_row.finish());
        if let Some(branch) = &branch_subtitle {
            text_col = text_col.with_child(
                Text::new(branch.clone(), ui_font, crate::theme::type_scale::caption())
                    .with_color(theme.sub_text())
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        // The text column owns all remaining row width. The title is
        // single-line and clipped, so long labels end in an ellipsis
        // instead of increasing the row height or pushing actions out of view.
        let text_col = Expanded::new(1.0, text_col.finish()).finish();

        // Status and close share the same fixed trailing slot. Details belong
        // in the hover card, so they never squeeze the workspace title.
        // Actions reveal on hover (or while the tab menu is open); an
        // invisible spacer keeps the layout from shifting.
        let actions: Box<dyn Element> = if hovered || menu_open {
            let overflow_btn =
                Hoverable::new(sidebar_mouse(sidebar_mouse_states, &menu_key), |_| {
                    Container::new(render_icon(
                        AppIcon::DotsVertical,
                        if menu_open {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        },
                        ICON_SIZE_SM,
                    ))
                    .with_padding_left(4.0)
                    .with_padding_right(2.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::ToggleTabMenu { tab_id },
                    );
                })
                .finish();
            let overflow_btn =
                SavePosition::new(overflow_btn, &format!("tab_menu_btn_{tab_id}")).finish();

            let close_btn = Hoverable::new(sidebar_mouse(sidebar_mouse_states, &close_key), |_| {
                Container::new(render_icon(AppIcon::XClose, theme.sub_text(), 11.0))
                    .with_padding_left(2.0)
                    .with_padding_right(4.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event_ctx, _app, _pos| match navigation_workspace_id {
                Some(project_workspace_id) => {
                    event_ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::CloseProjectWorkspace {
                            workspace_id: project_workspace_id,
                        },
                    );
                }
                None => {
                    event_ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::CloseTab { tab_id },
                    );
                }
            })
            .finish();

            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_child(
                        ConstrainedBox::new(Align::new(overflow_btn).finish())
                            .with_width(20.0)
                            .with_height(22.0)
                            .finish(),
                    )
                    .with_child(
                        ConstrainedBox::new(Align::new(close_btn).finish())
                            .with_width(20.0)
                            .with_height(22.0)
                            .finish(),
                    )
                    .finish(),
            )
            .with_padding_right(8.0)
            .finish()
        } else {
            // A workspace's status is the mark on its icon tile; other rows
            // keep their dot here.
            let indicator = if navigation_workspace_id.is_some() {
                Empty::new().finish()
            } else {
                worktree_activity_indicator(&tab.agent_status, theme)
            };
            Container::new(
                ConstrainedBox::new(Align::new(indicator).finish())
                    .with_width(20.0)
                    .with_height(22.0)
                    .finish(),
            )
            .with_padding_left(20.0)
            .with_padding_right(8.0)
            .finish()
        };

        let middle: Box<dyn Element> = if is_renaming {
            Expanded::new(
                1.0,
                crate::shared_input::shared_input(
                    theme,
                    rename_editor,
                    crate::shared_input::SharedInputOpts {
                        ..Default::default()
                    },
                ),
            )
            .finish()
        } else {
            Expanded::new(
                1.0,
                Container::new(
                    Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_spacing(8.0)
                        .with_child(icon_tile)
                        .with_child(text_col)
                        .finish(),
                )
                .finish(),
            )
            .finish()
        };

        let row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_main_axis_alignment(MainAxisAlignment::SpaceBetween)
            .with_child(accent_pill)
            .with_child(middle)
            .with_child(actions);

        // Full-bleed card: edge to edge, no horizontal padding, no radius.
        let row = Container::new(row.finish())
            .with_background_color(bg)
            .with_margin_top(1.0)
            .with_margin_bottom(2.0)
            .with_padding_top(v_pad)
            .with_padding_bottom(v_pad)
            .finish();
        if hovered && !is_renaming && !menu_open && navigation_workspace_id.is_some() {
            Stack::new()
                .with_child(row)
                .with_positioned_overlay_child(
                    worktree_hover_card(
                        tab,
                        theme,
                        ui_font,
                        workspace_id,
                        sidebar_mouse(sidebar_mouse_states, &format!("hover_branch_{tab_id}")),
                    ),
                    OffsetPositioning::offset_from_parent(
                        vec2f(0.0, 0.0),
                        ParentOffsetBounds::WindowByPosition,
                        ParentAnchor::TopRight,
                        ChildAnchor::TopLeft,
                    ),
                )
                .finish()
        } else {
            row
        }
    })
    .with_defer_events_to_children()
    .on_hover({
        let root = tab.git_root.clone();
        move |hovered, ctx, _, _| {
            if hovered {
                if let Some(root) = &root {
                    ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::RefreshWorktreeDetails { root: root.clone() },
                    );
                }
            }
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        if !is_renaming {
            event_ctx.dispatch_typed_action_for(
                workspace_id,
                match navigation_workspace_id {
                    Some(workspace_id) => WorkspaceAction::SelectProjectWorkspace { workspace_id },
                    None => WorkspaceAction::SelectTab { tab_id },
                },
            );
        }
    })
    .finish();

    let row_click = EventHandler::new(row_click)
        .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
        .finish();

    // Drag the rendered row itself so its title, subtitle, actions and measured
    // sidebar width remain intact. Keep the source row in place while dragging.
    // Resolve the destination at the pointer, not from the row's large bounds.
    let row_draggable = Draggable::new(drag_state, row_click)
        .with_keep_original_visible(true)
        .with_drop_target_at_pointer()
        .with_accepted_by_drop_target_fn(move |data, _app| {
            let same_project_group = data.as_any()
                .downcast_ref::<super::panel_nav::SidebarGroupDropTarget>()
                .is_some_and(|target| accepted_project_key.as_deref() == Some(target.project_key.as_str()));
            let same_project_tab = data.as_any()
                .downcast_ref::<super::panel_nav::SidebarTabDropTarget>()
                .is_some_and(|target| accepted_project_key.as_deref() == Some(target.project_key.as_str()));
            if same_project_group || same_project_tab {
                AcceptedByDropTarget::Yes
            } else {
                AcceptedByDropTarget::No
            }
        })
        .on_drag(move |event_ctx, _app, _rect, data| {
            let destination = data.and_then(|data| {
                if let Some(target) = data.as_any().downcast_ref::<super::panel_nav::SidebarTabDropTarget>() {
                    if target.tab_id == tab_id {
                        // The previewed row can move under the pointer. Keep
                        // its last destination until another row is crossed.
                        return Some(SidebarDropDestination::Tab {
                            tab_id,
                            group: target.group.clone(),
                        });
                    }
                    return Some(SidebarDropDestination::Tab {
                        tab_id: target.tab_id,
                        group: target.group.clone(),
                    });
                }
                data.as_any().downcast_ref::<super::panel_nav::SidebarGroupDropTarget>()
                    .map(|target| SidebarDropDestination::Group(target.group.clone()))
            });
            if matches!(destination, Some(SidebarDropDestination::Tab { tab_id: target_id, .. }) if target_id == tab_id) {
                return;
            }
            let preview = preview_project_key.as_ref().and_then(|project_key| destination.map(|destination| SidebarDragPreview {
                source_tab_id: tab_id,
                project_key: project_key.clone(),
                destination,
            }));
            let changed = if let Ok(mut current) = preview_target_state.lock() {
                if *current == preview {
                    false
                } else {
                    *current = preview.clone();
                    true
                }
            } else {
                false
            };
            if changed {
                event_ctx.dispatch_typed_action(LeftPanelAction::PreviewWorkspaceDrop(preview));
            }
        })
        .on_drop(move |event_ctx, _app, _rect, data| {
            let destination = data.and_then(|data| {
                if let Some(target) = data.as_any().downcast_ref::<super::panel_nav::SidebarTabDropTarget>() {
                    return Some(SidebarDropDestination::Tab { tab_id: target.tab_id, group: target.group.clone() });
                }
                data.as_any().downcast_ref::<super::panel_nav::SidebarGroupDropTarget>()
                    .map(|target| SidebarDropDestination::Group(target.group.clone()))
            });
            if let Some(project_key) = &project_key {
                event_ctx.dispatch_typed_action(LeftPanelAction::CommitWorkspaceDrop {
                    source_tab_id: tab_id,
                    project_key: project_key.clone(),
                    destination,
                });
            }
        })
        .finish();

    row_draggable
}

pub(crate) fn render_tab_menu(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    tab: &TabData,
    groups: &[String],
    pinned: bool,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
    chat: Option<(uuid::Uuid, bool)>,
) -> Box<dyn Element> {
    let tab_id = tab.id;
    let mut menu = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);

    // Host of THIS pane: "View link" + "Stop session"; everyone else: "Share session".
    let share_items: Vec<(String, AppIcon, bool, WorkspaceAction)> = if tab.workspace_id.is_some() {
        vec![]
    } else if tab.is_shared {
        vec![
            (
                crate::i18n::translate("workspace.panel_tabs.view-link", "View link"),
                AppIcon::Share,
                false,
                WorkspaceAction::OpenShareSheet,
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.stop-session", "Stop session"),
                AppIcon::XClose,
                true,
                WorkspaceAction::RequestStopSharing,
            ),
        ]
    } else {
        vec![(
            crate::i18n::translate("workspace.panel_tabs.share-session", "Share session"),
            AppIcon::Share,
            true,
            WorkspaceAction::ShareSession { tab_id },
        )]
    };
    let is_workspace = tab.workspace_id.is_some();
    let mut rest: Vec<(String, AppIcon, bool, WorkspaceAction)> = if let Some(workspace_id) =
        tab.workspace_id
    {
        let root = std::path::PathBuf::from(&tab.cwd);
        let mut items: Vec<(String, AppIcon, bool, WorkspaceAction)> = vec![
            (
                if pinned {
                    crate::i18n::translate("workspace.panel_tabs.unpin-workspace", "Unpin workspace")
                } else {
                    crate::i18n::translate("workspace.panel_tabs.pin-workspace", "Pin workspace")
                },
                if pinned {
                    AppIcon::PinFilled
                } else {
                    AppIcon::Pin
                },
                false,
                WorkspaceAction::TogglePinWorkspace { root: root.clone() },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.rename-workspace", "Rename workspace"),
                AppIcon::Edit,
                false,
                WorkspaceAction::StartRenameTab { tab_id },
            ),
            (
                crate::i18n::translate("workspace.naming.again", "Regenerate title"),
                AppIcon::RefreshCw,
                false,
                WorkspaceAction::NameWorkspaceAgain { root: root.clone() },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.sleep-workspace", "Sleep workspace"),
                AppIcon::Asset("icons/moon.svg"),
                false,
                WorkspaceAction::SleepProjectWorkspace { workspace_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.move-to", "Move to…"),
                AppIcon::ArrowRight,
                false,
                WorkspaceAction::WorkspaceMove(super::workspace_move::WorkspaceMoveAction::Open {
                    workspace_id,
                    root: root.clone(),
                }),
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.copy-path", "Copy path"),
                AppIcon::Copy,
                false,
                WorkspaceAction::CopyProjectPath { root: root.clone() },
            ),
        ];
        if tab.branch.is_some() {
            items.push((
                crate::i18n::translate("workspace.panel_tabs.copy-branch-name", "Copy Branch Name"),
                AppIcon::GitBranch,
                false,
                WorkspaceAction::CopyWorkspaceBranch { root: root.clone() },
            ));
        }
        items.push((
            super::project_context::finder_label().to_string(),
            AppIcon::FileManager,
            false,
            WorkspaceAction::OpenProjectInFinder { root },
        ));
        items
    } else {
        vec![
            (
                crate::i18n::translate("workspace.panel_tabs.copy-pane-title", "Copy pane title"),
                AppIcon::Copy,
                false,
                WorkspaceAction::CopyTabTitle { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.copy-working-dir", "Copy working dir"),
                AppIcon::Copy,
                false,
                WorkspaceAction::CopyTabCwd { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.rename-tab", "Rename tab"),
                AppIcon::Edit,
                false,
                WorkspaceAction::StartRenameTab { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.move-tab-up", "Move tab up"),
                AppIcon::ArrowUp,
                false,
                WorkspaceAction::MoveTabUp { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.move-tab-down", "Move tab down"),
                AppIcon::ArrowDown,
                false,
                WorkspaceAction::MoveTabDown { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.close-tab", "Close tab"),
                AppIcon::XClose,
                true,
                WorkspaceAction::CloseTab { tab_id },
            ),
            (
                crate::i18n::translate("workspace.panel_tabs.close-other-tabs", "Close other tabs"),
                AppIcon::XClose,
                true,
                WorkspaceAction::CloseOtherTabs { tab_id },
            ),
        ]
    };

    let sep_after_share = share_items.len();
    let mut items: Vec<(String, AppIcon, bool, WorkspaceAction)> = share_items;
    items.extend(rest);

    // Separators after share block, mid-list, and before close actions.
    // Workspace rows: pin/rename/sleep/move, then copy+Finder; Close
    // comes after the colour strip, so there is no in-list close separator.
    let rename_idx = if is_workspace {
        sep_after_share + 4
    } else {
        sep_after_share + 2 // copy title, copy cwd, then rename
    };
    let close_idx = if is_workspace {
        items.len()
    } else {
        items.len() - 2
    };

    for (i, (label, icon, danger, action)) in items.iter().enumerate() {
        // No separator above the first item (the share block is empty for
        // workspace rows, which would put one at the very top).
        if i > 0 && (i == sep_after_share || i == rename_idx || i == close_idx) {
            menu = menu.with_child(menu_separator(theme));
        }
        let item_key = format!("mi_{tab_id}_{i}");
        let mouse_state = sidebar_mouse(sidebar_mouse_states, item_key);
        menu = menu.with_child(menu_item(
            ui_font,
            theme,
            workspace_id,
            label,
            *icon,
            *danger,
            action.clone(),
            mouse_state,
        ));
    }

    if let Some((chat_id, snoozed)) = chat {
        menu = menu.with_child(menu_separator(theme));
        menu = menu.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.panel_tabs.snooze", "SNOOZE").to_string(),
                    ui_font,
                    crate::theme::text_size(FONT_MENU_SECTION),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(9.0)
            .with_padding_top(5.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
        if snoozed {
            menu = menu.with_child(menu_item(
                ui_font,
                theme,
                workspace_id,
                &crate::i18n::translate("workspace.panel_tabs.bring-back-now", "Bring back now"),
                AppIcon::Clock,
                false,
                WorkspaceAction::SnoozeChat { chat: chat_id, until_ms: None },
                sidebar_mouse(sidebar_mouse_states, format!("mi_{tab_id}_snooze_now")),
            ));
        } else {
            for (n, (when, at)) in crate::chat::snooze::choices(crate::chat::snooze::now()).iter().enumerate() {
                menu = menu.with_child(menu_item(
                    ui_font,
                    theme,
                    workspace_id,
                    &format!("{} · {}", when.label(), when.time_label(*at)),
                    AppIcon::SleepMoon,
                    false,
                    WorkspaceAction::SnoozeChat {
                        chat: chat_id,
                        until_ms: Some(at.timestamp_millis()),
                    },
                    sidebar_mouse(sidebar_mouse_states, format!("mi_{tab_id}_snooze_{n}")),
                ));
            }
        }
    }

    if let Some(project_key) = tab.project_key.as_ref().filter(|_| !groups.is_empty()) {
        menu = menu.with_child(menu_separator(theme));
        menu = menu.with_child(
            Container::new(
                Text::new(
                    crate::i18n::translate("workspace.panel_tabs.move-to-group", "MOVE TO GROUP").to_string(),
                    ui_font,
                    crate::theme::text_size(FONT_MENU_SECTION),
                )
                .with_color(theme.sub_text())
                .finish(),
            )
            .with_padding_left(9.0)
            .with_padding_top(5.0)
            .with_padding_bottom(4.0)
            .finish(),
        );
        menu = menu.with_child(menu_item(
            ui_font,
            theme,
            workspace_id,
            &crate::i18n::translate("workspace.panel_tabs.no-group", "No group"),
            AppIcon::Folder,
            false,
            WorkspaceAction::MoveWorkspaceToGroup {
                tab_id,
                project_root: project_key.as_str().into(),
                group: None,
            },
            sidebar_mouse(sidebar_mouse_states, format!("mi_{tab_id}_ungroup")),
        ));
        for (index, group) in groups.iter().enumerate() {
            menu = menu.with_child(menu_item(
                ui_font,
                theme,
                workspace_id,
                group,
                AppIcon::Folder,
                false,
                WorkspaceAction::MoveWorkspaceToGroup {
                    tab_id,
                    project_root: project_key.as_str().into(),
                    group: Some(group.clone()),
                },
                sidebar_mouse(sidebar_mouse_states, format!("mi_{tab_id}_group_{index}")),
            ));
        }
    }
    menu = menu.with_child(menu_separator(theme));
    menu = menu.with_child(
        Container::new(Box::new(
            Text::new(
                crate::i18n::translate("workspace.panel_tabs.color-section", "COLOR").to_string(),
                ui_font,
                crate::theme::text_size(FONT_MENU_SECTION),
            )
            .with_color(theme.sub_text()),
        ))
        .with_padding_left(9.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish(),
    );
    menu = menu.with_child(render_color_strip(
        theme,
        workspace_id,
        tab,
        sidebar_mouse_states,
    ));

    // Danger last: closing a workspace sits below everything else.
    if let Some(navigation_workspace_id) = tab.workspace_id {
        menu = menu.with_child(menu_separator(theme));
        menu = menu.with_child(menu_item(
            ui_font,
            theme,
            workspace_id,
            &crate::i18n::translate("workspace.panel_tabs.close-workspace", "Close workspace"),
            AppIcon::XClose,
            true,
            WorkspaceAction::CloseProjectWorkspace {
                workspace_id: navigation_workspace_id,
            },
            sidebar_mouse(sidebar_mouse_states, format!("mi_{tab_id}_close_workspace")),
        ));
    }

    Container::new(
        Container::new(menu.finish())
            .with_padding_top(3.0)
            .with_padding_bottom(3.0)
            .with_padding_left(3.0)
            .with_padding_right(3.0)
            .finish(),
    )
    .with_background_color(theme.sidebar_menu_background())
    .with_border(Border::all(1.0).with_border_color(theme.border()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
    .with_margin_left(8.0)
    .with_margin_right(8.0)
    .with_margin_bottom(2.0)
    .finish()
}

#[cfg(test)]
mod contains_lowercased_tests {
    use super::contains_lowercased;

    #[test]
    fn matches_like_lowercase_contains() {
        for (hay, needle) in [
            ("Fix Login Bug", "login"),
            ("Fix Login Bug", "bug"),
            ("Fix Login Bug", "fix login bug"),
            ("Fix Login Bug", "logout"),
            ("short", "much longer needle"),
            ("Ünïcode Tab", "ünï"),
            ("Ünïcode Tab", "tab"),
            ("anything", ""),
        ] {
            assert_eq!(
                contains_lowercased(hay, needle),
                hay.to_lowercase().contains(needle),
                "{hay:?} / {needle:?}"
            );
        }
    }
}
