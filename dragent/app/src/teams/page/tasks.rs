/// How a task shows: its mark, colour and a word or two.
use super::*;

pub(crate) fn task_style(
    theme: &Theme,
    team: &Team,
    task: &Task,
    worker: Option<WorkerState>,
) -> (AppIcon, ColorU, String) {
    let ready = team.ready_tasks().iter().any(|ready| ready.id == task.id);
    let verdict = task.result.as_ref().and_then(|result| result.verdict);
    match task.status {
        TaskStatus::Pending if verdict == Some(Verdict::Changes) => (
            AppIcon::Clock,
            theme.ui_yellow(),
            if task.qa {
                crate::i18n::translate("teams.task.found-problems-retest", "found problems; tests again after the fix").into()
            } else {
                crate::i18n::translate("teams.task.asked-changes-recheck", "asked for changes; looks again after the fix").into()
            },
        ),
        TaskStatus::Pending if ready => (AppIcon::Play, theme.accent, crate::i18n::translate("teams.task.ready", "ready to start").into()),
        TaskStatus::Pending => (
            AppIcon::Clock,
            theme.disabled_text(),
            crate::i18n::translate_fmt("teams.task.waits-for", "waits for {deps}", &[("deps", &team.waiting_on(task).join(", "))]),
        ),
        TaskStatus::Starting => (AppIcon::Activity, theme.accent, crate::i18n::translate("teams.task.starting", "starting")),
        TaskStatus::Running => match worker {
            Some(WorkerState::NeedsApproval) => (
                AppIcon::TriangleAlert,
                theme.ui_yellow(),
                crate::i18n::translate("teams.task.waiting-approval", "waiting for your approval"),
            ),
            Some(WorkerState::AsksLead) => (
                AppIcon::Activity,
                theme.ui_green(),
                crate::i18n::translate("teams.task.asks-lead", "asking the lead"),
            ),
            Some(WorkerState::Idle) => (AppIcon::Activity, theme.sub_text(), crate::i18n::translate("teams.task.idle", "idle")),
            Some(WorkerState::Working) => (AppIcon::Activity, theme.ui_green(), crate::i18n::translate("teams.task.working", "working")),
            // Its agent hasn't said what it's doing.
            _ => (AppIcon::Activity, theme.sub_text(), crate::i18n::translate("teams.task.running", "running")),
        },
        TaskStatus::Blocked => (AppIcon::TriangleAlert, theme.ui_yellow(), crate::i18n::translate("teams.task.blocked", "blocked").into()),
        TaskStatus::Done if verdict == Some(Verdict::Approve) => (
            AppIcon::CircleCheck,
            theme.ui_green(),
            if task.qa { crate::i18n::translate("teams.task.passed-qa", "passed QA") } else { crate::i18n::translate("teams.task.approved", "approved") }.into(),
        ),
        TaskStatus::Done if verdict == Some(Verdict::Changes) => (
            AppIcon::CircleX,
            theme.ui_yellow(),
            if task.qa {
                crate::i18n::translate("teams.task.found-problems", "found problems")
            } else {
                crate::i18n::translate("teams.task.asked-changes", "asked for changes")
            }
            .into(),
        ),
        // Finished work: how far it got towards the person's checkout.
        TaskStatus::Done => match task.stage(team) {
            "integrated" => (
                AppIcon::GitBranch,
                theme.ansi_blue(),
                crate::i18n::translate("teams.task.in-checkout", "in your checkout").into(),
            ),
            "qa_passed" => (AppIcon::CircleCheck, theme.ui_green(), crate::i18n::translate("teams.task.passed-qa", "passed QA")),
            "review_approved" => (AppIcon::CircleCheck, theme.ui_green(), crate::i18n::translate("teams.task.approved", "approved")),
            _ => (AppIcon::CircleCheck, theme.ui_green(), crate::i18n::translate("teams.task.done", "done")),
        },
        TaskStatus::Failed => (AppIcon::CircleX, theme.ui_red(), crate::i18n::translate("teams.task.failed", "failed")),
        // Not an error: the work is kept and waits for someone to choose.
        TaskStatus::NeedsDecision => (
            AppIcon::MessageSquare,
            theme.ui_yellow(),
            crate::i18n::translate("teams.task.needs-decision", "needs decision").into(),
        ),
        TaskStatus::Cancelled => (AppIcon::XClose, theme.disabled_text(), crate::i18n::translate("teams.task.cancelled", "cancelled")),
    }
}

