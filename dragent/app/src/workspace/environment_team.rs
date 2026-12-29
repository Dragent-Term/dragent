//! The team of the agent in front, in the Environment card: how far it is,
//! which opens its board, and a line for each worker, which opens the worker.
//! A lead in a terminal has no other place that shows them.

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Expanded, Flex, Hoverable, ParentElement, Text,
};
use warpui::platform::Cursor;
use warpui::text_layout::ClipConfig;
use warpui::AppContext;
use warpui_core::scene::{CornerRadius, Radius};

use dragent_host::team::TeamStatus;

use super::project_prompt::{env_row, EnvRowCtx, EnvironmentTrailing};
use super::team_place::{standing, TeamPlaceAction};
use super::view::WorkspaceView;
use super::WorkspaceAction;
use crate::chat::layout::duration_words;
use crate::chat::workers::{sign, Standing};
use crate::i18n::{translate, translate_fmt};
use crate::icons::AppIcon;
use crate::teams::sidebar::{CoordinationGroup, GroupTask};
use crate::theme::type_scale;

/// More workers than this are on the board.
const MOST: usize = 5;

fn at_work(group: &CoordinationGroup) -> bool {
    matches!(group.status, TeamStatus::Planning | TeamStatus::Running)
}

/// The team to show among `groups`, newest first: the one the agent in front
/// leads or works for, else one at work that an agent of `beside` leads.
fn shown<'a>(groups: &'a [CoordinationGroup], front: Option<&str>, beside: &[String]) -> Option<&'a CoordinationGroup> {
    let led_by = |group: &CoordinationGroup, session: &str| group.lead_pane.as_deref() == Some(session);
    let in_front = front.and_then(|front| {
        let led = || groups.iter().filter(move |group| led_by(group, front));
        led()
            .find(|group| at_work(group))
            .or_else(|| led().next())
            .or_else(|| groups.iter().find(|group| group.task_of(front).is_some()))
    });
    in_front.or_else(|| groups.iter().find(|group| at_work(group) && beside.iter().any(|session| led_by(group, session))))
}

/// "2 of 7 done · 3 at work", or "1 needs you · 2 of 7 done": the card has
/// room for two of them.
fn far(group: &CoordinationGroup) -> String {
    let mut parts = Vec::new();
    match (group.waiting(), group.status) {
        (1, _) => parts.push(translate("workspace.coordination_row.needs-you-one", "1 needs you")),
        (2.., _) => {
            let count = group.waiting().to_string();
            parts.push(translate_fmt("workspace.coordination_row.needs-you-other", "{count} need you", &[("count", &count)]));
        }
        (_, TeamStatus::Planning) => parts.push(translate("workspace.panel_coordination.state-planning", "planning")),
        (_, TeamStatus::Stopped) => parts.push(translate("workspace.panel_coordination.lead-stopped", "stopped")),
        _ => {}
    }
    let (done, total) = group.progress();
    if total > 0 {
        let (done, total) = (done.to_string(), total.to_string());
        parts.push(translate_fmt("chat.crew.done", "{done} of {total} done", &[("done", &done), ("total", &total)]));
    }
    let busy = group.tasks.iter().filter(|task| task.under_way()).count();
    if busy > 0 && at_work(group) && group.waiting() == 0 {
        parts.push(translate_fmt("chat.crew.at-work", "{count} at work", &[("count", &busy.to_string())]));
    }
    parts.join(" · ")
}

/// Those that were started: who waits for the person first, then who works,
/// then the rest, the last to end first.
fn workers(group: &CoordinationGroup) -> Vec<&GroupTask> {
    let mut started: Vec<&GroupTask> = group.tasks.iter().filter(|task| task.worker_pane.is_some()).collect();
    started.sort_by_key(|task| match standing(task) {
        Standing::NeedsYou | Standing::Undecided => (0, 0),
        Standing::Working | Standing::Quiet => (1, 0),
        Standing::Done | Standing::Failed | Standing::Stopped => (2, -task.ended_ms.unwrap_or(0)),
    });
    started
}

