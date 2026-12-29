//! A workspace's card in the sidebar, and previews of the whole list.

use std::any::Any;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use uuid::Uuid;
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded,
    Flex, MainAxisSize, OffsetPositioning, ParentAnchor, ParentElement, ParentOffsetBounds,
    SavePosition, Stack, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::geometry::vector::vec2f;
use warpui::EntityId;
use warpui_core::elements::{
    AcceptedByDropTarget, DispatchEventResult, Draggable, DraggableState, DropTarget,
    DropTargetData, EventHandler, Hoverable, MouseStateHandle,
};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use super::agent_now::{self, Press, Says};
use super::chat_list::ChatListAction;
use super::left_panel::TabData;

use super::work_stage::Stage;
use super::workspace_activity::{activity_mark, agent_badge_tile, TILE_SIDE};
use super::worktree_status::{SidebarAgent, SidebarPrBadge, SidebarPrChecks, WorktreeAgentStatus};
use super::WorkspaceAction;
use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

/// The agent's own mark: its artwork, else its brand icon.
fn agent_glyph(agent: Option<&SidebarAgent>, theme: &Theme) -> Box<dyn Element> {
    use warpui_core::assets::asset_cache::AssetSource;
    use warpui_core::image_cache::CacheOption;
    let source = agent.and_then(|agent| match &agent.image {
        Some(super::AgentImage::Bundled(path)) => Some(AssetSource::Bundled { path }),
        Some(super::AgentImage::File(path)) => Some(AssetSource::LocalFile { path: path.clone() }),
        None => None,
    });
    let glyph = match source {
        Some(source) => warpui::elements::Image::new(source, CacheOption::BySize)
            .contain()
            .finish(),
        None => match agent.and_then(|agent| agent.tool) {
            Some(tool) => render_icon(
                crate::console::ai_toolbar::brand_icon(tool),
                theme.main_text(),
                AGENT_ICON,
            ),
            None => render_icon(AppIcon::Agent, theme.disabled_text(), AGENT_ICON),
        },
    };
    ConstrainedBox::new(Align::new(glyph).finish())
        .with_width(AGENT_ICON)
        .with_height(AGENT_ICON)
        .finish()
}

const AGENT_ICON: f32 = 12.0;

/// The one a card shows: whoever needs the person, else is at work, else
/// the first.
fn lead_agent(agents: &[SidebarAgent]) -> Option<usize> {
    let mut lead = 0;
    for (index, agent) in agents.iter().enumerate().skip(1) {
        let kept = &agents[lead].status;
        if WorktreeAgentStatus::pick_higher(kept.clone(), agent.status.clone()) != *kept {
            lead = index;
        }
    }
    (!agents.is_empty()).then_some(lead)
}

/// One logo per kind of agent: three OpenCode sessions show one OpenCode,
/// whose mark is the most urgent of theirs (and opens that session).
pub(crate) fn one_per_kind(agents: &[SidebarAgent]) -> Vec<SidebarAgent> {
    let kind = |agent: &SidebarAgent| match (&agent.tool, &agent.image) {
        (Some(tool), _) => format!("tool:{}", tool.label()),
        (None, Some(super::AgentImage::Bundled(path))) => format!("image:{path}"),
        (None, Some(super::AgentImage::File(path))) => format!("file:{path}"),
        (None, None) => "agent".to_string(),
    };
    let mut out: Vec<(String, SidebarAgent)> = Vec::new();
    for agent in agents {
        let key = kind(agent);
        match out.iter_mut().find(|(seen, _)| *seen == key) {
            Some((_, kept)) => {
                let higher =
                    WorktreeAgentStatus::pick_higher(kept.status.clone(), agent.status.clone());
                if higher != kept.status {
                    *kept = agent.clone();
                }
            }
            None => out.push((key, agent.clone())),
        }
    }
    out.into_iter().map(|(_, agent)| agent).collect()
}