pub(super) fn plan(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let ui = view.ui_font;
    let done = team
        .tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Done)
        .count();
    let mut head = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(semibold(ui, crate::i18n::translate("teams.plan.title", &crate::i18n::translate("workspace.view_render.kind-plan", &crate::i18n::translate("teams.plan.title", "Plan"))), 13.5, theme.main_text()));
    if !team.tasks.is_empty() {
        head = head.with_child(label(
            ui,
            &crate::i18n::translate_fmt("teams.plan.progress", "{done} of {total} done", &[("done", &done.to_string()), ("total", &team.tasks.len().to_string())]),
            12.0,
            theme.sub_text(),
        ));
    }
    let head = Container::new(head.finish())
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(11.0)
        .with_padding_bottom(11.0)
        .finish();
    let mut card = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(head);
    if team.tasks.is_empty() {
        // Planning: the same loader as the Board's Up next column.
        let inner: Box<dyn Element> = if !needs_lead(view, team)
            && team.status == TeamStatus::Planning
        {
            super::super::board::planning_card(view, theme, team)
        } else {
            let empty = if needs_lead(view, team) {
                crate::i18n::translate("teams.plan.no-plan", "No plan yet.")
            } else {
                crate::i18n::translate("teams.plan.no-tasks", "No tasks yet: the lead is still planning, and shows you the plan in its tab before any worker starts.")
            };
            label(ui, &empty, 12.5, theme.sub_text())
        };
        card = card.with_child(rule(theme, false)).with_child(
            Container::new(inner)
                .with_padding_left(14.0)
                .with_padding_right(14.0)
                .with_padding_top(12.0)
                .with_padding_bottom(14.0)
                .finish(),
        );
    }
    for task in &team.tasks {
        card = card
            .with_child(rule(theme, false))
            .with_child(task_row(view, theme, team, task));
    }
    Container::new(card.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
        .finish()
}

/// How the whole run went: the first thing to read on its page.
pub(super) fn summary_card(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
) -> Option<Box<dyn Element>> {
    if team.tasks.is_empty() && team.outcome.is_none() {
        return None;
    }
    let ui = view.ui_font;
    let finished = matches!(team.status, TeamStatus::Done | TeamStatus::Stopped);
    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(10.0)
        .with_child(semibold(ui, crate::i18n::translate("teams.summary.title", "Summary"), 13.5, theme.main_text()))
        .with_child(medium(ui, summary::standing(team), 13.0, theme.main_text()));
    if let Some(outcome) = team.outcome.as_deref() {
        body = body.with_child(prose(view, theme, outcome.trim(), 13.0));
    } else if let Some((preview, more)) = view
        .replies
        .lead
        .as_deref()
        .filter(|_| finished)
        .and_then(summary::lead_preview)
    {
        let open = view.expanded.contains(LEAD_DETAILS);
        let message = view.replies.lead.as_deref().unwrap_or_default().trim();
        body = body
            .with_child(label(
                ui,
                &crate::i18n::translate("teams.summary.lead-last-message", "The lead's last message"),
                11.5,
                theme.disabled_text(),
            ))
            .with_child(if open {
                prose(view, theme, message, 13.0)
            } else {
                label(ui, &preview, 13.0, theme.sub_text())
            });
        if more {
            body = body.with_child(left(details_button(
                view,
                theme,
                LEAD_DETAILS,
                open,
                &crate::i18n::translate("teams.details.full-message", "full message"),
            )));
        }
    }
    let (files, checks) = summary::totals(team);
    let mut counts = Vec::new();
    if files > 0 {
        if files == 1 {
            counts.push(crate::i18n::translate("teams.summary.files-one", "1 file changed"));
        } else {
            counts.push(crate::i18n::translate_fmt("teams.summary.files-other", "{count} files changed", &[("count", &files.to_string())]));
        }
    }
    if checks > 0 {
        if checks == 1 {
            counts.push(crate::i18n::translate("teams.summary.checks-one", "1 check run"));
        } else {
            counts.push(crate::i18n::translate_fmt("teams.summary.checks-other", "{count} checks run", &[("count", &checks.to_string())]));
        }
    }
    if !counts.is_empty() {
        body = body.with_child(label(ui, &counts.join(" · "), 12.0, theme.disabled_text()));
    }
    let open_tasks: Vec<&Task> = team
        .tasks
        .iter()
        .filter(|task| task.status != TaskStatus::Done)
        .collect();
    if finished && !open_tasks.is_empty() {
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0)
            .with_child(medium(ui, crate::i18n::translate("teams.summary.not-finished", "Not finished"), 12.0, theme.main_text()));
        for task in open_tasks {
            list = list.with_child(label(
                ui,
                &format!("{}: {}", task.title, summary::why_unfinished(task)),
                12.0,
                theme.sub_text(),
            ));
        }
        body = body.with_child(list.finish());
    }
    Some(
        Container::new(body.finish())
            .with_background_color(theme.surface_1())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
            .with_uniform_padding(14.0)
            .finish(),
    )
}

