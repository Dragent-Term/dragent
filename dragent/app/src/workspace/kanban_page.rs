//! The Kanban screen: one project's workspaces and agents as a board,
//! by what they are doing right now. Columns are derived, never stored:
//! Awaiting you (an agent needs the person: permission, review or a
//! failure), In Progress (an agent is working), Draft (nothing has run
//! here yet) and Done (an agent ran and finished, now idle). Clicking a
//! card opens its workspace. Draft cards can be dragged onto each other
//! to reorder them; the other columns follow the agents, so they are
//! not drop targets. Asleep agents' workspaces do not show.

use std::any::Any;
use std::path::Path;

use warpui::color::ColorU;
use warpui::elements::{
    Align, ConstrainedBox, Container, CrossAxisAlignment, Element, Empty, Expanded, Flex,
    MainAxisSize, ParentElement, ScrollbarWidth, Text,
};
use warpui::fonts::{FamilyId, Properties, Weight};
use warpui::{AppContext, ViewContext};
use warpui_core::elements::{
    AcceptedByDropTarget, Draggable, DraggableState, DropTarget, DropTargetData, Hoverable,
    MouseStateHandle,
};
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};
use warpui_core::text_layout::ClipConfig;

use crate::icons::{render_icon, AppIcon};
use crate::theme::Theme;

use crate::automations::widgets::{label, one_line};
use crate::machine_ui::medium;

use super::left_panel::{move_onto, TabData};
use super::view::WorkspaceView;
use super::worktree_status::WorktreeAgentStatus;
use super::WorkspaceAction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KanbanColumn {
    Draft,
    InProgress,
    AwaitingYou,
    Done,
}

impl KanbanColumn {
    pub(crate) const ALL: [KanbanColumn; 4] = [
        KanbanColumn::Draft,
        KanbanColumn::InProgress,
        KanbanColumn::AwaitingYou,
        KanbanColumn::Done,
    ];

    fn label(self) -> &'static str {
        match self {
            KanbanColumn::Draft => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.draft", "Draft")),
            KanbanColumn::InProgress => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.in-progress", "In progress")),
            KanbanColumn::AwaitingYou => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.awaiting-you", "Awaiting you")),
            KanbanColumn::Done => crate::i18n::intern_label(crate::i18n::translate("automations.agent-state.done", "Done")),
        }
    }

    fn short_state(self) -> &'static str {
        match self {
            KanbanColumn::Draft => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.draft-lower", "draft")),
            KanbanColumn::InProgress => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.working-lower", "working")),
            KanbanColumn::AwaitingYou => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.awaiting-you-lower", "awaiting you")),
            KanbanColumn::Done => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.done-lower", "done")),
        }
    }

    fn empty_words(self) -> &'static str {
        match self {
            KanbanColumn::Draft => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.nothing-waiting", "Nothing waiting.")),
            KanbanColumn::InProgress => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.no-agent-at-work", "No agent at work.")),
            KanbanColumn::AwaitingYou => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.nothing-for-you", "Nothing for you.")),
            KanbanColumn::Done => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.nothing-finished-yet", "Nothing finished yet.")),
        }
    }

    fn color(self, theme: &Theme) -> ColorU {
        match self {
            KanbanColumn::Draft => theme.disabled_text(),
            KanbanColumn::InProgress => super::worktree_status::WORKING_AMBER,
            KanbanColumn::AwaitingYou => super::worktree_status::needs_input_color(theme),
            KanbanColumn::Done => theme.ui_green(),
        }
    }
}

/// The column a workspace belongs to, from what its agents are doing:
/// needing the person first, then live work, then whether anything has
/// ever run here.
pub(crate) fn kanban_column(tab: &TabData) -> KanbanColumn {
    match tab.agent_status {
        WorktreeAgentStatus::Permission
        | WorktreeAgentStatus::Review
        | WorktreeAgentStatus::Failed => KanbanColumn::AwaitingYou,
        WorktreeAgentStatus::Working { .. } => KanbanColumn::InProgress,
        WorktreeAgentStatus::Idle => {
            if tab.agents.iter().any(|agent| agent.activity_known) {
                KanbanColumn::Done
            } else {
                KanbanColumn::Draft
            }
        }
    }
}

