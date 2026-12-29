/// The list's width: narrow while folded away.
use super::*;

pub(super) fn list_width(view: &TeamsView) -> f32 {
    if view.list_collapsed {
        FOLDED_WIDTH
    } else {
        LIST_WIDTH
    }
}

pub(super) const FOLDED_WIDTH: f32 = 52.0;

/// Folds the list away to give the chosen one the room, or brings it back.
pub(super) fn collapse_button(
    view: &TeamsView,
    theme: &Theme,
    collapsed: bool,
) -> Box<dyn Element> {
    let theme = *theme;
    let view_id = view.view_id;
    Hoverable::new(view.mouse("list-collapse"), move |state| {
        Container::new(render_icon(
            if collapsed {
                AppIcon::ChevronRight
            } else {
                AppIcon::ChevronLeft
            },
            if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
            14.0,
        ))
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_uniform_padding(5.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| ctx.dispatch_typed_action_for(view_id, TeamsAction::ToggleList))
    .finish()
}

/// The folded list: the button to unfold it, then each coordination's
/// state mark (working ones animated), choosing it on click.
pub(super) fn list_rail(view: &TeamsView, theme: &Theme) -> Box<dyn Element> {
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(10.0)
        .with_child(collapse_button(view, theme, true));
    for team in view
        .teams
        .iter()
        .filter(|team| shows(view.filter, team.status))
    {
        let (icon, color, _) = team_style(theme, team.status);
        let selected = view.selected.as_deref() == Some(team.id.as_str());
        let theme_copy = *theme;
        let view_id = view.view_id;
        let id = team.id.clone();
        let status = team.status;
        column = column.with_child(
            Hoverable::new(view.mouse(&format!("rail-{}", team.id)), move |state| {
                Container::new(
                    ConstrainedBox::new(Align::new(state_mark(icon, color, status, 14.0)).finish())
                        .with_width(28.0)
                        .with_height(28.0)
                        .finish(),
                )
                .with_background_color(if selected || state.is_hovered() {
                    theme_copy.surface_2()
                } else {
                    ColorU::transparent_black()
                })
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
                .with_uniform_padding(3.0)
                .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |ctx, _, _| {
                ctx.dispatch_typed_action_for(view_id, TeamsAction::Select(id.clone()))
            })
            .finish(),
        );
    }
    Container::new(column.finish())
        .with_padding_top(16.0)
        .finish()
}

pub(super) fn list_pane(view: &TeamsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let waiting: usize = view.teams.iter().map(|team| team.needs_user).sum();
    let mut title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(render_icon(AppIcon::Layers, theme.accent, 15.0))
        .with_child(
            Expanded::new(
                1.0,
                semibold(ui, crate::i18n::translate("teams.list.title", &crate::i18n::translate("workspace.render_picker.agent-coordination", &crate::i18n::translate("teams.list.title", "Agent Coordination"))), 14.0, theme.main_text()),
            )
            .finish(),
        );
    if waiting > 0 {
        title = title.with_child(small_count(ui, &crate::i18n::translate_fmt("teams.list.waiting", "{count} for you", &[("count", &waiting.to_string())]), theme.accent));
    }
    title = title.with_child(collapse_button(view, theme, false));
    let mut filters = Flex::row().with_spacing(4.0);
    for (filter, text) in [
        (ListFilter::All, crate::i18n::translate("tasks.filter.all", "All")),
        (ListFilter::Active, crate::i18n::translate("automations.stats.active", &crate::i18n::translate("teams.filter.active", "Active"))),
        (ListFilter::Finished, crate::i18n::translate("teams.filter.finished", "Finished")),
    ] {
        filters = filters.with_child(filter_pill(view, theme, filter, &text));
    }
    let top = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(12.0)
            .with_child(title.finish())
            .with_child(filters.finish())
            .finish(),
    )
    .with_padding_left(16.0)
    .with_padding_right(14.0)
    .with_padding_top(18.0)
    .with_padding_bottom(12.0)
    .finish();

    let mut rows = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    let mut any = false;
    for team in view
        .teams
        .iter()
        .filter(|team| shows(view.filter, team.status))
    {
        any = true;
        rows = rows.with_child(team_row(view, theme, team));
    }
    let list: Box<dyn Element> = if any {
        Container::new(rows.finish())
            .with_padding_left(8.0)
            .with_padding_right(8.0)
            .with_padding_top(6.0)
            .with_padding_bottom(24.0)
            .finish()
    } else {
        Container::new(label(
            ui,
            match view.filter {
                ListFilter::Active => crate::i18n::intern_label(crate::i18n::translate("teams.list.empty-active", "Nothing at work right now.")),
                ListFilter::Finished => crate::i18n::intern_label(crate::i18n::translate("teams.list.empty-finished", "Nothing finished yet.")),
                ListFilter::All => crate::i18n::intern_label(crate::i18n::translate("teams.list.empty-all", "Nothing here yet.")),
            },
            12.5,
            theme.sub_text(),
        ))
        .with_padding_left(18.0)
        .with_padding_top(14.0)
        .finish()
    };
    Flex::column()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(top)
        .with_child(rule(theme, false))
        .with_child(Expanded::new(1.0, scroll(theme, &view.list_scroll, list)).finish())
        .finish()
}

pub(super) fn filter_pill(
    view: &TeamsView,
    theme: &Theme,
    filter: ListFilter,
    text: &str,
) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let on = view.filter == filter;
    let text = text.to_string();
    let view_id = view.view_id;
    Hoverable::new(view.mouse(&format!("filter-{text}")), move |state| {
        Container::new(medium(
            ui,
            &text,
            12.0,
            if on || state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
        ))
        .with_background_color(if on {
            theme.surface_2()
        } else if state.is_hovered() {
            theme.surface_1()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, TeamsAction::Filter(filter))
    })
    .finish()
}

pub(super) fn team_row(view: &TeamsView, theme: &Theme, team: &TeamSummary) -> Box<dyn Element> {
    let ui = view.ui_font;
    let theme = *theme;
    let selected = view.selected.as_deref() == Some(team.id.as_str());
    let (icon, color, _) = team_style(&theme, team.status);
    let status = team.status;
    let title = team.title.clone();
    let mut meta = project_name(&team.project_root);
    if let Some(machine) = crate::remote_fs::machine_name(std::path::Path::new(&team.project_root))
    {
        meta.push_str(&crate::i18n::translate_fmt("teams.list.meta-machine", " · {machine}", &[("machine", &format!("{machine}"))]));
    }
    if team.tasks > 0 {
        if team.tasks == 1 {
            meta.push_str(&crate::i18n::translate("teams.list.meta-tasks-one", " · 1 task"));
        } else {
            meta.push_str(&crate::i18n::translate_fmt("teams.list.meta-tasks-other", " · {count} tasks", &[("count", &team.tasks.to_string())]));
        }
    }
    if team.running > 0 {
        meta.push_str(&crate::i18n::translate_fmt("teams.list.meta-working", " · {count} working", &[("count", &team.running.to_string())]));
    }
    let progress = (team.tasks > 0).then(|| format!("{}/{}", team.done, team.tasks));
    let blocked = team.blocked;
    let for_you = team.needs_user;
    let age = ago(team.updated_at_ms);
    let id = team.id.clone();
    let view_id = view.view_id;
    Hoverable::new(view.mouse(&format!("team-{}", team.id)), move |state| {
        let mut end_top = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        if for_you > 0 {
            end_top =
                end_top.with_child(small_count(ui, &crate::i18n::translate_fmt("teams.list.waiting", "{count} for you", &[("count", &for_you.to_string())]), theme.accent));
        } else if blocked > 0 {
            end_top =
                end_top.with_child(render_icon(AppIcon::TriangleAlert, theme.ui_yellow(), 12.0));
        }
        if let Some(progress) = &progress {
            end_top = end_top.with_child(label(ui, progress, 11.5, theme.sub_text()));
        }
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(10.0)
                .with_child(state_mark(icon, color, status, 14.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Flex::column()
                            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                            .with_spacing(3.0)
                            .with_child(medium_line(ui, &title, 13.0, theme.main_text()))
                            .with_child(one_line(ui, &meta, 11.0, theme.sub_text()))
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(
                    Flex::column()
                        .with_cross_axis_alignment(CrossAxisAlignment::End)
                        .with_spacing(3.0)
                        .with_child(end_top.finish())
                        .with_child(label(ui, &age, 10.5, theme.disabled_text()))
                        .finish(),
                )
                .finish(),
        )
        .with_background_color(if selected {
            theme.surface_2()
        } else if state.is_hovered() {
            theme.surface_1()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(9.0)
        .with_padding_bottom(9.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ectx, _, _| {
        ectx.dispatch_typed_action_for(view_id, TeamsAction::Select(id.clone()))
    })
    .finish()
}

pub(super) fn empty_state(view: &TeamsView, theme: &Theme) -> Box<dyn Element> {
    let ui = view.ui_font;
    let card = Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(12.0)
            .with_child(
                Container::new(render_icon(AppIcon::Layers, theme.accent, 22.0))
                    .with_background_color(tint(theme.accent, 28))
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(12.0)))
                    .with_padding_left(11.0)
                    .with_padding_right(11.0)
                    .with_padding_top(11.0)
                    .with_padding_bottom(11.0)
                    .finish(),
            )
            .with_child(semibold(ui, crate::i18n::translate("teams.empty.title", "Coordinate agents on one piece of work"), 16.0, theme.main_text()))
            .with_child(
                ConstrainedBox::new(label(
                    ui,
                    &crate::i18n::translate("teams.empty.body", "A lead agent plans the work and gives each part to an agent of its own: parts that run side by side each get a worktree, parts that follow on share one. You follow it here and answer when it asks. To start, turn on Coordinate next to the agent on a project's prompt screen, or ask any agent in a Dragent terminal to split the work up."),
                    12.5,
                    theme.sub_text(),
                ))
                .with_max_width(460.0)
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(28.0)
    .with_padding_right(28.0)
    .with_padding_top(28.0)
    .with_padding_bottom(28.0)
    .finish();
    Container::new(Align::new(card).finish())
        .with_padding_bottom(80.0)
        .finish()
}

// ── The chosen one ───────────────────────────────────────────────────────────