/// "Codex · working", or how long it took.
fn about(task: &GroupTask) -> String {
    let took = || Some(duration_words((task.ended_ms? - task.started_ms?).max(0)));
    let state = match standing(task) {
        // The whole width for it: the icon says whose it is.
        Standing::NeedsYou => return translate("teams.task.waiting-approval", "waiting for your approval"),
        Standing::Undecided => Some(translate("teams.task.needs-decision", "needs decision")),
        Standing::Working => Some(translate("teams.task.working", "working")),
        Standing::Quiet => Some(translate("teams.task.blocked", "blocked")),
        Standing::Failed => Some(translate("teams.task.failed", "failed")),
        Standing::Stopped => Some(translate("teams.task.cancelled", "cancelled")),
        Standing::Done => took(),
    };
    let name = task.agent.as_deref().map(crate::chat::tab::state::agent_name);
    name.into_iter().chain(state).collect::<Vec<_>>().join(" · ")
}

fn worker_row(cx: &EnvRowCtx<'_>, team: &str, task: &GroupTask) -> Box<dyn Element> {
    let (theme, ui, view) = (*cx.theme, cx.ui_font, cx.workspace_view_id);
    let line = |text: String, size, color| {
        Text::new(text, ui, size).with_color(color).soft_wrap(false).with_clip(ClipConfig::ellipsis()).finish()
    };
    let state = standing(task);
    let below = match state {
        Standing::NeedsYou | Standing::Undecided => theme.ui_yellow(),
        _ => theme.disabled_text(),
    };
    let words = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(line(task.title.clone(), type_scale::body(), theme.main_text()))
        .with_child(line(about(task), type_scale::small(), below));
    let row = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(crate::chat::tab::agent_icon(task.agent.as_deref().unwrap_or_default(), &theme, 16.0))
        .with_child(Expanded::new(1.0, words.finish()).finish())
        .with_child(sign(state, &theme))
        .finish();
    let mouse = cx.mouse_states.borrow_mut().entry(format!("wenv_worker_{team}_{}", task.id)).or_default().clone();
    let open = TeamPlaceAction::Worker {
        session: task.worker_pane.clone().unwrap_or_default(),
        folder: task.workspace.clone(),
    };
    Hoverable::new(mouse, move |state| {
        let row = Container::new(row)
            .with_horizontal_padding(10.0)
            .with_vertical_padding(6.0)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)));
        match state.is_hovered() {
            true => row.with_background_color(theme.sidebar_row_hover()).finish(),
            false => row.finish(),
        }
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view, WorkspaceAction::TeamPlace(open.clone())))
    .finish()
}

/// Once the team is over only the way to its board is left.
pub(super) fn render(cx: &EnvRowCtx<'_>, group: &CoordinationGroup) -> Box<dyn Element> {
    let board = || Some(WorkspaceAction::TeamPlace(TeamPlaceAction::Board(group.id.clone())));
    let far = Some(far(group)).filter(|far| !far.is_empty());
    let mut rows = Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_child(env_row(
        cx,
        "wenv_team",
        AppIcon::Layers,
        &translate("chat.crew.team", "Team"),
        far,
        EnvironmentTrailing::Icon(AppIcon::ChevronRight),
        false,
        board(),
    ));
    if !at_work(group) {
        return rows.finish();
    }
    let workers = workers(group);
    for task in workers.iter().take(MOST) {
        rows = rows.with_child(worker_row(cx, &group.id, task));
    }
    if workers.len() > MOST {
        let more = (workers.len() - MOST).to_string();
        rows = rows.with_child(env_row(
            cx,
            "wenv_team_more",
            AppIcon::Ellipsis,
            &translate_fmt("workspace.project_prompt.show-more", "Show {count} more", &[("count", &more)]),
            None,
            EnvironmentTrailing::None,
            false,
            board(),
        ));
    }
    rows.finish()
}