/// A workspace whose agents have all been put to sleep is not on the
/// board: nothing is happening there to show.
fn tab_is_asleep(tab: &TabData) -> bool {
    !tab.agents.is_empty()
        && tab
            .agents
            .iter()
            .all(|agent| super::agent_sleep::is_pane_asleep(agent.pane_id))
}

/// A draft card (or the draft column body, `tab_id: None` for its end),
/// where a dragged draft card can land.
#[derive(Debug, Clone)]
struct KanbanDraftDropTarget {
    tab_id: Option<usize>,
}

impl DropTargetData for KanbanDraftDropTarget {
    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl WorkspaceView {
    pub(crate) fn reorder_kanban_draft(
        &mut self,
        source: usize,
        target: Option<usize>,
        ctx: &mut ViewContext<Self>,
    ) {
        let mut order = std::mem::take(&mut self.kanban_draft_order);
        if order.is_empty() {
            order = self.left_panel_view.read(ctx, |panel, _| {
                panel
                    .tabs
                    .iter()
                    .filter(|tab| kanban_column(tab) == KanbanColumn::Draft)
                    .map(|tab| tab.id)
                    .collect::<Vec<_>>()
            });
        }
        let moved = match target {
            Some(target) => move_onto(&mut order, &source, &target),
            None => match order.iter().position(|tab_id| *tab_id == source) {
                Some(from) => {
                    let tab_id = order.remove(from);
                    order.push(tab_id);
                    true
                }
                None => false,
            },
        };
        if moved {
            self.kanban_draft_order = order;
            ctx.notify();
        }
    }

    pub(crate) fn render_kanban_screen(&self, app: &AppContext) -> Box<dyn Element> {
        let theme = self.theme;
        let ui = self.ui_font;
        let workspace_id = self.workspace_view_id;
        let root = self.kanban_root.clone();
        // Built inside the panel read on borrowed rows: no per-frame
        // snapshot clone on the UI thread.
        self.left_panel_view.read(app, |panel, _| {
            let tabs: Vec<&TabData> = panel
                .tabs
                .iter()
                .filter(|tab| {
                    root.as_ref().is_none_or(|root| {
                        tab.project_key
                            .as_deref()
                            .is_some_and(|key| Path::new(key) == root.as_path())
                    })
                })
                .filter(|tab| !tab_is_asleep(tab))
                .filter(|tab| !super::home::is_home(Path::new(&tab.cwd)))
                .collect();

            let mut columns: Vec<Vec<&TabData>> =
                vec![Vec::new(), Vec::new(), Vec::new(), Vec::new()];
            for tab in &tabs {
                let index = match kanban_column(tab) {
                    KanbanColumn::Draft => 0,
                    KanbanColumn::InProgress => 1,
                    KanbanColumn::AwaitingYou => 2,
                    KanbanColumn::Done => 3,
                };
                columns[index].push(tab);
            }
            // Drafts keep sidebar order unless the person dragged them.
            if !self.kanban_draft_order.is_empty() {
                columns[0].sort_by_key(|tab| {
                    self.kanban_draft_order
                        .iter()
                        .position(|tab_id| *tab_id == tab.id)
                        .unwrap_or(usize::MAX)
                });
            }

            let project_name = root
                .as_ref()
                .and_then(|root| root.file_name())
                .map(|name| name.to_string_lossy().into_owned())
                .or_else(|| tabs.first().and_then(|tab| tab.project_label.clone()))
                .unwrap_or_else(|| crate::i18n::translate("workspace.kanban.title", "Kanban"));
            let working = columns[1].len();
            let awaiting = columns[2].len();

            let back = {
                let mouse = self.kanban_mouse("kanban-back");
                Hoverable::new(mouse, move |state| {
                    let theme = theme;
                    ConstrainedBox::new(
                        Container::new(
                            Align::new(render_icon(
                                AppIcon::ArrowLeft,
                                if state.is_hovered() {
                                    theme.main_text()
                                } else {
                                    theme.sub_text()
                                },
                                14.0,
                            ))
                            .finish(),
                        )
                        .with_background_color(if state.is_hovered() {
                            theme.surface_2()
                        } else {
                            theme.surface_1()
                        })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                        .finish(),
                    )
                    .with_width(28.0)
                    .with_height(28.0)
                    .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(workspace_id, WorkspaceAction::GoHome);
                })
                .finish()
            };
            let header = Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(10.0)
                    .with_child(back)
                    .with_child(
                        Expanded::new(
                            1.0,
                            Flex::column()
                                .with_spacing(3.0)
                                .with_child(
                                    Text::new(
                                        project_name,
                                        ui,
                                        crate::theme::type_scale::display(),
                                    )
                                    .with_color(theme.main_text())
                                    .with_style(Properties::default().weight(Weight::Semibold))
                                    .finish(),
                                )
                                .with_child(
                                    Text::new(
                                        crate::i18n::translate_fmt("workspace.kanban.subtitle", "Kanban · {working} working · {awaiting} awaiting you", &[("working", &working.to_string()), ("awaiting", &awaiting.to_string())]),
                                        ui,
                                        crate::theme::type_scale::body(),
                                    )
                                    .with_color(theme.sub_text())
                                    .finish(),
                                )
                                .finish(),
                        )
                        .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(24.0)
            .with_padding_right(24.0)
            .with_padding_top(14.0)
            .with_padding_bottom(14.0)
            .finish();

            // The board takes the full width it is given (right of the rail
            // and the Home sidebar): column widths share what is there,
            // with a 240px floor per column — below that the board scrolls
            // sideways instead of squeezing cards unreadable.
            let window_width = app
                .windows()
                .platform_window(self.window_id)
                .map(|window| window.size().x())
                .unwrap_or(1200.0);
            let panel_width = if self.left_panel_visible {
                self.left_panel_state
                    .lock()
                    .ok()
                    .map(|state| state.size())
                    .unwrap_or(256.0)
            } else {
                0.0
            };
            let right_width = if self.right_panel_visible {
                self.right_panel_state
                    .lock()
                    .ok()
                    .map(|state| state.size())
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            let available = (window_width
                - super::app_rail::RAIL_WIDTH
                - panel_width
                - right_width
                - 48.0
                - 36.0)
                .max(0.0);
            let column_width = (available / 4.0).max(240.0);
            let mut row = Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(12.0);
            for (index, column) in KanbanColumn::ALL.iter().enumerate() {
                let cards: Vec<Box<dyn Element>> = columns[index]
                    .iter()
                    .map(|tab| self.kanban_card(tab, *column))
                    .collect();
                row = row.with_child(
                    ConstrainedBox::new(self.kanban_column(*column, index, cards))
                        .with_width(column_width)
                        .finish(),
                );
            }
            let board = warpui::elements::ClippedScrollable::horizontal(
                self.kanban_board_scroll.clone(),
                Container::new(row.finish())
                    .with_padding_left(24.0)
                    .with_padding_right(24.0)
                    .with_padding_bottom(16.0)
                    .finish(),
                ScrollbarWidth::Auto,
                theme.outline().into(),
                theme.sub_text().into(),
                theme.content_background().into(),
            )
            .with_overlayed_scrollbar()
            .finish();

            Container::new(
                Flex::column()
                    .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_child(header)
                    .with_child(Expanded::new(1.0, board).finish())
                    .finish(),
            )
            .with_background_color(theme.content_background())
            .finish()
        })
    }

    fn kanban_mouse(&self, key: &str) -> MouseStateHandle {
        self.new_tab_picker_mouse_states
            .borrow_mut()
            .entry(key.to_string())
            .or_default()
            .clone()
    }

    fn kanban_column_scroll(&self, column: usize) -> warpui::elements::ClippedScrollStateHandle {
        self.kanban_column_scrolls
            .borrow_mut()
            .entry(column)
            .or_default()
            .clone()
    }

    fn kanban_column(
        &self,
        column: KanbanColumn,
        index: usize,
        cards: Vec<Box<dyn Element>>,
    ) -> Box<dyn Element> {
        let theme = self.theme;
        let ui = self.ui_font;
        let count = cards.len();
        let heading = Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(column_mark(&theme, column, 13.0))
                .with_child(medium(ui, column.label(), 12.5, theme.main_text()))
                .with_child(label(ui, &count.to_string(), 12.0, theme.sub_text()))
                .finish(),
        )
        .with_padding_left(4.0)
        .with_padding_top(4.0)
        .with_padding_bottom(10.0)
        .finish();
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(8.0);
        for card in cards {
            list = list.with_child(card);
        }
        if count == 0 {
            list = list.with_child(
                Container::new(label(ui, column.empty_words(), 12.0, theme.disabled_text()))
                    .with_padding_left(4.0)
                    .with_padding_top(2.0)
                    .finish(),
            );
        }
        let scroll = warpui::elements::ClippedScrollable::vertical(
            self.kanban_column_scroll(index),
            Container::new(list.finish())
                .with_padding_bottom(40.0)
                .finish(),
            ScrollbarWidth::Auto,
            theme.outline().into(),
            theme.sub_text().into(),
            theme.content_background().into(),
        )
        .with_overlayed_scrollbar()
        .finish();
        let panel = Container::new(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(heading)
                .with_child(Expanded::new(1.0, scroll).finish())
                .finish(),
        )
        .with_background_color(theme.surface_1())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(8.0)
        .finish();
        if column == KanbanColumn::Draft {
            DropTarget::new(panel, KanbanDraftDropTarget { tab_id: None }).finish()
        } else {
            panel
        }
    }

    fn kanban_card(&self, tab: &TabData, column: KanbanColumn) -> Box<dyn Element> {
        let theme = self.theme;
        let ui = self.ui_font;
        let workspace_id = self.workspace_view_id;
        let tab_id = tab.id;
        let state_color = column.color(&theme);

        // Top: its state's mark, the branch, who is on it at the right.
        let branch = tab
            .branch
            .clone()
            .filter(|branch| !branch.is_empty())
            .unwrap_or_else(|| {
                Path::new(&tab.cwd)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| tab.label.clone())
            });
        // The branch gives way first: it truncates inside its own slot
        // instead of pushing the agent badge off the card's edge.
        let meta = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(
                ConstrainedBox::new(Align::new(dot(state_color, 7.0)).finish())
                    .with_width(14.0)
                    .with_height(14.0)
                    .finish(),
            )
            .with_child(
                Expanded::new(
                    1.0,
                    warpui::elements::Shrinkable::new(
                        1.0,
                        Text::new(branch, self.mono_font, crate::theme::type_scale::small())
                            .with_color(theme.sub_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .finish(),
            )
            .with_child(agent_badge(&theme, tab.agents.first()));

        let mut body = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(6.0)
            .with_child(meta.finish())
            .with_child(label(ui, &tab.label, 13.0, theme.main_text()));

        let words = match tab.agent_status {
            WorktreeAgentStatus::Working { .. } => crate::i18n::intern_label(crate::i18n::translate("workspace.panel_tabs.status-working", "Working")),
            WorktreeAgentStatus::Permission => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.needs-you", "Needs you")),
            WorktreeAgentStatus::Review => crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.ready-for-review", "Ready for review")),
            WorktreeAgentStatus::Failed => crate::i18n::intern_label(crate::i18n::translate("workspace.panel_tabs.status-failed", "Failed")),
            WorktreeAgentStatus::Idle => {
                if tab.agents.iter().any(|agent| agent.activity_known) {
                    crate::i18n::intern_label(crate::i18n::translate("automations.agent-state.done", "Done")) 
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.kanban.not-started", "Not started")) 
                }
            }
        };
        let detail = match tab.agents.first().and_then(|agent| agent.tool) {
            Some(tool) => format!("{} · {words}", tool.label()),
            None => words.to_string(),
        };
        body = body.with_child(label(ui, &detail, 12.0, theme.sub_text()));

        let mut chips = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        chips = chips.with_child(outline_chip(ui, &theme, column.short_state(), state_color));
        if tab.diff_files > 0 {
            chips = chips.with_child(outline_chip(
                ui,
                &theme,
                &format!("+{} −{}", tab.diff_added, tab.diff_deleted),
                theme.sub_text(),
            ));
        }
        chips = chips
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(self.kanban_open_button(tab_id));
        let body = body.with_child(chips.finish()).finish();

        let attention = column == KanbanColumn::AwaitingYou;
        let at_work = column == KanbanColumn::InProgress;
        let theme_copy = theme;
        let card = Hoverable::new(
            self.kanban_mouse(&format!("kanban_tab_{tab_id}")),
            move |state| {
                let border = if attention {
                    tint(
                        theme_copy.ui_yellow(),
                        if state.is_hovered() { 220 } else { 150 },
                    )
                } else if state.is_hovered() {
                    theme_copy.sub_text()
                } else {
                    theme_copy.outline()
                };
                Container::new(body)
                    .with_background_color(theme_copy.pane_surface())
                    .with_border(Border::all(1.0).with_border_color(border))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .with_padding_left(10.0)
                    .with_padding_right(10.0)
                    .with_padding_top(8.0)
                    .with_padding_bottom(9.0)
                    .finish()
            },
        )
        .with_defer_events_to_children()
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace_id, WorkspaceAction::SelectTab { tab_id });
        })
        .finish();
        let card = if at_work {
            Box::new(super::workspace_activity::EdgeLap::new(
                card,
                super::worktree_status::WORKING_AMBER,
                8.0,
            )) as Box<dyn Element>
        } else {
            card
        };
        if column != KanbanColumn::Draft {
            return card;
        }
        // Drafts reorder among themselves; the other columns are derived
        // from the agents, so their cards cannot be dragged between them.
        let drag_state = self
            .kanban_drag_states
            .borrow_mut()
            .entry(tab_id)
            .or_default()
            .clone();
        let draggable = Draggable::new(drag_state, card)
            .with_keep_original_visible(true)
            .with_drop_target_at_pointer()
            .with_accepted_by_drop_target_fn(move |data, _| {
                match data.as_any().downcast_ref::<KanbanDraftDropTarget>() {
                    Some(target) if target.tab_id != Some(tab_id) => AcceptedByDropTarget::Yes,
                    _ => AcceptedByDropTarget::No,
                }
            })
            .on_drop(move |ctx, _, _, data| {
                if let Some(target) =
                    data.and_then(|data| data.as_any().downcast_ref::<KanbanDraftDropTarget>())
                {
                    ctx.dispatch_typed_action_for(
                        workspace_id,
                        WorkspaceAction::ReorderKanbanDraft {
                            source_tab_id: tab_id,
                            target_tab_id: target.tab_id,
                        },
                    );
                }
            })
            .finish();
        DropTarget::new(
            draggable,
            KanbanDraftDropTarget {
                tab_id: Some(tab_id),
            },
        )
        .finish()
    }

    fn kanban_open_button(&self, tab_id: usize) -> Box<dyn Element> {
        let theme = self.theme;
        let workspace_id = self.workspace_view_id;
        Hoverable::new(
            self.kanban_mouse(&format!("kanban_open_{tab_id}")),
            move |state| {
                Container::new(render_icon(
                    AppIcon::Terminal,
                    if state.is_hovered() {
                        theme.main_text()
                    } else {
                        theme.sub_text()
                    },
                    13.0,
                ))
                .with_background_color(if state.is_hovered() {
                    theme.surface_3()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                .with_uniform_padding(4.0)
                .finish()
            },
        )
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| {
            ctx.dispatch_typed_action_for(workspace_id, WorkspaceAction::SelectTab { tab_id });
        })
        .finish()
    }
}

fn tint(color: ColorU, alpha: u8) -> ColorU {
    ColorU::new(color.r, color.g, color.b, alpha)
}

fn dot(color: ColorU, size: f32) -> Box<dyn Element> {
    ConstrainedBox::new(
        Container::new(Empty::new().finish())
            .with_background_color(color)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(size / 2.0)))
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish()
}

/// A column's mark: a dot in its colour, a tick when done, a warning when
/// it waits on the person (as on the coordination board).
fn column_mark(theme: &Theme, column: KanbanColumn, size: f32) -> Box<dyn Element> {
    let color = column.color(theme);
    let mark = match column {
        KanbanColumn::Done => render_icon(AppIcon::CircleCheck, color, size),
        KanbanColumn::AwaitingYou => render_icon(AppIcon::TriangleAlert, color, size),
        _ => Align::new(dot(color, size * 0.62)).finish(),
    };
    ConstrainedBox::new(mark)
        .with_width(size)
        .with_height(size)
        .finish()
}

/// The first agent's mark in a small circle, where a board shows who.
fn agent_badge(
    theme: &Theme,
    agent: Option<&super::worktree_status::SidebarAgent>,
) -> Box<dyn Element> {
    let mark = match agent.and_then(|agent| agent.tool) {
        Some(tool) => render_icon(
            crate::console::ai_toolbar::brand_icon(tool),
            theme.main_text(),
            12.0,
        ),
        None => render_icon(AppIcon::Agent, theme.disabled_text(), 12.0),
    };
    ConstrainedBox::new(
        Container::new(Align::new(mark).finish())
            .with_background_color(theme.surface_3())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .finish(),
    )
    .with_width(20.0)
    .with_height(20.0)
    .finish()
}

/// A small outlined chip, as the coordination board's cards use.
fn outline_chip(ui: FamilyId, theme: &Theme, text: &str, color: ColorU) -> Box<dyn Element> {
    Container::new(one_line(ui, text, 11.0, color))
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
        .with_padding_left(7.0)
        .with_padding_right(7.0)
        .with_padding_top(1.0)
        .with_padding_bottom(1.0)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::left_panel::TabData;
    use crate::workspace::worktree_status::SidebarAgent;

    fn tab(status: WorktreeAgentStatus, activity_known: bool) -> TabData {
        TabData {
            id: 1,
            workspace_id: None,
            label: "ws".into(),
            branch_subtitle: None,
            group: None,
            color: None,
            is_running: false,
            title: "ws".into(),
            cwd: "/work/ws".into(),
            project_key: Some("/work".into()),
            project_label: Some("proj".into()),
            purpose_label: String::new(),
            is_work_item: true,
            ai_tool: None,
            last_command: None,
            agent_status: status.clone(),
            agents: vec![SidebarAgent {
                image: None,
                pane_id: uuid::Uuid::new_v4(),
                tool: None,
                status,
                base_status: WorktreeAgentStatus::Idle,
                cli: true,
                activity_known,
                now: Default::default(),
            }],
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

    #[test]
    fn columns_follow_what_the_agent_is_doing() {
        assert_eq!(
            kanban_column(&tab(
                WorktreeAgentStatus::Working {
                    label: String::new()
                },
                true
            )),
            KanbanColumn::InProgress
        );
        assert_eq!(
            kanban_column(&tab(WorktreeAgentStatus::Permission, true)),
            KanbanColumn::AwaitingYou
        );
        assert_eq!(
            kanban_column(&tab(WorktreeAgentStatus::Review, true)),
            KanbanColumn::AwaitingYou
        );
        assert_eq!(
            kanban_column(&tab(WorktreeAgentStatus::Failed, true)),
            KanbanColumn::AwaitingYou
        );
        assert_eq!(
            kanban_column(&tab(WorktreeAgentStatus::Idle, true)),
            KanbanColumn::Done
        );
        assert_eq!(
            kanban_column(&tab(WorktreeAgentStatus::Idle, false)),
            KanbanColumn::Draft
        );
    }
}
