//! How the Agent Coordination page looks. A split view: the coordinations
//! down a list on the left (a state mark, the title over a quiet line of
//! detail, progress and age at the end), the chosen one on the right with
//! its tabs and actions in a bar along the top, a header (state pill, large
//! title, who leads), then the plan beside a column of facts, or the
//! activity as a timeline.

use dragent_host::team::{
    Change, Cost, Message, MessageKind, Party, ReseatReason, Task, TaskStatus, Team, TeamEvent,
    TeamStatus, TeamSummary, Verdict,
};
use warpui::color::ColorU;
use warpui::elements::{
    Align, ChildAnchor, ClippedScrollable, ConstrainedBox, Container, CrossAxisAlignment,
    DispatchEventResult, Element, Empty, EventHandler, Expanded, Flex, MainAxisSize,
    OffsetPositioning, ParentElement, PositionedElementAnchor, PositionedElementOffsetBounds,
    SavePosition, ScrollbarWidth, Stack,
};
use warpui::fonts::FamilyId;
use warpui::AppContext;
use warpui_core::elements::Hoverable;
use warpui_core::platform::Cursor;
use warpui_core::scene::{Border, CornerRadius, Radius};

use super::{summary, DetailTab, ListFilter, TeamsAction, TeamsView, WorkerState};
use crate::automations::widgets::{button, field, label, one_line, ButtonKind};
use crate::icons::{render_icon, AppIcon};
use crate::machine_ui::{medium, semibold};
use crate::theme::Theme;

/// The list pane's width.
pub(super) const LIST_WIDTH: f32 = 320.0;
/// The facts column's width, beside the plan.
const RAIL_WIDTH: f32 = 300.0;
/// Below this, the facts fold under the header.
const WIDE_DETAIL: f32 = 860.0;

pub(super) fn render(view: &TeamsView, app: &AppContext) -> Box<dyn Element> {
    let theme = &view.theme;
    let body: Box<dyn Element> = if view.teams.is_empty() {
        match (&view.error, view.loading) {
            (Some(error), _) => centered(view, error, theme.ui_red()),
            (None, true) => centered(view, "Looking for coordinated work…", theme.sub_text()),
            (None, false) => empty_state(view, theme),
        }
    } else {
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                ConstrainedBox::new(if view.list_collapsed {
                    list_rail(view, theme)
                } else {
                    list_pane(view, theme)
                })
                .with_width(list_width(view))
                .finish(),
            )
            .with_child(rule(theme, true))
            .with_child(Expanded::new(1.0, detail_pane(view, theme)).finish())
            .finish()
    };
    let body = if let Some(task) = view
        .model_task
        .as_ref()
        .and_then(|id| view.team.as_ref()?.task(id))
    {
        let agent = task
            .agent
            .as_deref()
            .and_then(crate::automations::executor::prompt_agent);
        if let Some(agent) = agent {
            let id = task.id.clone();
            let selected = if task.model_locked {
                task.user_model.as_deref()
            } else {
                task.model.as_deref()
            };
            let pick_id = id.clone();
            let model_panel = super::models::ModelPanel {
                tab: view.model_tab,
                agents: vec![(agent, super::models::choices(agent, app))],
                on_tab: std::rc::Rc::new(TeamsAction::BrowseModelTab),
                on_pick: std::rc::Rc::new(move |_, model| TeamsAction::SetTaskModel {
                    task: pick_id.clone(),
                    model,
                }),
                on_favorite: std::rc::Rc::new(TeamsAction::ToggleModelFavorite),
            };
            let panel = super::models::picker(
                theme,
                view.ui_font,
                view.view_id,
                &view.mouse,
                &view.model_scroll,
                &view.model_editor,
                &view.model_query,
                agent,
                selected,
                &super::models::choices(agent, app),
                move |model| TeamsAction::SetTaskModel {
                    task: id.clone(),
                    model,
                },
                TeamsAction::CloseModelPicker,
                TeamsAction::ClearModelSearch,
                Some(model_panel),
            );
            let view_id = view.view_id;
            let catcher = EventHandler::new(Container::new(Empty::new().finish()).finish())
                .on_left_mouse_down(move |ctx, _, _| {
                    ctx.dispatch_typed_action_for(view_id, TeamsAction::CloseModelPicker);
                    DispatchEventResult::StopPropagation
                })
                .finish();
            let panel = EventHandler::new(panel)
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let mut stack = Stack::new().with_child(body);
            stack.add_overlay_child(catcher);
            stack
                .with_positioned_overlay_child(
                    panel,
                    OffsetPositioning::offset_from_save_position_element(
                        "team_task_model",
                        warpui::geometry::vector::vec2f(0.0, -6.0),
                        PositionedElementOffsetBounds::WindowByPosition,
                        PositionedElementAnchor::TopLeft,
                        ChildAnchor::BottomLeft,
                    ),
                )
                .finish()
        } else {
            body
        }
    } else {
        body
    };
    // Deleting a coordination asks first, over the whole page.
    let body = match (&view.confirm_delete, &view.team) {
        (Some(plan), Some(team)) => {
            let view_id = view.view_id;
            let scrim = EventHandler::new(
                Container::new(Empty::new().finish())
                    .with_background_color(theme.scrim(120))
                    .finish(),
            )
            .on_left_mouse_down(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(view_id, TeamsAction::CancelDelete);
                DispatchEventResult::StopPropagation
            })
            .finish();
            let card = EventHandler::new(delete_dialog(view, theme, team, plan))
                .on_left_mouse_down(|_, _, _| DispatchEventResult::StopPropagation)
                .finish();
            let mut stack = Stack::new().with_child(body);
            stack.add_overlay_child(scrim);
            stack.add_overlay_child(Align::new(card).finish());
            stack.finish()
        }
        _ => body,
    };
    Container::new(body)
        .with_background_color(theme.content_background())
        .finish()
}