/// What a workspace card shows.
pub(crate) struct CardFace<'a> {
    pub theme: Theme,
    pub ui: FamilyId,
    pub workspace_id: EntityId,
    pub tab_id: usize,
    pub navigation: Option<usize>,
    pub is_active: bool,
    pub menu_open: bool,
    pub hovered: bool,
    pub title: &'a str,
    pub status: &'a WorktreeAgentStatus,
    /// None for a plain folder: its card is the title alone.
    pub stage: Option<Stage>,
    pub diff: (usize, usize),
    pub agents: &'a [SidebarAgent],
    pub workspace_root: &'a std::path::Path,
    /// How deep the row sits in the tree, so its tile lines up.
    pub depth: usize,
}

/// The pointer states a card's buttons keep between frames.
pub(crate) struct CardMice<'a> {
    pub menu: &'a MouseStateHandle,
    pub close: &'a MouseStateHandle,
    pub agents: &'a [MouseStateHandle],
    /// Allow, and open.
    pub answer: &'a [MouseStateHandle; 2],
}

/// Space between two cards, so each stands on its own.
pub(crate) const CARD_GAP: f32 = 6.0;

/// A workspace's card: its agent, title and changes, then how far along the
/// work is. Branch, pull request and the other agents are in the card that
/// opens beside it.
pub(crate) fn workspace_card(face: &CardFace<'_>, mice: &CardMice<'_>) -> Box<dyn Element> {
    let CardFace {
        theme,
        ui,
        workspace_id,
        tab_id,
        navigation,
        is_active,
        menu_open,
        hovered,
        title,
        status,
        ref stage,
        diff: (added, deleted),
        agents,
        workspace_root,
        depth,
    } = *face;
    let (menu_mouse, close_mouse, agent_mice) = (mice.menu, mice.close, mice.agents);
    let text = |text: String, size: f32, color: ColorU| -> Box<dyn Element> {
        Text::new(text, ui, crate::theme::text_size(size))
            .with_color(color)
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish()
    };

    let lead = lead_agent(agents);
    let says = lead.and_then(|index| Says::of(status, &agents[index].now.now, workspace_root));
    let quiet = stage.as_ref().is_some_and(|stage| stage.is_quiet(status));
    let glyph = match lead {
        Some(index) => agent_glyph(Some(&agents[index]), &theme),
        None => render_icon(AppIcon::GitBranch, theme.sub_text(), 10.5),
    };
    let tile = agent_badge_tile(
        glyph,
        theme.surface_2(),
        &WorktreeAgentStatus::Idle,
        &theme,
    );
    // The agent opens its own tab; the rest of the card, the workspace.
    let tile = match lead.and_then(|index| Some((&agents[index], agent_mice.get(index)?))) {
        Some((agent, mouse)) => {
            let pane = agent.pane_id.to_string();
            let root = workspace_root.to_path_buf();
            Hoverable::new(mouse.clone(), move |_| tile)
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::OpenCoordinationPane {
                            pane: pane.clone(),
                            workspace: Some(root.clone()),
                        },
                    )
                })
                .finish()
        }
        None => tile,
    };
    let with_actions = hovered || menu_open;
    let actions = with_actions.then(|| {
        let menu = Hoverable::new(menu_mouse.clone(), move |_| {
            Container::new(render_icon(
                AppIcon::DotsVertical,
                if menu_open {
                    theme.main_text()
                } else {
                    theme.disabled_text()
                },
                12.0,
            ))
            .with_padding_left(3.0)
            .with_padding_right(2.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace_id, WorkspaceAction::ToggleTabMenu { tab_id })
        })
        .finish();
        let close = Hoverable::new(close_mouse.clone(), move |_| {
            Container::new(render_icon(AppIcon::XClose, theme.disabled_text(), 11.0))
                .with_padding_left(2.0)
                .with_padding_right(2.0)
                .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            if let Some(workspace) = navigation {
                ctx.dispatch_typed_action_for(
                    workspace_id,
                    WorkspaceAction::CloseProjectWorkspace {
                        workspace_id: workspace,
                    },
                );
            }
        })
        .finish();
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(SavePosition::new(menu, &format!("tab_menu_btn_{tab_id}")).finish())
            .with_child(close)
            .finish()
    });
    let working = matches!(status, WorktreeAgentStatus::Working { .. });
    let waiting = matches!(status, WorktreeAgentStatus::Permission);
    let mut title_row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(8.0)
        .with_child(tile)
        .with_child(
            Expanded::new(
                1.0,
                text(
                    title.to_string(),
                    13.0,
                    if quiet && !is_active && !hovered {
                        theme.sub_text()
                    } else {
                        theme.main_text()
                    },
                ),
            )
            .finish(),
        );
    // The right end says one thing at a time: at work, waiting, or what
    // there is to look at. The buttons take the counts' place.
    if added + deleted > 0 && !working && !waiting && !with_actions {
        // Never wider than its slot: big counts shorten.
        let short = |count: usize| {
            if count >= 10_000 {
                format!("{}k", count / 1000)
            } else {
                count.to_string()
            }
        };
        title_row = title_row.with_child(
            Flex::row()
                .with_spacing(4.0)
                .with_child(text(format!("+{}", short(added)), 10.5, theme.ui_green()))
                .with_child(text(format!("−{}", short(deleted)), 10.5, theme.ui_red()))
                .finish(),
        );
    }
    let checks = stage.as_ref().map(|stage| stage.checks).unwrap_or_default();
    if let Some(mark) = activity_mark(status, &theme) {
        title_row = title_row.with_child(mark);
    } else if checks == SidebarPrChecks::Passing {
        title_row = title_row.with_child(render_icon(AppIcon::Check, theme.ui_green(), 12.0));
    } else if checks == SidebarPrChecks::Failing {
        title_row = title_row.with_child(render_icon(AppIcon::XClose, theme.ui_red(), 11.0));
    }
    if let Some(actions) = actions {
        title_row = title_row.with_child(actions);
    }

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(title_row.finish());
    let under = stage.as_ref().filter(|_| !quiet);
    // What it does or asks is worth more than "Working" or "Needs you".
    let said = match &says {
        Some(Says::Doing(words) | Says::Asks(words)) => Some(words.clone()),
        _ => under.map(|stage| stage.words.clone()),
    };
    if let Some(words) = said {
        let color = status.mark_color(&theme).filter(|_| waiting).unwrap_or(theme.disabled_text());
        let color = under.map_or(color, |stage| stage.words_color(&theme));
        let mut line = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(8.0)
            .with_children(under.map(|stage| stage.bars(&theme)))
            .with_child(Expanded::new(1.0, text(words, 11.0, color)).finish());
        if agents.len() > 1 {
            line = line.with_child(text(
                format!("+{}", agents.len() - 1),
                10.5,
                theme.disabled_text(),
            ));
        }
        body = body.with_child(
            Container::new(line.finish())
                .with_padding_left(TILE_SIDE + 8.0)
                .finish(),
        );
    }

    let mut asked = false;
    if let (Some(Says::MayAllow(words, pass)), Some(agent)) = (says, lead.map(|index| &agents[index])) {
        if let Some((chat, folder)) = agent.now.chat.clone() {
            asked = true;
            let allow = WorkspaceAction::ChatList(ChatListAction::Allow { chat, folder, pass });
            let open = WorkspaceAction::OpenCoordinationPane {
                pane: agent.pane_id.to_string(),
                workspace: Some(workspace_root.to_path_buf()),
            };
            let press = |action: WorkspaceAction| -> Press {
                std::rc::Rc::new(move |ctx| ctx.dispatch_typed_action_for(workspace_id, action.clone()))
            };
            let [allow_mouse, open_mouse] = mice.answer.clone();
            let buttons = [(allow_mouse, press(allow)), (open_mouse, press(open))];
            body = body.with_child(
                Container::new(agent_now::question(words, buttons, ui, &theme))
                    .with_padding_left(TILE_SIDE + 8.0)
                    .with_padding_top(3.0)
                    .with_padding_bottom(2.0)
                    .finish(),
            );
        }
    }

    // The active card takes the hover wash, not the accent tint.
    let background = if is_active || hovered {
        theme.sidebar_row_hover()
    } else {
        // At rest a card is clear on the sidebar, solid or translucent:
        // only the active or hovered card is washed, so the active one is
        // the only filled card in the list.
        ColorU::transparent_black()
    };
    Container::new(body.finish())
        .with_background_color(background)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        // Always there, so a card that starts to ask keeps its place.
        .with_border(Border::all(1.0).with_border_color(if asked {
            agent_now::waiting_border(&theme)
        } else {
            ColorU::transparent_black()
        }))
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        // The card's edge starts under the project icon at depth 0;
        // each deeper level indents one more step (12px), so the
        // hierarchy reads project → group → workspace.
        .with_margin_left(super::panel_nav::tree_lead(depth))
        .with_margin_right(8.0)
        .with_margin_bottom(CARD_GAP)
        .finish()
}

