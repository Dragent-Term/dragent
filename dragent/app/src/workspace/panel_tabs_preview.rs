// Panel-tab previews with sample data (split from `panel_tabs`).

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
use super::panel_tabs::{render_tab_menu, worktree_hover_card};
use super::sidebar::{tab_color_options, SidebarFocus, SidebarViewMode};
use super::WorkspaceAction;

/// Sample tabs for the pin/menu previews.
fn preview_tab(id: usize, label: &str, cwd: &str, project: &str, branch: &str) -> TabData {
    TabData {
        id,
        workspace_id: Some(id),
        label: label.into(),
        branch_subtitle: None,
        group: None,
        color: None,
        is_running: false,
        title: label.into(),
        cwd: cwd.into(),
        project_key: Some(project.into()),
        project_label: Some(project.rsplit('/').next().unwrap_or(project).into()),
        purpose_label: label.into(),
        is_work_item: true,
        ai_tool: None,
        last_command: None,
        agent_status: super::worktree_status::WorktreeAgentStatus::Idle,
        agents: Vec::new(),
        diff_files: 0,
        diff_added: 12,
        diff_deleted: 3,
        committed: false,
        pr: None,
        git_root: Some(cwd.into()),
        branch: Some(branch.into()),
        is_shared: false,
    }
}

/// The project menu, the workspace menu, and the Pinned section with
/// sample data, for the screen previews. `kind`: 0 project menu,
/// 1 workspace menu, 2 pinned section.
pub(crate) fn project_menus_preview(
    font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    kind: u8,
) -> Box<dyn Element> {
    let states = RefCell::new(HashMap::new());
    let content: Box<dyn Element> = match kind {
        1 => {
            let tab = preview_tab(
                1,
                "login-screen",
                "/work/wt/login",
                "/work/dragent",
                "login-screen-t2",
            );
            ConstrainedBox::new(render_tab_menu(
                font,
                theme,
                workspace_id,
                &tab,
                &["Backend".to_string()],
                true,
                &states,
                None,
            ))
            .with_width(264.0)
            .finish()
        }
        2 => {
            let pinned_a = preview_tab(
                1,
                "login-screen",
                "/work/wt/login",
                "/work/dragent",
                "login-screen-t2",
            );
            let pinned_b = preview_tab(
                2,
                "retry-errors",
                "/work/wt/retry",
                "/work/myapp",
                "fix/retry-errors",
            );
            let card = |tab: &TabData| {
                let agents = super::panel_coordination::one_per_kind(&tab.agents);
                let agent_mice: Vec<MouseStateHandle> =
                    agents.iter().map(|_| MouseStateHandle::default()).collect();
                let menu_mouse = MouseStateHandle::default();
                let close_mouse = MouseStateHandle::default();
                let root = std::path::PathBuf::from(&tab.cwd);
                super::panel_coordination::workspace_card(
                    &super::panel_coordination::CardFace {
                        theme: *theme,
                        ui: font,
                        workspace_id,
                        tab_id: tab.id,
                        navigation: tab.workspace_id,
                        is_active: tab.id == 1,
                        menu_open: false,
                        hovered: false,
                        title: &tab.label,
                        status: &tab.agent_status,
                        stage: super::work_stage::Stage::of(tab),
                        diff: (tab.diff_added, tab.diff_deleted),
                        agents: &agents,
                        workspace_root: &root,
                        depth: 0,
                    },
                    &super::panel_coordination::CardMice {
                        menu: &menu_mouse,
                        close: &close_mouse,
                        agents: &agent_mice,
                        answer: &Default::default(),
                    },
                )
            };
            let heading = |key: &str, label: &str, pinned: bool, dev: bool| {
                super::panel_nav::render_project_group_header(
                    workspace_id,
                    font,
                    theme,
                    key,
                    label,
                    2,
                    false,
                    &states,
                    None,
                    None,
                    None,
                    pinned,
                    dev,
                )
            };
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(
                    Container::new(
                        Flex::row()
                            .with_cross_axis_alignment(CrossAxisAlignment::Center)
                            .with_spacing(6.0)
                            .with_child(render_icon(AppIcon::PinFilled, theme.accent, 11.0))
                            .with_child(
                                Text::new(
                                    "Pinned".to_string(),
                                    font,
                                    crate::theme::type_scale::small(),
                                )
                                .with_color(theme.main_text())
                                .finish(),
                            )
                            .finish(),
                    )
                    .with_padding_left(6.0)
                    .with_padding_bottom(6.0)
                    .finish(),
                )
                .with_child(card(&pinned_a))
                .with_child(card(&pinned_b))
                .with_child(heading("/work/dragent", "dragent", true, true))
                .with_child(heading("/work/myapp", "myapp", false, false))
                .finish()
        }
        _ => ConstrainedBox::new(super::project_context::render_project_context_menu(
            workspace_id,
            theme,
            font,
            std::path::Path::new("/work/dragent"),
            &states,
            &[],
            true,
            true,
            Some("http://localhost:5173"),
            None,
        ))
        .with_width(240.0)
        .finish(),
    };
    Container::new(ConstrainedBox::new(content).with_width(300.0).finish())
        .with_background_color(theme.sidebar_background())
        .with_padding_left(16.0)
        .with_padding_right(16.0)
        .with_padding_top(16.0)
        .with_padding_bottom(16.0)
        .finish()
}