/// "Delete <title>?": what goes (the workers' workspaces, tabs and
/// worktrees, uncommitted work named), and that the lead stays.
fn delete_dialog(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
    plan: &super::DeletePlan,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let names = |ids: &[String]| ids.join(", ");
    let removed: Vec<String> = plan
        .remove
        .iter()
        .map(|(task, path)| {
            let folder = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{task} ({folder})")
        })
        .collect();
    let mut lines = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0);
    let what = match (removed.len(), plan.workers.len()) {
        (0, 0) => "Nothing of its work is open: it only leaves the list.".to_string(),
        (0, tabs) => format!(
            "Closes {tabs} worker tab{}.",
            if tabs == 1 { "" } else { "s" }
        ),
        (count, _) => format!(
            "Closes the workers' tabs and {count} workspace{}, and removes {}: {}.",
            if count == 1 { "" } else { "s" },
            if count == 1 {
                "its worktree"
            } else {
                "their worktrees"
            },
            removed.join(", ")
        ),
    };
    lines = lines.with_child(label(ui, &what, 13.0, theme.main_text()));
    if !plan.dirty.is_empty() {
        lines = lines.with_child(label(
            ui,
            &format!("Changes not committed are lost in: {}.", names(&plan.dirty)),
            13.0,
            theme.ui_red(),
        ));
    }
    lines = lines.with_child(label(
        ui,
        "The lead's tab and workspace stay, as an ordinary workspace. Branches keep their commits.",
        13.0,
        theme.sub_text(),
    ));
    let buttons = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(8.0)
        .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
        .with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("delete-no"),
            None,
            "Cancel",
            ButtonKind::Secondary,
            Some(TeamsAction::CancelDelete),
        ))
        .with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("delete-yes"),
            Some(AppIcon::Trash),
            "Delete coordination",
            ButtonKind::Danger,
            Some(TeamsAction::ConfirmDelete),
        ))
        .finish();
    let card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0)
        .with_child(
            Flex::row()
                .with_spacing(10.0)
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_child(render_icon(AppIcon::Trash, theme.ui_red(), 16.0))
                .with_child(semibold(
                    ui,
                    format!("Delete “{}”?", team.title),
                    15.0,
                    theme.main_text(),
                ))
                .finish(),
        )
        .with_child(lines.finish())
        .with_child(buttons)
        .finish();
    ConstrainedBox::new(
        Container::new(card)
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .with_uniform_padding(20.0)
            .finish(),
    )
    .with_width(480.0)
    .finish()
}

// ── Pieces ───────────────────────────────────────────────────────────────────

/// Where the lead's message remembers being open, beside task ids.
const LEAD_DETAILS: &str = "lead";
/// How many files or checks a task's details list before "and N more".
const DETAIL_LIST_LIMIT: usize = 12;

mod activity;
mod conversation;
mod detail;
mod list;
mod tasks;
mod widgets;

use activity::*;
use conversation::*;
use detail::*;
use list::*;
use tasks::*;
use widgets::*;