/// Sample projects at sidebar width, for the screen previews.
pub(crate) fn preview(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
) -> Box<dyn Element> {
    use crate::console::ai_toolbar::AiTool;
    let row = |id: usize,
               label: &str,
               cwd: &str,
               branch: &str,
               agents: Vec<(Uuid, AiTool, WorktreeAgentStatus)>,
               diff: (usize, usize)| {
        let status = agents
            .iter()
            .fold(WorktreeAgentStatus::Idle, |all, (_, _, status)| {
                WorktreeAgentStatus::pick_higher(all, status.clone())
            });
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
            project_key: Some("/work/dragent".into()),
            project_label: Some("Dragent".into()),
            purpose_label: label.into(),
            is_work_item: true,
            ai_tool: None,
            last_command: None,
            agent_status: status,
            agents: agents
                .into_iter()
                .map(|(pane, tool, status)| SidebarAgent {
                    image: None,
                    pane_id: pane,
                    tool: Some(tool),
                    status: status.clone(),
                    base_status: status,
                    cli: true,
                    activity_known: true,
                    now: Default::default(),
                })
                .collect(),
            diff_files: 0,
            diff_added: diff.0,
            diff_deleted: diff.1,
            committed: false,
            pr: None,
            git_root: None,
            branch: Some(branch.into()),
            is_shared: false,
        }
    };
    let working = || WorktreeAgentStatus::Working {
        label: String::new(),
    };
    let lead =
        row(
            1,
            &crate::i18n::translate("workspace.panel_coordination.add-sign-in-with-github", "Add sign-in with GitHub"),
            "/work/dragent",
            "main",
            vec![
                (Uuid::new_v4(), AiTool::OpenCode, working()),
                (Uuid::new_v4(), AiTool::Claude, WorktreeAgentStatus::Review),
                (Uuid::new_v4(), AiTool::Codex, WorktreeAgentStatus::Idle),
                (Uuid::new_v4(), AiTool::Gemini, WorktreeAgentStatus::Idle),
                (
                    Uuid::new_v4(),
                    AiTool::CursorAgent,
                    WorktreeAgentStatus::Idle,
                ),
                (Uuid::new_v4(), AiTool::Copilot, WorktreeAgentStatus::Idle),
            ],
            (190, 68),
        );
    let mice = RefCell::new(HashMap::new());
    let width = crate::theme::DEFAULT_LEFT_PANEL_WIDTH;
    // Project headings: one with its own picture, one with its letter.
    let heading = |key: &str, label: &str, icon: Option<std::path::PathBuf>| {
        super::panel_nav::render_project_group_header(
            workspace_id,
            ui_font,
            theme,
            key,
            label,
            3,
            false,
            &mice,
            None,
            None,
            icon,
            false,
            false,
        )
    };
    let with_pr = |tab: TabData, number: u64, state: &str| TabData {
        pr: Some(SidebarPrBadge {
            number,
            title: tab.label.clone(),
            state: state.into(),
            is_draft: false,
            checks: SidebarPrChecks::Passing,
        }),
        ..tab
    };
    let picture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/dragent/agent-images/ampcode.svg");
    let doing = |mut tab: TabData, now: dragent_host::now::Now| {
        tab.agents[0].now = agent_now::AgentNow {
            now,
            chat: Some((Uuid::new_v4(), tab.cwd.clone().into())),
        };
        tab
    };
    // Ordinary workspaces wear the same card: two wait on the person.
    let plain = [
        doing(lead, agent_now::sample_step("Edit", "/work/dragent/src/session.ts")),
        doing(
            row(
                7,
                "fix-retry-errors",
                "/work/wt/retry",
                "fix/retry-errors",
                vec![(
                    Uuid::new_v4(),
                    AiTool::Claude,
                    WorktreeAgentStatus::Permission,
                )],
                (42, 7),
            ),
            agent_now::sample_ask("npm install stripe", true),
        ),
        doing(
            row(
                12,
                "Payment retries",
                "/work/wt/payments",
                "feat/payment-retries",
                vec![(
                    Uuid::new_v4(),
                    AiTool::Codex,
                    WorktreeAgentStatus::Permission,
                )],
                (12, 3),
            ),
            agent_now::sample_ask("rm -rf node_modules", false),
        ),
        row(
            8,
            "docs-refresh",
            "/work/wt/docs",
            "docs/refresh",
            vec![(Uuid::new_v4(), AiTool::OpenCode, WorktreeAgentStatus::Idle)],
            (0, 0),
        ),
        row(
            9,
            "Team invitations",
            "/work/wt/invites",
            "feat/team-invites",
            vec![(Uuid::new_v4(), AiTool::Claude, WorktreeAgentStatus::Review)],
            (184, 22),
        ),
        with_pr(
            row(
                10,
                "Faster checkout",
                "/work/wt/checkout",
                "fix/checkout",
                vec![(Uuid::new_v4(), AiTool::Codex, WorktreeAgentStatus::Idle)],
                (0, 0),
            ),
            412,
            "open",
        ),
        with_pr(
            row(
                11,
                "Dark mode",
                "/work/wt/dark",
                "feat/dark-mode",
                vec![(Uuid::new_v4(), AiTool::Claude, WorktreeAgentStatus::Idle)],
                (0, 0),
            ),
            398,
            "merged",
        ),
    ];
    let (menu, close) = (MouseStateHandle::default(), MouseStateHandle::default());
    let mut ordinary = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch);
    for tab in &plain {
        let agents = one_per_kind(&tab.agents);
        let agent_mice: Vec<MouseStateHandle> =
            agents.iter().map(|_| MouseStateHandle::default()).collect();
        let root = std::path::PathBuf::from(&tab.cwd);
        ordinary = ordinary.with_child(workspace_card(
            &CardFace {
                theme: *theme,
                ui: ui_font,
                workspace_id,
                tab_id: tab.id,
                navigation: tab.workspace_id,
                is_active: false,
                menu_open: false,
                hovered: false,
                title: &tab.label,
                status: &tab.agent_status,
                stage: Stage::of(tab),
                diff: (tab.diff_added, tab.diff_deleted),
                agents: &agents,
                workspace_root: &root,
                depth: 0,
            },
            &CardMice {
                menu: &menu,
                close: &close,
                agents: &agent_mice,
                answer: &Default::default(),
            },
        ));
    }
    let rendered = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(heading("/work/amp", "amp-project", Some(picture)))
        .with_child(heading("/work/myapp", "myapp", None))
        .with_child(ordinary.finish())
        .finish();
    Container::new(ConstrainedBox::new(rendered).with_width(width).finish())
        .with_background_color(theme.sidebar_background())
        .with_padding_top(12.0)
        .with_padding_bottom(12.0)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_of_one_kind_show_once_with_the_most_urgent_mark() {
        use crate::console::ai_toolbar::AiTool;
        let agent = |tool: AiTool, status: WorktreeAgentStatus| SidebarAgent {
            image: None,
            pane_id: Uuid::new_v4(),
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
        let shown = one_per_kind(&[
            agent(AiTool::OpenCode, WorktreeAgentStatus::Idle),
            agent(AiTool::OpenCode, working.clone()),
            agent(AiTool::OpenCode, WorktreeAgentStatus::Idle),
            agent(AiTool::Codex, WorktreeAgentStatus::Review),
            agent(AiTool::Claude, WorktreeAgentStatus::Idle),
        ]);
        let kinds: Vec<_> = shown
            .iter()
            .map(|agent| (agent.tool, agent.status.clone()))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (Some(AiTool::OpenCode), working),
                (Some(AiTool::Codex), WorktreeAgentStatus::Review),
                (Some(AiTool::Claude), WorktreeAgentStatus::Idle),
            ]
        );
    }
}

