use super::*;

pub(super) fn detail_pane(view: &TeamsView, theme: &Theme) -> Box<dyn Element> {
    let Some(team) = &view.team else {
        return centered(view, &crate::i18n::translate("teams.detail.choose-one", "Choose one on the left."), theme.sub_text());
    };
    if view.tab == DetailTab::Board {
        return board_pane(view, theme, team);
    }
    let wide = view.width.get() - list_width(view) >= WIDE_DETAIL;
    let at_work = matches!(team.status, TeamStatus::Planning | TeamStatus::Running);
    let reply = open_question(view, team).is_some();
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(20.0)
        .with_child(header(view, theme, team));
    for notice in notices(view, theme, team) {
        column = column.with_child(notice);
    }
    if !wide && view.tab == DetailTab::Overview {
        column = column.with_child(facts(view, theme, team, true));
    }
    column = column.with_child(match view.tab {
        DetailTab::Overview => overview(view, theme, team),
        DetailTab::Activity => activity(view, theme, team),
        DetailTab::Board => super::super::board::board(view, theme, team),
    });
    let body = Container::new(column.finish())
        .with_padding_left(28.0)
        .with_padding_right(28.0)
        .with_padding_top(24.0)
        .with_padding_bottom(28.0)
        .finish();
    let main = scroll(theme, &view.detail_scroll, body);
    let content = if wide {
        // The details scroll independently above a fixed message composer.
        let fact_body = Container::new(facts(view, theme, team, false))
            .with_uniform_padding(20.0)
            .finish();
        let mut rail = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1.0, scroll(theme, &view.rail_scroll, fact_body)).finish());
        if at_work {
            rail = rail.with_child(rule(theme, false)).with_child(
                Container::new(composer(view, theme, team, reply, 104.0))
                    .with_uniform_padding(20.0)
                    .with_background_color(theme.surface_1())
                    .finish(),
            );
        }
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1.0, main).finish())
            .with_child(rule(theme, true))
            .with_child(
                ConstrainedBox::new(rail.finish())
                    .with_width(RAIL_WIDTH)
                    .finish(),
            )
            .finish()
    } else {
        // Keep messaging reachable in narrow windows without squeezing the plan.
        let mut content = Flex::column()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(Expanded::new(1.0, main).finish());
        if at_work {
            content = content.with_child(rule(theme, false)).with_child(
                Container::new(composer(view, theme, team, reply, 72.0))
                    .with_padding_left(20.0)
                    .with_padding_right(20.0)
                    .with_padding_top(14.0)
                    .with_padding_bottom(14.0)
                    .with_background_color(theme.surface_1())
                    .finish(),
            );
        }
        content.finish()
    };
    Flex::column()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(top_bar(view, theme, team))
        .with_child(rule(theme, false))
        .with_child(Expanded::new(1.0, content).finish())
        .finish()
}