impl WorkspaceView {
    pub(super) fn render_environment_team(&self, cx: &EnvRowCtx<'_>, app: &AppContext) -> Option<Box<dyn Element>> {
        if self.coordination_groups.is_empty() {
            return None;
        }
        let front = self.session_of(self.active_tab_id, app);
        let beside: Vec<String> = self.tabs.iter().filter_map(|tab| self.session_of(tab.id, app)).collect();
        shown(&self.coordination_groups, front.as_deref(), &beside).map(|group| render(cx, group))
    }
}

/// A team at work, for the screen previews.
pub(super) fn preview(cx: &EnvRowCtx<'_>) -> Box<dyn Element> {
    let task = |id: &str, agent: &str, title: &str, status: &str, asks: bool| {
        serde_json::json!({"id": id, "title": title, "status": status, "review": false, "workspace": null,
            "worker_pane": id, "agent": agent, "started_ms": 1_000, "asks": asks,
            "ended_ms": (status == "done").then_some(202_000)})
    };
    let group = serde_json::from_value(serde_json::json!({
        "id": "team-1", "title": "Invites", "status": "running", "needs_you": 0, "lead_pane": "lead",
        "tasks": [
            task("t1", "opencode", "Database table for invites", "done", false),
            task("t2", "codex", "Build the invite endpoint", "running", false),
            task("t3", "claude", "Send the invitation email", "running", true),
        ],
    }));
    match group {
        Ok(group) => render(cx, &group),
        Err(_) => warpui::elements::Empty::new().finish(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, status: &str, lead: &str, tasks: serde_json::Value) -> CoordinationGroup {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "status": status, "needs_you": 0, "lead_pane": lead, "tasks": tasks,
        }))
        .unwrap()
    }

    fn task(id: &str, status: &str, ended: Option<i64>) -> serde_json::Value {
        serde_json::json!({"id": id, "title": id, "status": status, "review": false, "workspace": null,
            "worker_pane": id, "agent": "codex", "started_ms": 1_000, "ended_ms": ended})
    }

    #[test]
    fn the_team_of_the_agent_in_front_is_shown() {
        let groups = [
            group("new", "done", "a", serde_json::json!([])),
            group("old", "running", "a", serde_json::json!([task("w", "running", None)])),
            group("over", "done", "b", serde_json::json!([])),
        ];
        let beside = ["a".to_string(), "b".to_string()];
        let id = |front, beside: &[String]| shown(&groups, front, beside).map(|group| group.id.as_str());
        assert_eq!(id(Some("a"), &beside), Some("old"));
        assert_eq!(id(Some("w"), &[]), Some("old"));
        assert_eq!(id(Some("b"), &beside), Some("over"));
        // Another agent in front: only a team still at work beside it.
        assert_eq!(id(Some("mine"), &beside), Some("old"));
        assert_eq!(id(Some("mine"), &beside[1..]), None);
    }

    #[test]
    fn who_waits_comes_first_and_the_heading_says_how_far_it_is() {
        let mut held = group(
            "team",
            "running",
            "a",
            serde_json::json!([
                task("t1", "done", Some(11_000)),
                task("t2", "done", Some(21_000)),
                task("t3", "running", None),
                task("t4", "running", None),
                {"id": "t5", "title": "t5", "status": "pending", "review": false, "workspace": null, "worker_pane": null},
            ]),
        );
        held.tasks[3].asks = true;
        let order: Vec<_> = workers(&held).iter().map(|task| task.id.as_str()).collect();
        assert_eq!(order, ["t4", "t3", "t2", "t1"]);
        assert_eq!(far(&held), "1 needs you · 2 of 5 done");
        assert_eq!(about(&held.tasks[3]), "waiting for your approval");
        held.tasks[3].asks = false;
        assert_eq!(far(&held), "2 of 5 done · 2 at work");
        assert_eq!(about(&held.tasks[2]), "Codex · working");
        assert_eq!(about(&held.tasks[0]), "Codex · 10s");
        held.status = TeamStatus::Stopped;
        held.tasks.truncate(2);
        assert_eq!(far(&held), "stopped · 2 of 2 done");
    }
}