/// Keeps a button its own size at the start of a column.
pub(super) fn left(child: Box<dyn Element>) -> Box<dyn Element> {
    Flex::row().with_child(child).finish()
}

pub(super) fn details_button(
    view: &TeamsView,
    theme: &Theme,
    key: &str,
    open: bool,
    what: &str,
) -> Box<dyn Element> {
    button(
        theme,
        view.ui_font,
        view.view_id,
        view.mouse(&format!("details-{key}")),
        Some(if open {
            AppIcon::ChevronUp
        } else {
            AppIcon::ChevronDown
        }),
        &crate::i18n::translate_fmt("teams.details.toggle", "{action} {what}", &[("action", &if open { crate::i18n::translate("teams.details.hide", "Hide") } else { crate::i18n::translate("teams.details.show", "Show") }), ("what", what)]),
        ButtonKind::Ghost,
        Some(TeamsAction::ToggleDetails(key.to_string())),
    )
}

/// One labelled part of a task's details.
pub(super) fn detail_section(
    view: &TeamsView,
    theme: &Theme,
    title: &str,
    body: Box<dyn Element>,
) -> Box<dyn Element> {
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(3.0)
        .with_child(label(view.ui_font, title, 11.5, theme.disabled_text()))
        .with_child(body)
        .finish()
}

/// Everything behind "Show details": the raw report, and what it's based on.
pub(super) fn task_details(view: &TeamsView, theme: &Theme, task: &Task) -> Box<dyn Element> {
    let ui = view.ui_font;
    let text = |value: &str| prose(view, theme, value.trim(), 12.5);
    let list = |items: &[String], font| {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.0);
        for item in items.iter().take(DETAIL_LIST_LIMIT) {
            column = column.with_child(label(font, item, 11.5, theme.sub_text()));
        }
        if items.len() > DETAIL_LIST_LIMIT {
            column = column.with_child(label(
                ui,
                &crate::i18n::translate_fmt("teams.details.and-more", "and {count} more", &[("count", &(items.len() - DETAIL_LIST_LIMIT).to_string())]),
                11.5,
                theme.disabled_text(),
            ));
        }
        column.finish()
    };
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(11.0);
    if let Some(result) = &task.result {
        let reported = result.summary.trim();
        if summary::headline(reported, task.branch.as_deref()) != reported {
            column = column.with_child(detail_section(
                view,
                theme,
                &crate::i18n::translate("teams.details.reported", "What the agent reported"),
                text(reported),
            ));
        }
        if let Some(notes) = result
            .details
            .as_deref()
            .filter(|notes| !notes.trim().is_empty())
        {
            column = column.with_child(detail_section(view, theme, &crate::i18n::translate("teams.details.notes", "Technical notes"), text(notes)));
        }
        if !result.checks.is_empty() {
            column = column.with_child(detail_section(
                view,
                theme,
                &crate::i18n::translate("reviews.tabs.checks", &crate::i18n::translate("teams.details.checks", "Checks")),
                list(&result.checks, ui),
            ));
        }
        if !result.files.is_empty() {
            column = column.with_child(detail_section(
                view,
                theme,
                &crate::i18n::translate_fmt("teams.details.files-changed", "Files changed ({count})", &[("count", &result.files.len().to_string())]),
                list(&result.files, view.mono_font),
            ));
        }
    }
    if let Some(reply) = view.replies.tasks.get(&task.id) {
        column = column.with_child(detail_section(
            view,
            theme,
            &crate::i18n::translate("teams.details.agent-message", "The agent's last message"),
            text(reply),
        ));
    }
    if !task.prompt.trim().is_empty() {
        column = column.with_child(detail_section(
            view,
            theme,
            &crate::i18n::translate("teams.details.asked", "What it was asked to do"),
            text(&task.prompt),
        ));
    }
    if let Some(branch) = &task.branch {
        column = column.with_child(detail_section(
            view,
            theme,
            &crate::i18n::translate("teams.details.branch", "Branch"),
            one_line(view.mono_font, branch, 11.5, theme.sub_text()),
        ));
    }
    Container::new(column.finish())
        .with_background_color(theme.surface_2())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_uniform_padding(12.0)
        .with_margin_top(6.0)
        .finish()
}