/// The whole sidebar as it looks now (nav, projects, workspace cards), with
/// the projects of the marketing site's recorded Codex session, so the clip
/// can show the current design over the one it was recorded with.
pub(crate) fn marketing_sidebar(
    ui_font: FamilyId,
    theme: &Theme,
    workspace_id: EntityId,
    search: &warpui::ViewHandle<crate::workspace::InputEditor>,
    size: (f32, f32),
) -> Box<dyn Element> {
    use crate::console::ai_toolbar::AiTool;
    let mice = RefCell::new(HashMap::new());
    let card = |id: usize,
                label: &str,
                branch: &str,
                agent: Option<(AiTool, WorktreeAgentStatus)>,
                diff: (usize, usize),
                active: bool| {
        let status = agent.as_ref().map(|(_, s)| s.clone()).unwrap_or_default();
        let agents: Vec<SidebarAgent> = agent
            .into_iter()
            .map(|(tool, status)| SidebarAgent {
                image: None,
                pane_id: Uuid::new_v4(),
                tool: Some(tool),
                status: status.clone(),
                base_status: status,
                cli: true,
                activity_known: true,
                now: Default::default(),
            })
            .collect();
        let agent_mice: Vec<MouseStateHandle> =
            agents.iter().map(|_| MouseStateHandle::default()).collect();
        let (menu, close) = (MouseStateHandle::default(), MouseStateHandle::default());
        workspace_card(
            &CardFace {
                theme: *theme,
                ui: ui_font,
                workspace_id,
                tab_id: id,
                navigation: Some(id),
                is_active: active,
                menu_open: false,
                hovered: false,
                title: label,
                status: &status,
                stage: Some(Stage::new(&status, diff != (0, 0), false, None)),
                diff,
                agents: &agents,
                workspace_root: std::path::Path::new("/work"),
                depth: 1,
            },
            &CardMice {
                menu: &menu,
                close: &close,
                agents: &agent_mice,
                answer: &Default::default(),
            },
        )
    };
    let heading = |key: &str, label: &str, count: usize, collapsed: bool| {
        super::panel_nav::render_project_group_header(
            workspace_id,
            ui_font,
            theme,
            key,
            label,
            count,
            collapsed,
            &mice,
            None,
            None,
            None,
            false,
            false,
        )
    };
    let working = WorktreeAgentStatus::Working {
        label: String::new(),
    };
    let column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(super::panel_nav::render_sidebar_nav(
            ui_font,
            theme,
            workspace_id,
            &mice,
        ))
        .with_child(super::panel_nav::render_projects_header(
            ui_font,
            theme,
            workspace_id,
            false,
            false,
            false,
            search,
            &mice,
        ))
        .with_child(heading("/work/acme-web", "Acme Web", 3, false))
        .with_child(card(
            1,
            "Review the product tour",
            "review/product-tour",
            Some((AiTool::Codex, working)),
            (0, 0),
            true,
        ))
        .with_child(card(
            2,
            "Team invitations",
            "feat/team-invites",
            Some((AiTool::Claude, WorktreeAgentStatus::Review)),
            (184, 22),
            false,
        ))
        .with_child(card(
            3,
            "Faster checkout",
            "fix/checkout",
            Some((AiTool::OpenCode, WorktreeAgentStatus::Idle)),
            (46, 11),
            false,
        ))
        .with_child(heading("/work/acme-api", "Acme API", 2, true))
        .with_child(heading("/work/acme-mobile", "Acme Mobile", 1, true))
        .finish();
    ConstrainedBox::new(
        Container::new(column)
            // Opaque: the clip's frame shows through nothing.
            .with_background_color({
                let c = theme.sidebar_background();
                ColorU::new(c.r, c.g, c.b, 255)
            })
            .with_padding_top(2.0)
            .finish(),
    )
    .with_width(size.0)
    .with_height(size.1)
    .finish()
}
