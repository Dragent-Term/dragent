//! A worker's own tab has a bar over it that says who it is and leads back
//! to where the person came from: its lead, or the Agent Coordination page.

use std::path::PathBuf;

use warpui::elements::{
    ConstrainedBox, Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable,
    MainAxisAlignment, MainAxisSize, ParentElement, Text,
};
use warpui::fonts::{Properties, Weight};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::{AppContext, SingletonEntity, TypedActionView, UpdateView, ViewContext};
use warpui_core::scene::Border;

use super::chat_tabs::pane_of;
use super::environment_panel::EnvironmentPage;
use super::pane::WorkspacePane;
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::chat::layout::{duration_words, running_time};
use crate::chat::workers::{sign, Standing};
use crate::i18n::translate;
use crate::icons::{render_icon, AppIcon};
use crate::teams::sidebar::{CoordinationGroup, GroupTask};
use crate::theme::{type_scale, Theme};
use dragent_host::team::TaskStatus;

#[derive(Clone, Debug, PartialEq)]
pub enum TeamPlaceAction {
    /// A coordination's lead: its tab, or the page when it isn't open.
    Lead(String),
    Board(String),
    /// The worker of this session.
    Worker { session: String, folder: Option<PathBuf> },
    /// From a worker to where the person came from.
    Back,
    /// From a worker to its lead.
    Close,
    /// What the worker in front changed.
    Changes,
    /// The workspace of this folder.
    Folder(PathBuf),
}

/// Where the worker in front was reached from.
#[derive(Default)]
pub(crate) struct TeamPlace {
    /// This team on the Agent Coordination page.
    from_board: Option<String>,
}

/// What a worker is at, for the sign at the end of its bar.
pub(super) fn standing(task: &GroupTask) -> Standing {
    match task.status {
        _ if task.asks => Standing::NeedsYou,
        TaskStatus::Starting | TaskStatus::Running => Standing::Working,
        TaskStatus::Pending | TaskStatus::Blocked => Standing::Quiet,
        TaskStatus::NeedsDecision => Standing::Undecided,
        TaskStatus::Done => Standing::Done,
        TaskStatus::Failed => Standing::Failed,
        TaskStatus::Cancelled => Standing::Stopped,
    }
}

/// "Codex · 6m 2s".
fn about(task: &GroupTask, now_ms: i64) -> String {
    let name = task.agent.as_deref().map(crate::chat::tab::state::agent_name);
    let time = task.started_ms.map(|started| match task.ended_ms {
        Some(ended) => duration_words((ended - started).max(0)),
        None => running_time(started, now_ms),
    });
    name.into_iter().chain(time).collect::<Vec<_>>().join(" · ")
}

/// The worker in a pane, as its bar shows it.
pub(crate) struct WorkerBar<'a> {
    pub task: &'a GroupTask,
    pub changed: (usize, usize),
    pub from_board: bool,
    pub now_ms: i64,
}