pub(super) fn task_row(
    view: &TeamsView,
    theme: &Theme,
    team: &Team,
    task: &Task,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let worker = view.workers.get(&task.id).copied();
    let (icon, color, state) = task_style(theme, team, task, worker);
    // A worker put to sleep is not failed or stuck: it wakes on request.
    let asleep_pane = task
        .worker
        .as_ref()
        .and_then(|worker| worker.pane.clone())
        .filter(|_| view.asleep_workers.contains(&task.id));
    let (state, color) = if asleep_pane.is_some() {
        (crate::i18n::translate("teams.task.asleep", "asleep, wakes on request"), theme.sub_text())
    } else {
        (state, color)
    };
    let mut meta: Vec<String> = vec![task.id.clone()];
    let model = task.attempt_model.as_deref().or(task.model.as_deref());
    match (&task.agent, model) {
        (Some(agent), Some(model)) => meta.push(crate::i18n::translate_fmt("teams.meta.agent-model", "{agent} · {model}", &[("agent", &agent_label(agent)), ("model", model)])),
        (Some(agent), None) => meta.push(agent_label(agent)),
        _ => meta.push(crate::i18n::translate("teams.meta.no-agent", "no agent yet").into()),
    }
    if let Some(target) = task.review_of.as_ref().filter(|_| task.qa) {
        meta.push(crate::i18n::translate_fmt("teams.meta.qa-target", "QA: tests {target} as a whole", &[("target", &format!("{target}"))]));
    } else if task.tests_integrated() {
        meta.push(crate::i18n::translate("teams.meta.qa-integrated", "QA: tests the integrated work").into());
    } else if let Some(target) = &task.review_of {
        meta.push(crate::i18n::translate_fmt("teams.meta.reviews", "reviews {target}", &[("target", &format!("{target}"))]));
    } else if !task.depends_on.is_empty() {
        meta.push(crate::i18n::translate_fmt("teams.meta.after", "after {deps}", &[("deps", &task.depends_on.join(", "))])) ;
    }
    if task.attempts > 1 {
        meta.push(crate::i18n::translate_fmt("teams.meta.attempt", "attempt {n}", &[("n", &task.attempts.to_string())]));
    }
    if let Some(duration) = summary::duration(task) {
        meta.push(duration);
    }
    let outside = task.outside_area();
    if !outside.is_empty() {
        meta.push(crate::i18n::translate_fmt("teams.meta.outside", "changed outside its area: {areas}", &[("areas", &outside.join(", "))])) ;
    }
    let mut end = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0)
        .with_child(
            Container::new(one_line(ui, &state, 11.5, color))
                .with_padding_right(4.0)
                .finish(),
        );
    if task
        .worker
        .as_ref()
        .and_then(|worker| worker.pane.as_ref())
        .is_some()
    {
        end = end.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("open-{}", task.id)),
            Some(AppIcon::Terminal),
            "",
            ButtonKind::Ghost,
            Some(TeamsAction::OpenWorker(task.id.clone())),
        ));
    }
    if let Some(pane) = asleep_pane {
        end = end.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("wake-{}", task.id)),
            None,
            &crate::i18n::translate("teams.task.wake", "Wake"),
            ButtonKind::Secondary,
            Some(TeamsAction::Wake(pane)),
        ));
    }
    if !task.status.is_finished()
        && matches!(team.status, TeamStatus::Planning | TeamStatus::Running)
    {
        end = end.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("cancel-{}", task.id)),
            Some(AppIcon::XClose),
            "",
            ButtonKind::Ghost,
            Some(TeamsAction::CancelTask(task.id.clone())),
        ));
    }
    // What this task is, or what came of it, in a line a person can read.
    let line = match (&task.reason, &task.result) {
        (Some(reason), _)
            if !task.status.is_finished()
                || matches!(task.status, TaskStatus::Failed | TaskStatus::NeedsDecision) =>
        {
            summary::plain(reason)
        }
        (_, Some(result)) => summary::headline(&result.summary, task.branch.as_deref()),
        _ => summary::brief(&task.prompt),
    };
    let reported = task.result.is_some();
    let title = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(11.0)
        .with_child(render_icon(icon, color, 15.0))
        .with_child(Expanded::new(1.0, medium(ui, &task.title, 13.5, theme.main_text())).finish())
        .with_child(end.finish())
        .finish();
    let mut text = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0);
    if !line.is_empty() {
        text = text.with_child(label(
            ui,
            &line,
            12.5,
            if reported {
                theme.main_text()
            } else {
                theme.sub_text()
            },
        ));
    }
    let mut footer = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(5.0);
    if let Some(agent) = task.agent.as_deref() {
        footer = footer.with_child(agent_icon(theme, agent, 12.0));
    }
    footer = footer.with_child(
        Expanded::new(
            1.0,
            one_line(ui, &meta.join(" · "), 11.0, theme.disabled_text()),
        )
        .finish(),
    );
    // Who does it, and on which model, can change until it is finished; what
    // failed is tried again by who is picked.
    if (!task.status.is_finished() || task.status == dragent_host::team::TaskStatus::Failed)
        && task
            .agent
            .as_deref()
            .and_then(crate::automations::executor::prompt_agent)
            .is_some()
    {
        let agent = task.agent.as_deref().unwrap_or_default();
        let default_model = crate::teams::usual_model::name_of(agent)
            .unwrap_or_else(|| crate::i18n::translate("teams.header.agent-default", "Agent default"));
        let model_name = if task.model_locked {
            task.user_model.as_deref().unwrap_or(&default_model)
        } else {
            task.model.as_deref().unwrap_or(&default_model)
        };
        let model_suffix = if task.model_locked {
            crate::i18n::translate("teams.task.your-choice", " · Your choice")
        } else {
            String::new()
        };
        let model_button = button(
            theme,
            ui,
            view.view_id,
            view.mouse(&format!("model-{}", task.id)),
            Some(AppIcon::ChevronDown),
            &crate::i18n::translate_fmt(
                "teams.task.model",
                "Model: {model}{suffix}",
                &[("model", model_name), ("suffix", &model_suffix)],
            ),
            ButtonKind::Ghost,
            Some(TeamsAction::ChooseTaskModel(task.id.clone())),
        );
        footer = footer.with_child(if view.model_task.as_deref() == Some(task.id.as_str()) {
            SavePosition::new(model_button, "team_task_model").finish()
        } else {
            model_button
        });
    }
    let open = view.expanded.contains(&task.id);
    let has_details = task.result.is_some() || !task.prompt.trim().is_empty();
    if has_details {
        footer = footer.with_child(details_button(view, theme, &task.id, open, &crate::i18n::translate("teams.details.details", "details")));
    }
    text = text.with_child(footer.finish());
    if open && has_details {
        text = text.with_child(task_details(view, theme, task));
    }
    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0)
            .with_child(title)
            // Under the title, past the status icon.
            .with_child(
                Container::new(text.finish())
                    .with_padding_left(26.0)
                    .finish(),
            )
            .finish(),
    )
    .with_padding_left(14.0)
    .with_padding_right(10.0)
    .with_padding_top(12.0)
    .with_padding_bottom(10.0)
    .finish()
}