/// Tabs on the left, the actions on the right.
pub(super) fn top_bar(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let ui = view.ui_font;
    let messages = team.messages.len();
    let activity = if messages > 0 {
        crate::i18n::translate_fmt("teams.tabs.activity-count", "Activity · {count}", &[("count", &messages.to_string())])
    } else {
        crate::i18n::translate("reviews.tabs.activity", &crate::i18n::translate("teams.tabs.activity", "Activity")).into()
    };
    let tabs = Flex::row()
        .with_spacing(2.0)
        .with_child(tab_button(
            view,
            theme,
            DetailTab::Overview,
            crate::i18n::translate("reviews.tabs.overview", &crate::i18n::translate("teams.tabs.overview", "Overview")).into(),
            lead_messages(view, team),
        ))
        .with_child(tab_button(
            view,
            theme,
            DetailTab::Board,
            board_label(view, team),
            0,
        ))
        .with_child(tab_button(view, theme, DetailTab::Activity, activity, 0));
    let mut actions = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    if team
        .lead
        .as_ref()
        .and_then(|lead| lead.pane.as_ref())
        .is_some()
    {
        actions = actions.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("open-lead"),
            Some(AppIcon::Terminal),
            &crate::i18n::translate("teams.actions.open-lead", "Open lead"),
            ButtonKind::Secondary,
            Some(TeamsAction::OpenLead),
        ));
    }
    if let Some(pane) = view.lead.asleep.clone() {
        actions = actions.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("wake-lead"),
            None,
            &crate::i18n::translate("teams.actions.wake-lead", "Wake lead"),
            ButtonKind::Secondary,
            Some(TeamsAction::Wake(pane)),
        ));
    }
    if matches!(team.status, TeamStatus::Planning | TeamStatus::Running) {
        actions = actions.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("stop-team"),
            None,
            &crate::i18n::translate("teams.actions.stop", "Stop"),
            ButtonKind::Danger,
            Some(TeamsAction::AskStop),
        ));
    } else {
        if view.cleanup.is_some() {
            actions = actions.with_child(button(
                theme,
                ui,
                view.view_id,
                view.mouse("clean-up"),
                None,
                &crate::i18n::translate("teams.actions.clean-up", "Clean up"),
                ButtonKind::Secondary,
                Some(TeamsAction::AskCleanUp),
            ));
        }
        actions = actions.with_child(button(
            theme,
            ui,
            view.view_id,
            view.mouse("forget"),
            Some(AppIcon::Trash),
            &crate::i18n::translate("teams.delete.confirm", &crate::i18n::translate("teams.actions.delete", &crate::i18n::translate("teams.delete.confirm", &crate::i18n::translate("teams.actions.delete", "Delete coordination")))),
            ButtonKind::Ghost,
            Some(TeamsAction::AskDelete),
        ));
    }
    Container::new(
        Flex::row()
            .with_main_axis_size(MainAxisSize::Max)
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_child(tabs.finish())
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(actions.finish())
            .finish(),
    )
    .with_padding_left(24.0)
    .with_padding_right(18.0)
    .with_padding_top(12.0)
    .with_padding_bottom(12.0)
    .finish()
}

/// What the lead says to the person and they haven't answered or closed:
/// its question, and its waiting card. The Overview shows them.
pub(super) fn lead_messages(view: &TeamsView, team: &Team) -> usize {
    let question = view
        .answering()
        .filter(|message| unanswered(team, message))
        .is_some();
    usize::from(question) + usize::from(lead_waiting(view, team).is_some())
}