pub(crate) fn worker_bar(
    held: &WorkerBar<'_>,
    theme: &Theme,
    ui: warpui::fonts::FamilyId,
    mouse: impl Fn(&str) -> warpui_core::elements::MouseStateHandle,
    act: impl Fn(&mut warpui_core::EventContext, WorkspaceAction) + Clone + 'static,
) -> Box<dyn Element> {
    let theme = *theme;
    let small = |key: &str, icon: AppIcon, name: String, action: TeamPlaceAction| {
        let act = act.clone();
        Hoverable::new(mouse(key), move |state| {
            let color = if state.is_hovered() { theme.main_text() } else { theme.sub_text() };
            let icon = Container::new(render_icon(icon, color, 13.0)).with_uniform_padding(4.0).finish();
            crate::machine_ui::with_tooltip(&theme, ui, icon, state.is_hovered(), &name)
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |ctx, _, _| act(ctx, WorkspaceAction::TeamPlace(action.clone())))
        .finish()
    };
    let words = |text: String, size: f32, color, weight| {
        Text::new(text, ui, size)
            .with_color(color)
            .with_style(Properties::default().weight(weight))
            .soft_wrap(false)
            .with_clip(ClipConfig::ellipsis())
            .finish()
    };
    let back = match held.from_board {
        true => translate("workspace.team_place.back-to-board", "Back to the board"),
        false => translate("workspace.team_place.back-to-lead", "Back to the lead"),
    };
    let mut meta = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(words(about(held.task, held.now_ms), type_scale::small(), theme.sub_text(), Weight::Normal));
    let (added, deleted) = held.changed;
    if added + deleted > 0 {
        let act = act.clone();
        meta = meta.with_child(
            Hoverable::new(mouse("team-worker-changes"), move |state| {
                let faint = |color: warpui_core::color::ColorU| warpui_core::color::ColorU {
                    a: if state.is_hovered() { 255 } else { 200 },
                    ..color
                };
                Flex::row()
                    .with_spacing(4.0)
                    .with_child(words(format!("+{added}"), type_scale::small(), faint(theme.ui_green()), Weight::Medium))
                    .with_child(words(format!("−{deleted}"), type_scale::small(), faint(theme.ui_red()), Weight::Medium))
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| act(ctx, WorkspaceAction::TeamPlace(TeamPlaceAction::Changes)))
            .finish(),
        );
    }
    let who = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_main_axis_size(MainAxisSize::Max)
        .with_main_axis_alignment(MainAxisAlignment::Center)
        .with_spacing(1.0)
        .with_child(words(held.task.title.clone(), type_scale::body(), theme.main_text(), Weight::Medium))
        .with_child(meta.finish())
        .finish();
    let agent = held.task.agent.as_deref().unwrap_or_default();
    let close = translate("workspace.team_place.close-worker", "Close");
    let bar = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(small("team-worker-back", AppIcon::ArrowLeft, back, TeamPlaceAction::Back))
        .with_child(crate::chat::tab::agent_icon(agent, &theme, 15.0))
        .with_child(Expanded::new(1.0, who).finish())
        .with_child(sign(standing(held.task), &theme))
        .with_child(small("team-worker-close", AppIcon::XClose, close, TeamPlaceAction::Close))
        .finish();
    let bar = Container::new(bar)
        .with_horizontal_padding(12.0)
        .with_background_color(theme.pane_surface())
        .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
        .finish();
    ConstrainedBox::new(bar).with_height(48.0).finish()
}

/// Workers at different points, for the screen previews.
pub(crate) fn preview(theme: &Theme, ui: warpui::fonts::FamilyId) -> Box<dyn Element> {
    let now_ms = 10_000_000;
    let task = |agent: &str, title: &str, status, asks, took: Option<i64>| GroupTask {
        id: "t1".into(),
        title: title.into(),
        status,
        review: false,
        workspace: None,
        worker_pane: None,
        earlier_workspaces: Vec::new(),
        earlier_panes: Vec::new(),
        agent: Some(agent.into()),
        started_ms: Some(now_ms - 372_000),
        ended_ms: took.map(|took| now_ms - 372_000 + took),
        asks,
    };
    let shown = [
        (task("codex", "Build the invite endpoint", TaskStatus::Running, false, None), (96, 4), false),
        (task("claude", "Send the invitation email", TaskStatus::Running, true, None), (0, 0), true),
        (task("opencode", "Database table for invites", TaskStatus::Done, false, Some(201_000)), (1204, 86), true),
    ];
    let mut column = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(24.0);
    for (task, changed, from_board) in &shown {
        let held = WorkerBar { task, changed: *changed, from_board: *from_board, now_ms };
        column = column.with_child(worker_bar(&held, theme, ui, |_| Default::default(), |_, _| {}));
    }
    Container::new(column.finish()).with_background_color(theme.pane_surface()).finish()
}

/// `groups` with their sessions named as the panes that show them.
pub(crate) fn as_panes(groups: &[CoordinationGroup]) -> Vec<CoordinationGroup> {
    let pane = |session: &mut String| {
        if let Ok(id) = uuid::Uuid::parse_str(session) {
            *session = pane_of(id).to_string();
        }
    };
    let mut groups = groups.to_vec();
    for group in &mut groups {
        group.lead_pane.iter_mut().for_each(pane);
        for task in &mut group.tasks {
            task.worker_pane.iter_mut().chain(&mut task.earlier_panes).for_each(pane);
        }
    }
    groups
}

impl WorkspaceView {
    /// What teams call the agent of tab `tab_id`.
    pub(super) fn session_of(&self, tab_id: usize, app: &AppContext) -> Option<String> {
        let tab = self.tabs.iter().find(|tab| tab.id == tab_id)?;
        Some(match &tab.pane {
            WorkspacePane::Chat(chat) => chat.as_ref(app).chat_id()?.to_string(),
            pane => pane.pane_uuid(app).to_string(),
        })
    }

    /// The worker in the tab in front.
    pub(crate) fn worker_in_front(&self, app: &AppContext) -> Option<(&CoordinationGroup, &GroupTask)> {
        if self.full_window_screen() || self.project_start_visible {
            return None;
        }
        let session = self.session_of(self.active_tab_id, app)?;
        self.coordination_groups
            .iter()
            .find_map(|group| Some((group, group.task_of(&session)?)))
    }

    /// Every tab here is a worker's: it is reached from its lead, and its
    /// bar says all a tab would.
    pub(crate) fn only_workers_here(&self, app: &AppContext) -> bool {
        let worker = |tab: &super::view::PaneTab| {
            self.session_of(tab.id, app)
                .is_some_and(|session| self.coordination_groups.iter().any(|group| group.task_of(&session).is_some()))
        };
        !self.tabs.is_empty() && self.tabs.iter().all(worker)
    }

    pub(crate) fn render_worker_bar(&self, app: &AppContext) -> Option<Box<dyn Element>> {
        let (group, task) = self.worker_in_front(app)?;
        let changed = self.left_panel_view.read(app, |panel, _| {
            let here = panel.tabs.iter().find(|tab| Some(tab.id) == panel.active_tab_id);
            here.map_or((0, 0), |tab| (tab.diff_added, tab.diff_deleted))
        });
        let view_id = self.workspace_view_id;
        let mice = &self.new_tab_picker_mouse_states;
        Some(worker_bar(
            &WorkerBar {
                task,
                changed,
                from_board: self.team_place.from_board.as_ref() == Some(&group.id),
                now_ms: chrono::Utc::now().timestamp_millis(),
            },
            &self.theme,
            self.ui_font,
            |key| mice.borrow_mut().entry(key.to_string()).or_default().clone(),
            move |ctx, action| ctx.dispatch_typed_action_for(view_id, action),
        ))
    }

    /// Show the worker of session `pane`; `board`: from this team's board.
    pub(crate) fn open_worker(
        &mut self,
        pane: &str,
        folder: Option<PathBuf>,
        board: Option<String>,
        ctx: &mut ViewContext<Self>,
    ) {
        self.team_place.from_board = board;
        if self.tab_with_pane(pane, ctx).is_some() {
            return self.open_team_pane(pane, folder, ctx);
        }
        // Its tab was closed: a chat opens again, and a terminal agent that
        // is gone leaves its task's details.
        let session = pane.to_string();
        let find = crate::bg::run_result(move || Ok(dragent_host::chat_seat::find(&session)));
        let pane = pane.to_string();
        ctx.spawn(find, move |view, chat, ctx| {
            if let Ok(Some(chat)) = chat {
                let address = crate::chat::tab::address::Address {
                    chat: Some(chat.id),
                    agent: chat.agent,
                    reading: None,
                    seen: 0,
                };
                view.close_teams(ctx);
                return view.open_chat_in_its_place(address, chat.folder, ctx);
            }
            let is_here = folder.as_deref().is_some_and(|folder| {
                crate::remote_fs::is_remote(folder) || view.workspace_for(folder).is_some()
            });
            if is_here {
                return view.open_team_pane(&pane, folder, ctx);
            }
            let task = view.coordination_groups.iter().find_map(|group| {
                Some((group.id.clone(), group.task_of(&pane)?.id.clone()))
            });
            if let Some((team, task)) = task {
                view.show_team_board(team, ctx);
                let page = view.teams_view.clone();
                ctx.update_view(&page, |page, ctx| page.handle_action(&crate::teams::TeamsAction::ShowTask(task), ctx));
            }
        });
    }

    fn open_lead(&mut self, team: &str, ctx: &mut ViewContext<Self>) {
        let group = self.coordination_groups.iter().find(|group| group.id == team);
        let lead = group.and_then(|group| group.lead_pane.clone());
        match lead.and_then(|lead| self.tab_with_pane(&lead, ctx)) {
            Some(tab_id) => {
                self.handle_action(&WorkspaceAction::SelectTab { tab_id }, ctx);
            }
            None => self.open_teams(Some(team.to_string()), ctx),
        }
    }

    pub(crate) fn team_place_action(&mut self, action: &TeamPlaceAction, ctx: &mut ViewContext<Self>) {
        let team = |view: &Self, ctx: &ViewContext<Self>| {
            view.worker_in_front(ctx).map(|(group, _)| group.id.clone())
        };
        match action {
            TeamPlaceAction::Lead(team) => self.open_lead(team, ctx),
            TeamPlaceAction::Board(team) => self.show_team_board(team.clone(), ctx),
            TeamPlaceAction::Worker { session, folder } => self.open_worker(session, folder.clone(), None, ctx),
            TeamPlaceAction::Back => {
                let Some(team) = team(self, ctx) else { return };
                match self.team_place.from_board.take().filter(|from| *from == team) {
                    // Closing the page then shows the lead, not this worker.
                    Some(team) => {
                        self.open_lead(&team, ctx);
                        self.open_teams(Some(team), ctx);
                    }
                    None => self.open_lead(&team, ctx),
                }
            }
            TeamPlaceAction::Close => {
                self.team_place.from_board = None;
                if let Some(team) = team(self, ctx) {
                    self.open_lead(&team, ctx);
                }
            }
            TeamPlaceAction::Folder(path) => match self.workspace_for(path) {
                Some(workspace_id) => self.handle_action(&WorkspaceAction::SelectProjectWorkspace { workspace_id }, ctx),
                None => {
                    let gone = translate("terminal.block.gone", "This workspace isn’t open any more.");
                    self.show_error_notice(crate::workspace::ErrorNotice::WorktreeOperationFailed, gone, ctx);
                }
            },
            TeamPlaceAction::Changes => {
                self.handle_action(
                    &WorkspaceAction::SetEnvironmentPage { page: EnvironmentPage::Changes },
                    ctx,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(status: &str, asks: bool) -> GroupTask {
        serde_json::from_value(serde_json::json!({
            "id": "t1", "title": "Build it", "status": status, "review": false, "workspace": null,
            "worker_pane": "p", "agent": "codex", "started_ms": 1_000, "asks": asks,
        }))
        .unwrap()
    }

    #[test]
    fn a_workers_bar_says_who_it_is_and_how_long_it_took() {
        let mut held = task("running", false);
        assert_eq!(about(&held, 63_000), "Codex · 1m 2s");
        held.ended_ms = Some(11_000);
        assert_eq!(about(&held, 63_000), "Codex · 10s");
        held.agent = None;
        assert_eq!(about(&held, 63_000), "10s");
    }

    #[test]
    fn a_question_comes_before_anything_else_a_worker_is_at() {
        assert_eq!(standing(&task("running", true)), Standing::NeedsYou);
        assert_eq!(standing(&task("running", false)), Standing::Working);
        assert_eq!(standing(&task("done", false)), Standing::Done);
    }
}