pub(super) use tasks::task_style;
pub(super) use widgets::{agent_icon, agent_label};
#[cfg(test)]
mod tests {
    use super::*;

    fn team() -> Team {
        let task = |id: &str, status: &str, extra: serde_json::Value| {
            let mut task = serde_json::json!({
                "id": id, "title": id, "prompt": "", "kind": "work", "status": status,
                "created_at_ms": 0, "updated_at_ms": 0,
            });
            for (key, value) in extra.as_object().unwrap() {
                task[key] = value.clone();
            }
            task
        };
        serde_json::from_value(serde_json::json!({
            "id": "team-1", "title": "T", "project_root": "/w/app", "status": "running",
            "created_at_ms": 0, "updated_at_ms": 0,
            "tasks": [
                task("t1", "done", serde_json::json!({})),
                task("t2", "pending", serde_json::json!({"kind": "review", "review_of": "t1", "depends_on": ["t1"],
                    "result": {"summary": "fix it", "verdict": "changes"}})),
                task("t3", "pending", serde_json::json!({"depends_on": ["t2"]})),
                task("t4", "running", serde_json::json!({})),
                task("t5", "pending", serde_json::json!({})),
            ],
            "messages": [
                {"id": 1, "from": "lead", "to": "user", "kind": "needs_user", "body": "Resend or SES?", "at_ms": 0},
                {"id": 2, "from": "user", "to": "lead", "kind": "answer", "body": "Resend", "at_ms": 0},
                {"id": 3, "from": "lead", "to": "user", "kind": "question", "body": "Ship it?", "at_ms": 0},
            ],
            "events": [
                {"revision": 1, "at_ms": 0, "change": {"team": {"status": "planning"}}},
                {"revision": 2, "at_ms": 0, "change": {"task_added": {"task": "t1"}}},
                {"revision": 3, "at_ms": 0, "change": {"task": {"task": "t1", "status": "starting"}}},
                {"revision": 4, "at_ms": 0, "change": {"task": {"task": "t1", "status": "done"}}},
                {"revision": 5, "at_ms": 0, "change": {"changes_asked": {"review": "t2", "task": "t1"}}},
                {"revision": 6, "at_ms": 0, "change": {"message": {"id": 1, "to": "user"}}},
            ],
        }))
        .unwrap()
    }

    #[test]
    fn each_task_says_where_it_stands() {
        let theme = Theme::dark();
        let team = team();
        let style = |id: &str, worker| task_style(&theme, &team, team.task(id).unwrap(), worker).2;
        assert_eq!(style("t1", None), "done");
        assert_eq!(
            style("t2", None),
            "asked for changes; looks again after the fix"
        );
        assert_eq!(style("t3", None), "waits for t2");
        assert_eq!(
            style("t4", Some(WorkerState::NeedsApproval)),
            "waiting for your approval"
        );
        assert_eq!(style("t4", Some(WorkerState::Working)), "working");
        assert_eq!(style("t5", None), "ready to start");
    }

    #[test]
    fn a_question_is_open_until_the_person_answers() {
        let team = team();
        assert!(!unanswered(&team, &team.messages[0]), "answered by #2");
        assert!(unanswered(&team, &team.messages[2]));
        assert_eq!(project_name("/w/app"), "app");
        assert_eq!(
            crate::teams::team_from_alert("dragent-team:team-1"),
            Some("team-1")
        );
        assert_eq!(crate::teams::team_from_alert("dragent-team:"), None);
        assert_eq!(
            crate::teams::team_from_alert("dragent-automation-run:x"),
            None
        );
    }

    #[test]
    fn the_timeline_tells_what_happened_in_words() {
        let theme = Theme::dark();
        let team = team();
        let stops: Vec<(String, String)> = team
            .events
            .iter()
            .filter_map(|event| stop_for(&theme, &team, event))
            .map(|stop| (stop.who, stop.what))
            .collect();
        assert_eq!(
            stops,
            [
                ("The lead".to_string(), "started planning".to_string()),
                ("The lead".into(), "planned t1 t1".into()),
                ("A worker".into(), "finished t1 t1".into()),
                ("Review t2".into(), "sent t1 t1 back for changes".into()),
                ("The lead".into(), "needs you".into()),
            ]
        );
        assert!(
            shows(ListFilter::Active, TeamStatus::Planning)
                && !shows(ListFilter::Active, TeamStatus::Done)
        );
        assert!(
            shows(ListFilter::Finished, TeamStatus::Stopped)
                && shows(ListFilter::All, TeamStatus::Running)
        );
    }
}