/// A tab; `badge` above zero shows that many things waiting there.
pub(super) fn tab_button(
    view: &TeamsView,
    theme: &Theme,
    tab: DetailTab,
    text: String,
    badge: usize,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let on = view.tab == tab;
    let view_id = view.view_id;
    let badge_color = crate::workspace::worktree_status::needs_input_color(&theme);
    Hoverable::new(view.mouse(&format!("tab-{tab:?}")), move |state| {
        let label = medium(
            ui,
            &text,
            12.5,
            if on || state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
        );
        let label = if badge == 0 {
            label
        } else {
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(label)
                .with_child(
                    Container::new(medium(
                        ui,
                        &badge.to_string(),
                        10.5,
                        theme.text_on(badge_color),
                    ))
                    .with_background_color(badge_color)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                    .with_padding_left(6.0)
                    .with_padding_right(6.0)
                    .with_padding_top(1.0)
                    .with_padding_bottom(1.0)
                    .finish(),
                )
                .finish()
        };
        Container::new(label)
            .with_background_color(if on {
                theme.surface_2()
            } else if state.is_hovered() {
                theme.surface_1()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
            .with_padding_left(11.0)
            .with_padding_right(11.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ectx, _, _| ectx.dispatch_typed_action_for(view_id, TeamsAction::Tab(tab)))
    .finish()
}

/// The state pill beside the project, the title large, then who leads.
pub(super) fn header(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let ui = view.ui_font;
    let (icon, color, word) = if needs_lead(view, team) {
        (AppIcon::TriangleAlert, theme.ui_yellow(), crate::i18n::translate("teams.header.needs-lead", "Needs a lead"))
    } else {
        let (icon, color, word) = team_style(theme, team.status);
        (icon, color, word.to_string())
    };
    let top = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(pill(
            ui,
            if needs_lead(view, team) {
                render_icon(icon, color, 12.0)
            } else {
                state_mark(icon, color, team.status, 12.0)
            },
            &word,
            color,
        ))
        .with_child(label(
            ui,
            &project_name(&team.project_root),
            12.0,
            theme.sub_text(),
        ))
        .finish();
    let mut meta = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(7.0);
    if let Some(lead) = team.lead.as_ref().and_then(|lead| lead.agent.as_deref()) {
        meta = meta
            .with_child(agent_icon(theme, lead, 13.0))
            .with_child(medium(
                ui,
                crate::i18n::translate_fmt(
                    "teams.header.led-by",
                    "Led by {agent} · {model}",
                    &[("agent", &agent_label(lead)), ("model", team.lead_model.as_deref().unwrap_or(&crate::i18n::translate("teams.header.agent-default", "Agent default")))],
                ),
                12.0,
                theme.main_text(),
            ))
            .with_child(separator(view, theme));
    }
    meta = meta
        .with_child(label(
            ui,
            &crate::i18n::translate_fmt("teams.header.started", "started {ago}", &[("ago", &ago(team.created_at_ms))]),
            12.0,
            theme.sub_text(),
        ))
        .with_child(separator(view, theme))
        .with_child(label(
            ui,
            &crate::i18n::translate_fmt("teams.header.updated", "updated {ago}", &[("ago", &ago(team.updated_at_ms))]),
            12.0,
            theme.sub_text(),
        ));
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(12.0)
        .with_child(top)
        .with_child(semibold(ui, &team.title, 20.0, theme.main_text()))
        .with_child(meta.finish())
        .finish()
}

pub(super) fn lead_word(theme: &Theme, state: Option<WorkerState>) -> (&'static str, ColorU) {
    match state {
        Some(WorkerState::Working | WorkerState::AsksLead) => (crate::i18n::intern_label(crate::i18n::translate("teams.lead-state.working", "working")), theme.ui_green()),
        Some(WorkerState::NeedsApproval) => (crate::i18n::intern_label(crate::i18n::translate("teams.lead-state.waiting-approval", "waiting for your approval")), theme.ui_yellow()),
        Some(WorkerState::Idle) => (crate::i18n::intern_label(crate::i18n::translate("teams.lead-state.idle", "idle")), theme.sub_text()),
        Some(WorkerState::Unknown) => (crate::i18n::intern_label(crate::i18n::translate("teams.lead-state.running", "running")), theme.sub_text()),
        None => (crate::i18n::intern_label(crate::i18n::translate("teams.lead-state.not-running", "not running")), theme.ui_red()),
    }
}

pub(super) fn notices(view: &TeamsView, theme: &Theme, team: &Team) -> Vec<Box<dyn Element>> {
    let ui = view.ui_font;
    let mut notices = Vec::new();
    if view.confirm_stop {
        notices.push(callout(
            view,
            theme,
            theme.ui_red(),
            AppIcon::CircleX,
            &crate::i18n::translate("teams.stop.confirm", "Stop it? Unfinished tasks are cancelled. Work already done stays in its branches, and the agents' tabs stay open."),
            vec![
                button(theme, ui, view.view_id, view.mouse("stop-yes"), None, &crate::i18n::translate("teams.actions.stop", "Stop"), ButtonKind::Danger, Some(TeamsAction::ConfirmStop)),
                button(theme, ui, view.view_id, view.mouse("stop-no"), None, &crate::i18n::translate("teams.stop.keep-going", "Keep going"), ButtonKind::Secondary, Some(TeamsAction::CancelStop)),
            ],
        ));
    }
    if let (true, Some(plan)) = (view.confirm_cleanup, &view.cleanup) {
        let name = |(task, path): &(String, std::path::PathBuf)| {
            format!(
                "{task} ({})",
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            )
        };
        let list = |items: &[(String, std::path::PathBuf)]| {
            items.iter().map(name).collect::<Vec<_>>().join(", ")
        };
        let mut text = if plan.remove.len() == 1 {
            crate::i18n::translate_fmt("teams.cleanup.remove-one", "Closes and removes 1 worktree: {list}. Their branches stay, with all the work.", &[("list", &list(&plan.remove))])
        } else {
            crate::i18n::translate_fmt("teams.cleanup.remove-other", "Closes and removes {count} worktrees: {list}. Their branches stay, with all the work.", &[("count", &plan.remove.len().to_string()), ("list", &list(&plan.remove))])
        };
        if !plan.keep.is_empty() {
            text.push_str(&crate::i18n::translate_fmt("teams.cleanup.kept", " Kept, to look at the result: {list}.", &[("list", &list(&plan.keep))]));
        }
        if !plan.dirty.is_empty() {
            text.push_str(&crate::i18n::translate_fmt("teams.cleanup.dirty", " Left alone, with changes not committed: {list}.", &[("list", &list(&plan.dirty))]));
        }
        notices.push(callout(
            view,
            theme,
            theme.accent,
            AppIcon::FolderGit,
            &text,
            vec![
                button(
                    theme,
                    ui,
                    view.view_id,
                    view.mouse("cleanup-yes"),
                    None,
                    &crate::i18n::translate("teams.actions.clean-up", "Clean up"),
                    ButtonKind::Primary,
                    Some(TeamsAction::ConfirmCleanUp),
                ),
                button(
                    theme,
                    ui,
                    view.view_id,
                    view.mouse("cleanup-no"),
                    None,
                    &crate::i18n::translate("tasks.form.cancel", "Cancel"),
                    ButtonKind::Secondary,
                    Some(TeamsAction::CancelCleanUp),
                ),
            ],
        ));
    }
    if needs_lead(view, team) {
        let text = if team.tasks.is_empty() {
            crate::i18n::translate("teams.lead-missing.no-plan", "The lead stopped before it made a plan. A new lead starts again from your request.")
        } else {
            crate::i18n::translate("teams.lead-missing.no-runner", "The lead isn't running, so nobody follows the workers or answers them. A new lead picks up from the plan and the messages.")
        };
        notices.push(callout(
            view,
            theme,
            theme.ui_yellow(),
            AppIcon::TriangleAlert,
            &text,
            vec![match view.starting_lead {
                Some(_) => starting_lead(view, theme, ui),
                None => button(
                    theme,
                    ui,
                    view.view_id,
                    view.mouse("new-lead"),
                    None,
                    &crate::i18n::translate("teams.lead-missing.start", "Start a new lead"),
                    ButtonKind::Primary,
                    Some(TeamsAction::StartNewLead),
                ),
            }],
        ));
    }
    if let Some(error) = &view.error {
        notices.push(callout(
            view,
            theme,
            theme.ui_red(),
            AppIcon::CircleX,
            error,
            Vec::new(),
        ));
    }
    notices
}

/// The new lead's loader, in the button's place while it comes up.
pub(super) fn starting_lead(view: &TeamsView, theme: &Theme, ui: FamilyId) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(7.0)
            .with_child(crate::icons::render_spinner(
                view.lead_spin,
                theme.accent,
                14.0,
            ))
            .with_child(medium(ui, crate::i18n::translate("teams.lead-missing.starting", "Starting the lead…"), 12.5, theme.main_text()))
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish()
}

pub(super) fn callout(
    view: &TeamsView,
    theme: &Theme,
    color: ColorU,
    icon: AppIcon,
    text: &str,
    buttons: Vec<Box<dyn Element>>,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(render_icon(icon, color, 14.0))
        .with_child(
            Expanded::new(1.0, label(view.ui_font, text, 12.5, theme.main_text())).finish(),
        );
    for button in buttons {
        row = row.with_child(button);
    }
    Container::new(row.finish())
        .with_background_color(tint(color, 20))
        .with_border(Border::all(1.0).with_border_color(tint(color, 80)))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(14.0)
        .with_padding_right(10.0)
        .with_padding_top(10.0)
        .with_padding_bottom(10.0)
        .finish()
}

// ── Overview ─────────────────────────────────────────────────────────────────

pub(super) fn overview(view: &TeamsView, theme: &Theme, team: &Team) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(18.0);
    for card in approval_cards(view, theme, team) {
        column = column.with_child(card);
    }
    let question = view.answering().filter(|message| unanswered(team, message));
    if let Some(question) = question {
        column = column.with_child(question_card(view, theme, question, false));
    }
    if let Some(said) = lead_waiting(view, team) {
        column = column.with_child(lead_waiting_card(view, theme, team, said, false));
    }
    if let Some(summary) = summary_card(view, theme, team) {
        column = column.with_child(summary);
    }
    column = column.with_child(plan(view, theme, team));
    column.finish()
}