// ── Facts ────────────────────────────────────────────────────────────────────

/// The facts about it: a column beside the plan, or rows under the header
/// when the page is narrow.
pub(super) fn facts(view: &TeamsView, theme: &Theme, team: &Team, rows: bool) -> Box<dyn Element> {
    let ui = view.ui_font;
    let at_work = matches!(team.status, TeamStatus::Planning | TeamStatus::Running);
    let mut entries: Vec<(&str, Box<dyn Element>)> = Vec::new();
    if let Some(lead) = team.lead.as_ref().and_then(|lead| lead.agent.as_deref()) {
        let (state, color) = if view.lead.asleep.is_some() {
            (crate::i18n::intern_label(crate::i18n::translate("teams.facts.asleep", "asleep, wakes on request")), theme.sub_text())
        } else {
            lead_word(theme, view.lead.state)
        };
        entries.push((
            crate::i18n::intern_label(crate::i18n::translate("teams.facts.lead", crate::i18n::intern_label(crate::i18n::translate("workspace.panel_coordination.lead", &crate::i18n::translate("teams.facts.lead", "Lead"))))),
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(agent_icon(theme, lead, 14.0))
                .with_child(medium(ui, agent_label(lead), 12.0, theme.main_text()))
                .with_child(dot(color, 6.0))
                .with_child(label(ui, state, 11.5, color))
                .finish(),
        ));
    }
    let mut agents = Flex::row().with_spacing(5.0);
    if team.roster.is_empty() {
        agents = agents.with_child(label(ui, &crate::i18n::translate("teams.facts.any-agent", "Any installed agent"), 12.0, theme.main_text()));
    }
    for entry in &team.roster {
        agents = agents.with_child(
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(5.0)
                    .with_child(agent_icon(theme, &entry.agent, 12.0))
                    .with_child(label(
                        ui,
                        &agent_label(&entry.agent),
                        11.5,
                        theme.main_text(),
                    ))
                    .finish(),
            )
            .with_background_color(theme.surface_2())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(7.0)
            .with_padding_right(7.0)
            .with_padding_top(2.0)
            .with_padding_bottom(2.0)
            .finish(),
        );
    }
    entries.push((crate::i18n::intern_label(crate::i18n::translate("teams.facts.agents", crate::i18n::intern_label(crate::i18n::translate("workspace.status_updates.agents-title", &crate::i18n::translate("teams.facts.agents", "Agents"))))), agents.finish()));
    entries.push((
        crate::i18n::intern_label(crate::i18n::translate("teams.facts.models", "Models")),
        label(
            ui,
            match team.cost {
                Cost::Cheapest => crate::i18n::intern_label(crate::i18n::translate("teams.facts.cost-cheapest", "Cheapest that can do it")),
                Cost::Balanced => crate::i18n::intern_label(crate::i18n::translate("teams.facts.cost-balanced", "Balanced")),
                Cost::Best => crate::i18n::intern_label(crate::i18n::translate("teams.facts.cost-best", "Strongest")),
            },
            12.0,
            theme.main_text(),
        ),
    ));
    let limit = team.max_parallel_per_agent;
    let mut at_once = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0);
    if at_work {
        at_once = at_once.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("fewer"),
            None,
            "−",
            ButtonKind::Secondary,
            (limit > 1).then_some(TeamsAction::SetParallel(limit - 1)),
        ));
    }
    at_once = at_once.with_child(label(
        ui,
        &crate::i18n::translate_fmt("teams.facts.per-agent", "{limit} per agent", &[("limit", &format!("{limit}"))]),
        12.0,
        theme.main_text(),
    ));
    if at_work {
        at_once = at_once.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("more"),
            None,
            "+",
            ButtonKind::Secondary,
            (limit < 10).then_some(TeamsAction::SetParallel(limit + 1)),
        ));
    }
    entries.push((crate::i18n::intern_label(crate::i18n::translate("teams.facts.at-once", "At once")), at_once.finish()));
    // Once the plan is going, a task starts when what it waited for is
    // done, unless the person wants the lead to start each one.
    let mut next = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(label(
            ui,
            if team.auto_start {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.auto-on", "Start on their own"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.auto-off", "Wait for the lead"))
            },
            12.0,
            theme.main_text(),
        ));
    if at_work {
        next = next.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("auto-start"),
            None,
            if team.auto_start {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.turn-off", "Turn off"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.turn-on", "Turn on"))
            },
            ButtonKind::Ghost,
            Some(TeamsAction::SetAutoStart(!team.auto_start)),
        ));
    }
    entries.push((crate::i18n::intern_label(crate::i18n::translate("teams.facts.next-tasks", "Next tasks")), next.finish()));
    // Who answers workers' permission prompts: the lead (case by case, on
    // the record) or only the person.
    let mut prompts = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(label(
            ui,
            if team.lead_answers_prompts {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.lead-answers", "The lead answers"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.you-answer", "You answer"))
            },
            12.0,
            theme.main_text(),
        ));
    if at_work {
        prompts = prompts.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("lead-answers"),
            None,
            if team.lead_answers_prompts {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.turn-off", "Turn off"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("teams.facts.turn-on", "Turn on"))
            },
            ButtonKind::Ghost,
            Some(TeamsAction::SetLeadAnswers(!team.lead_answers_prompts)),
        ));
    }
    entries.push((crate::i18n::intern_label(crate::i18n::translate("teams.facts.permission-prompts", "Permission prompts")), prompts.finish()));
    if !team.tasks.is_empty() {
        entries.push((
            crate::i18n::intern_label(crate::i18n::translate("teams.facts.progress", "Progress")),
            ConstrainedBox::new(progress_bar(theme, team))
                .with_max_width(RAIL_WIDTH)
                .finish(),
        ));
    }
    entries.push((
        crate::i18n::intern_label(crate::i18n::translate("teams.facts.machine", "Machine")),
        one_line(
            ui,
            &crate::remote_fs::machine_name(std::path::Path::new(&team.project_root))
                .unwrap_or_else(|| crate::i18n::translate("teams.facts.this-computer", "This computer").into()),
            11.5,
            theme.main_text(),
        ),
    ));
    entries.push((
        crate::i18n::intern_label(crate::i18n::translate("reviews.dialog.project", &crate::i18n::translate("teams.facts.project", "Project"))),
        one_line(
            ui,
            &crate::terminal::render::block_list_header::display_cwd(std::path::Path::new(
                &team.project_root,
            )),
            11.5,
            theme.main_text(),
        ),
    ));

    if rows {
        let mut column = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(4.0);
        for (name, value) in entries {
            column = column.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(12.0)
                    .with_child(
                        ConstrainedBox::new(label(ui, name, 12.0, theme.sub_text()))
                            .with_width(84.0)
                            .finish(),
                    )
                    .with_child(Expanded::new(1.0, value).finish())
                    .finish(),
            );
        }
        return column.finish();
    }
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(18.0);
    for (name, value) in entries {
        column = column.with_child(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_spacing(7.0)
                .with_child(label(ui, name, 11.5, theme.sub_text()))
                .with_child(value)
                .finish(),
        );
    }
    column.finish()
}