/// The hover card with sample data, for the screen previews.
pub(crate) fn hover_card_preview(
    font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
) -> Box<dyn Element> {
    use super::worktree_status::{
        SidebarAgent, SidebarPrBadge, SidebarPrChecks, WorktreeAgentStatus,
    };
    use crate::console::ai_toolbar::AiTool;
    let agent = |tool: AiTool, status: WorktreeAgentStatus| SidebarAgent {
        image: None,
        pane_id: uuid::Uuid::new_v4(),
        tool: Some(tool),
        status: status.clone(),
        base_status: status,
        cli: true,
        activity_known: true,
        now: Default::default(),
    };
    let working = WorktreeAgentStatus::Working {
        label: String::new(),
    };
    let tab = TabData {
        id: 1,
        workspace_id: Some(1),
        label:
            crate::i18n::translate("workspace.panel_tabs.sign-in-screen-and-session-restore-with-the-gith", "Sign-in screen and session restore, with the GitHub OAuth callback and token refresh")
                .into(),
        branch_subtitle: None,
        group: None,
        color: None,
        is_running: false,
        title: String::new(),
        cwd: "/work/wt/login".into(),
        project_key: Some("/work/dragent".into()),
        project_label: Some("Dragent".into()),
        purpose_label: String::new(),
        is_work_item: true,
        ai_tool: None,
        last_command: None,
        agent_status: working.clone(),
        agents: vec![
            agent(AiTool::OpenCode, working),
            agent(AiTool::Claude, WorktreeAgentStatus::Review),
        ],
        diff_files: 7,
        diff_added: 189,
        diff_deleted: 687,
        committed: false,
        pr: Some(SidebarPrBadge {
            number: 214,
            title: crate::i18n::translate("workspace.panel_tabs.sign-in-with-github", "Sign in with GitHub").into(),
            state: crate::i18n::translate("tasks.link.state-open", "open").into(),
            is_draft: false,
            checks: SidebarPrChecks::Passing,
        }),
        git_root: Some("/work/wt/login".into()),
        branch: Some("sign-in-screen-and-session-restore-t2-3f2a".into()),
        is_shared: false,
    };
    Container::new(worktree_hover_card(
        &tab,
        theme,
        font,
        workspace_id,
        MouseStateHandle::default(),
    ))
    .with_padding_left(16.0)
    .with_padding_top(16.0)
    .finish()
}