/// One segment per task, in its state's colour.
pub(super) fn progress_bar(theme: &Theme, team: &Team) -> Box<dyn Element> {
    let mut bar = Flex::row().with_spacing(3.0);
    for task in &team.tasks {
        let (_, color, _) = task_style(theme, team, task, None);
        let color = match task.status {
            TaskStatus::Pending => theme.surface_3(),
            _ => color,
        };
        bar = bar.with_child(
            Expanded::new(
                1.0,
                ConstrainedBox::new(
                    Container::new(Empty::new().finish())
                        .with_background_color(color)
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                        .finish(),
                )
                .with_height(5.0)
                .finish(),
            )
            .finish(),
        );
    }
    bar.finish()
}

// ── Activity ─────────────────────────────────────────────────────────────────

/// "Board · 2 need you" when something waits on the person: the same
/// tasks as the board's Needs you column.
pub(super) fn board_label(view: &TeamsView, team: &Team) -> String {
    let waiting = team
        .tasks
        .iter()
        .filter(|task| {
            super::super::board::column_of(task, view.workers.get(&task.id).copied())
                == Some(super::super::board::Column::NeedsYou)
        })
        .count();
    match waiting {
        0 => crate::i18n::translate("teams.tabs.board", "Board"),
        1 => crate::i18n::translate("teams.tabs.board-needs-one", "Board · 1 needs you").into(),
        n => crate::i18n::translate_fmt("teams.tabs.board-needs-other", "Board · {count} need you", &[("count", &n.to_string())]),
    }
}

/// The Board tab: the header, then the columns filling the rest of the
/// page (each scrolls on its own, the board sideways), the message box to
/// the lead below when it has asked something.
pub(super) fn board_pane(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let at_work = matches!(team.status, TeamStatus::Planning | TeamStatus::Running);
    let mut top = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(16.0)
        .with_child(header(view, theme, team));
    for notice in notices(view, theme, team) {
        top = top.with_child(notice);
    }
    // What waits on the person comes first, answerable with a click.
    if at_work {
        for card in approval_cards(view, theme, team) {
            top = top.with_child(card);
        }
        // The lead's messages are on the Overview (its tab shows a badge).
    }
    let page = Flex::column()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(top_bar(view, theme, team))
        .with_child(rule(theme, false))
        .with_child(
            Container::new(top.finish())
                .with_padding_left(28.0)
                .with_padding_right(28.0)
                .with_padding_top(22.0)
                .with_padding_bottom(18.0)
                .finish(),
        )
        .with_child(Expanded::new(1.0, super::super::board::board(view, theme, team)).finish());
    page.finish()
}
