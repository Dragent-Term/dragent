use super::*;

/// The chip that shows the chosen agent and opens the agent menu. `None`
/// is an agent this catalog does not know.
pub(crate) fn agent_chip(
    theme: &Theme,
    mono: FamilyId,
    agent: Option<PromptAgent>,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let icon = match agent {
        Some(agent) => agent_image(agent, theme, 16.0, 1.0),
        None => render_icon(AppIcon::Agent, theme.sub_text(), 16.0),
    };
    let label = agent
        .map(|agent| agent.label().to_string())
        .unwrap_or_else(|| {
            crate::i18n::translate(
                "workspace.project_prompt.choose-an-agent",
                "Choose an agent",
            )
        });
    labelled_agent_chip(
        theme,
        mono,
        icon,
        label,
        None,
        None,
        mouse,
        on_click,
    )
}

/// The agent chip for a session or agent from [`render_agent_target_menu`].
pub(crate) fn agent_target_chip(
    theme: &Theme,
    mono: FamilyId,
    target: Option<&AgentTarget>,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let label = target.map_or_else(|| crate::i18n::translate("workspace.project_prompt.choose-an-agent", "Choose an agent"), AgentTarget::chip_label);
    labelled_agent_chip(
        theme,
        mono,
        agent_target_image(target, theme, 16.0),
        label,
        None,
        None,
        mouse,
        on_click,
    )
}

pub(crate) fn labelled_agent_chip(
    theme: &Theme,
    mono: FamilyId,
    icon: Box<dyn Element>,
    label: String,
    // `suffix` is a trailing level (the picked effort), drawn quieter than
    // the label; `label_color` defaults to the accent.
    suffix: Option<String>,
    label_color: Option<warpui::color::ColorU>,
    mouse: MouseStateHandle,
    on_click: impl Fn(&mut EventContext) + 'static,
) -> Box<dyn Element> {
    let theme = *theme;
    // The chip can sit in rows with no width limit, so it can't shrink its
    // label; a long session title is cut short instead.
    let label = if label.chars().count() > 28 {
        format!("{}…", label.chars().take(27).collect::<String>())
    } else {
        label
    };
    Hoverable::new(mouse, move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(icon)
                // Without words (a narrow box) the icon stands alone.
                .with_children((!label.is_empty()).then(|| {
                    Text::new(
                        label,
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::small(),
                    )
                    .with_color(label_color.unwrap_or(theme.accent))
                    .finish()
                }))
                .with_children(suffix.into_iter().map(|level| {
                    Text::new(
                        level,
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::small(),
                    )
                    .with_color(theme.sub_text())
                    .finish()
                }))
                .with_child(render_icon(AppIcon::ChevronDown, theme.sub_text(), 12.0))
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            warpui::color::ColorU::new(theme.accent.r, theme.accent.g, theme.accent.b, 46)
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(9.0)
        .with_padding_right(7.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| on_click(event_ctx))
    .finish()
}

/// Centered install sheet for an agent that is visible in the catalog but is
/// not currently available on PATH. The terminal is the same embedded terminal
/// used by the GitHub CLI sign-in flow.
#[allow(clippy::too_many_arguments)]
#[cfg(not(target_family = "wasm"))]
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_review_setup(
    id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    review: &crate::pull_requests::ReviewSetup,
    editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    agent: PromptAgent,
    model: &str,
    busy: bool,
    error: Option<&str>,
) -> Box<dyn Element> {
    use crate::automations::widgets::{button, field, label, ButtonKind};
    use warpui::elements::Empty;
    let reference = format!("{}{}", if review.gitlab { "!" } else { "#" }, review.number);
    let machine = crate::remote_fs::resolve(&review.target.root)
        .map(|m| format!("SSH · {}", m.machine_id))
        .unwrap_or_else(|| crate::i18n::translate("workspace.project_prompt.this-computer", "This computer"));
    let choose_agent = SavePosition::new(
        agent_chip(
            theme,
            ui,
            Some(agent),
            mouse_state(states, "review_agent"),
            move |c| {
                c.dispatch_typed_action_for(
                    id,
                    WorkspaceAction::OpenPromptMenu {
                        menu: PromptMenu::Agent,
                    },
                );
            },
        ),
        "prompt_agent_chip",
    )
    .finish();
    let choose_model = selector_chip(
        theme,
        ui,
        id,
        false,
        model,
        mouse_state(states, "review_model"),
        PromptMenu::LeadModel,
        agent,
    );
    let choices: Box<dyn Element> = if busy {
        label(
            ui,
            &format!("{} · {model}", agent.label()),
            13.0,
            theme.sub_text(),
        )
    } else {
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(choose_agent)
            .with_child(choose_model)
            .finish()
    };
    let mut body=Flex::column().with_cross_axis_alignment(CrossAxisAlignment::Stretch).with_spacing(12.0)
        .with_child(Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center).with_spacing(8.0)
            .with_child(Expanded::new(1.0,crate::machine_ui::semibold(ui,if review.launch_agent{crate::i18n::translate("reviews.detail.review_with_agent", &crate::i18n::translate("workspace.project_prompt.review-with-agent", "Review with agent"))}else{crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.open-review-workspace", "Open review workspace")).to_string()},20.0,theme.main_text())).finish())
            .with_child(button(theme,ui,id,mouse_state(states,"review_provider_link"),Some(AppIcon::Asset("icons/external-link.svg")),
                if review.gitlab{crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.open-merge-request", "Open merge request"))}else{crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.open-pull-request", "Open pull request"))},ButtonKind::Ghost,
                Some(WorkspaceAction::OpenExternalUrl{url:review.url.clone()}))).finish())
        .with_child(crate::machine_ui::semibold(ui,&format!("{reference} · {}",review.title),14.0,theme.main_text()))
        .with_child(label(ui,&format!("{}  →  {}",review.source,review.base),12.0,theme.sub_text()))
        .with_child(label(ui,&format!("{} · {machine}",review.target.label),12.0,theme.sub_text()))
        .with_child(label(ui,&crate::i18n::translate_fmt("workspace.project_prompt.pinned-commit", "Pinned commit: {head}", &[("head", review.head.as_str())]),11.0,theme.sub_text()))
        .with_child(label(ui,if review.launch_agent {
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.isolated-worktree-note", "An isolated review worktree keeps your current checkout untouched. Findings stay local until you choose to publish them."))
        } else {
            crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.open-snapshot-note", "Open an existing review snapshot or create an isolated checkout at this commit. Your current checkout stays untouched. No agent will be started."))
        },12.0,theme.sub_text()));
    if review.launch_agent {
        body = body
            .with_child(label(ui, &crate::i18n::translate("workspace.project_prompt.review-instructions", "Review instructions"), 12.0, theme.main_text()))
            .with_child(field(theme, editor, 160.0))
            .with_child(choices);
    }
    body=body.with_child(label(ui,if review.launch_agent {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.clean-snapshot-note", "A clean snapshot may be reused. New commits get a separate snapshot; previous work is preserved."))
    } else {
        crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.existing-edits-note", "Existing local edits are preserved. A newer commit gets a separate snapshot. Nothing is fetched or created until you confirm."))
    },11.0,theme.sub_text()));
    if let Some(error) = error {
        body = body.with_child(label(ui, error, 12.0, theme.ui_red()));
    }
    body = body.with_child(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(button(
                theme,
                ui,
                id,
                mouse_state(states, "cancel_review"),
                None,
                &crate::i18n::translate("tasks.form.cancel", "Cancel"),
                ButtonKind::Secondary,
                (!busy).then_some(WorkspaceAction::CancelReviewSetup),
            ))
            .with_child(button(
                theme,
                ui,
                id,
                mouse_state(states, "start_review"),
                Some(if review.launch_agent {
                    AppIcon::Agent
                } else {
                    AppIcon::FolderGit
                }),
                if busy {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.preparing-workspace", "Preparing workspace…"))
                } else if review.launch_agent {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.start-review", "Start review"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.open-workspace", "Open workspace")) 
                },
                ButtonKind::Primary,
                (!busy).then_some(WorkspaceAction::SubmitPrompt),
            ))
            .finish(),
    );
    let modal = Container::new(
        ConstrainedBox::new(body.finish())
            .with_width(680.0)
            .finish(),
    )
    .with_background_color(theme.float_surface())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
    .with_uniform_padding(24.0)
    .finish();
    EventHandler::new(modal)
        .on_keydown(move |ctx, _, key| {
            let action = if key.key == "escape" {
                Some(WorkspaceAction::CancelReviewSetup)
            } else if key.key == "enter" && (key.cmd || key.ctrl) {
                Some(WorkspaceAction::SubmitPrompt)
            } else {
                None
            };
            if let Some(action) = action {
                ctx.dispatch_typed_action_for(id, action);
                DispatchEventResult::StopPropagation
            } else {
                DispatchEventResult::PropagateToParent
            }
        })
        .finish()
}

/// The width and height of the terminal in the window below.
pub(crate) const POPUP_TERMINAL: (f32, f32) = (720.0, 300.0);

pub(crate) fn render_embedded_terminal_modal(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    heading: &str,
    subject: &str,
    description: &str,
    terminal: Option<Box<dyn Element>>,
    checking: bool,
    error: Option<&str>,
    retry_elevated: bool,
    show_verification: bool,
    stop: Option<u64>,
    sign_in: Option<PromptAgent>,
) -> Box<dyn Element> {
    let heading = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(5.0)
        .with_child(
            Text::new(
                heading.to_string(),
                ui,
                crate::theme::type_scale::headline(),
            )
            .with_color(theme.main_text())
            .finish(),
        )
        .with_child(
            Text::new(
                description.to_string(),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.sub_text())
            .finish(),
        );
    let heading: Box<dyn Element> = match sign_in {
        Some(agent) => Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(14.0)
            .with_child(agent_image(agent, theme, 30.0, 1.0))
            .with_child(warpui::elements::Expanded::new(1.0, heading.finish()).finish())
            .finish(),
        None => heading.finish(),
    };

    let mut body = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(14.0)
        .with_child(heading);
    if let Some(terminal) = terminal {
        body = body.with_child(
            Container::new(
                warpui::elements::SavePosition::new(
                    ConstrainedBox::new(terminal).with_height(POPUP_TERMINAL.1).finish(),
                    "popup_terminal_body",
                )
                .finish(),
            )
            .with_background_color(theme.solid_bg())
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .finish(),
        );
    } else if error.is_none() {
        body = body.with_child(
            Text::new(
                crate::i18n::translate_fmt("workspace.project_prompt.no-installer", "No automatic installer is available for {subject}.", &[("subject", &format!("{subject}"))]),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.ansi(3))
            .finish(),
        );
    }
    if error.is_none() && checking {
        body = body.with_child(
            Text::new(
                crate::i18n::translate_fmt("workspace.project_prompt.checking-subject", "Checking {subject}…", &[("subject", &format!("{subject}"))]),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.sub_text())
            .finish(),
        );
    }

    #[cfg(not(target_family = "wasm"))]
    let control = |key: &str, icon, title: &str, action, width| {
        ConstrainedBox::new(crate::automations::widgets::button(
            theme,
            ui,
            workspace_view_id,
            mouse_state(states, key),
            Some(icon),
            title,
            crate::automations::widgets::ButtonKind::Secondary,
            Some(action),
        ))
        .with_width(width)
        .finish()
    };
    #[cfg(target_family = "wasm")]
    let control = |key: &str, icon, title: &str, action, width| {
        ConstrainedBox::new(menu_row(
            workspace_view_id,
            theme,
            ui,
            states,
            key,
            icon,
            title,
            false,
            action,
        ))
        .with_width(width)
        .finish()
    };
    let mut controls = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0)
        .with_child(control(
            "prompt_agent_install_close",
            AppIcon::XClose,
            if sign_in.is_some() { crate::i18n::intern_label(crate::i18n::translate("workspace.common.cancel", "Cancel")) } else { crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.close", "Close")) },
            WorkspaceAction::ClosePromptAgentInstall,
            140.0,
        ));
    if show_verification {
        controls = controls.with_child(control(
            "prompt_agent_install_check",
            AppIcon::Check,
            &crate::i18n::translate("workspace.project_prompt.check-again", &crate::i18n::translate("workspace.status_updates.check-again", &crate::i18n::translate("workspace.project_prompt.check-again", "Check again"))),
            WorkspaceAction::CheckPromptAgentInstall,
            160.0,
        ));
    }
    if let Some(install) = stop {
        controls = controls.with_child(control(
            "prompt_agent_install_stop",
            AppIcon::Square,
            &crate::i18n::translate("workspace.installs.stop", "Stop"),
            WorkspaceAction::Install(crate::workspace::installs::InstallAct::Stop(install)),
            140.0,
        ));
    }
    if retry_elevated {
        controls = controls.with_child(control(
            "prompt_agent_install_retry",
            AppIcon::RotateCcw,
            &crate::i18n::translate("workspace.project_prompt.retry-with-administrator-rights", "Retry with administrator rights"),
            WorkspaceAction::RetryRemoteToolElevated,
            260.0,
        ));
    }
    body = body.with_child(Box::new(controls));

    let sheet = Container::new(
        ConstrainedBox::new(body.finish())
            .with_width(POPUP_TERMINAL.0)
            .finish(),
    )
    .with_background_color(theme.float_surface())
    .with_border(Border::all(1.0).with_border_color(theme.outline()))
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(14.0)))
    .with_uniform_padding(20.0)
    .finish();
    // A click in the sheet stays in the sheet: past it, the workspace's "click
    // on nothing" handler took the keyboard from the terminal. Any click also
    // gives the terminal the keyboard (`always_handle`: its output takes clicks
    // for selecting text without focusing), as a click in a pane does.
    EventHandler::new(sheet)
        .with_always_handle()
        .on_left_mouse_down(move |event_ctx, _, _| {
            event_ctx
                .dispatch_typed_action_for(workspace_view_id, WorkspaceAction::FocusPopupTerminal);
            DispatchEventResult::StopPropagation
        })
        .finish()
}

/// The glyph for linked work of `kind` in one colour (attachment chips):
/// the pull request glyph, or its service's logo.
pub(crate) fn link_icon(kind: LinkKind) -> AppIcon {
    match kind {
        LinkKind::PullRequest => AppIcon::PullRequest,
        LinkKind::Item(provider) => match provider.logo() {
            crate::integrations::Logo::Svg(path) => AppIcon::Asset(path),
            crate::integrations::Logo::Letters(_) => AppIcon::TaskList,
        },
    }
}

/// The mark for linked work of `kind` in its brand colour (menus).
pub(crate) fn link_mark(
    theme: &Theme,
    ui: FamilyId,
    kind: LinkKind,
    size: f32,
) -> Box<dyn Element> {
    match kind {
        LinkKind::PullRequest => render_icon(AppIcon::PullRequest, theme.main_text(), size),
        LinkKind::Item(provider) => crate::integrations::marks::mark(theme, ui, provider, size),
    }
}

/// The search menu's header: back to the Add menu, and what's searched.
pub(super) fn links_header(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    kind: LinkKind,
) -> Box<dyn Element> {
    let back = Hoverable::new(mouse_state(states, "prompt_links_back"), move |state| {
        Container::new(render_icon(
            AppIcon::ArrowLeft,
            if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
            13.0,
        ))
        .with_uniform_padding(5.0)
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            warpui::color::ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            workspace_view_id,
            WorkspaceAction::OpenPromptMenu {
                menu: PromptMenu::Add,
            },
        );
    })
    .finish();
    let title = match kind {
        LinkKind::PullRequest => crate::i18n::translate("workspace.error_notices.pull-requests", &crate::i18n::translate("workspace.project_prompt.pull-requests", "Pull requests")).to_string(),
        LinkKind::Item(provider) => format!("{} {}s", provider.label(), provider.item()),
    };
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(back)
            .with_child(link_mark(theme, ui, kind, 14.0))
            .with_child(
                Text::new(title, ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .finish(),
            )
            .finish(),
    )
    .with_padding_left(4.0)
    .with_padding_right(8.0)
    .with_padding_top(2.0)
    .with_padding_bottom(6.0)
    .finish()
}

/// A menu row with its own leading mark, a title, and an optional muted
/// second line (an item's key and where it lives).
#[allow(clippy::too_many_arguments)]
pub(crate) fn entry_row<A: warpui::Action + Clone + 'static>(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    leading: Box<dyn Element>,
    title: &str,
    subtitle: Option<String>,
    checked: bool,
    action: A,
) -> Box<dyn Element> {
    let title = title.to_string();
    Hoverable::new(mouse_state(states, key), move |state| {
        let mut labels = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Start)
            .with_spacing(2.0)
            .with_child(
                Text::new(title.clone(), ui, crate::theme::type_scale::body())
                    .with_color(theme.main_text())
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        if let Some(subtitle) = &subtitle {
            labels = labels.with_child(
                Text::new(subtitle.clone(), ui, crate::theme::type_scale::small())
                    .with_color(theme.disabled_text())
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        let leading_box = ConstrainedBox::new(Align::new(leading).finish())
            .with_width(16.0)
            .finish();
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(9.0)
                .with_child(leading_box)
                .with_child(Expanded::new(1.0, labels.finish()).finish())
                .with_child(if checked {
                    render_icon(AppIcon::Check, theme.accent, 13.0)
                } else {
                    ConstrainedBox::new(warpui::elements::Empty::new().finish())
                        .with_width(13.0)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(if subtitle.is_some() { 6.0 } else { 7.0 })
        .with_padding_bottom(if subtitle.is_some() { 6.0 } else { 7.0 })
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

/// A project in the Project menu, marked with its sidebar badge (its
/// picture, or its tinted initial) instead of a generic folder glyph.
#[allow(clippy::too_many_arguments)]
pub(super) fn project_menu_row(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    root: &std::path::Path,
    label: &str,
    checked: bool,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let label = label.to_string();
    let root = root.to_path_buf();
    Hoverable::new(mouse_state(states, key), move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(crate::workspace::panel_nav::project_badge(
                    &root, &label, ui, theme,
                ))
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(label.clone(), ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(if checked {
                    render_icon(AppIcon::Check, theme.main_text(), 13.0)
                } else {
                    ConstrainedBox::new(Empty::new().finish())
                        .with_width(13.0)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

/// What the creation overlay's repository menus need from the view.
pub(crate) struct CreationReposMenu<'a> {
    /// The unfolded repository (its root path).
    pub expanded: Option<&'a str>,
    pub statuses: &'a HashMap<String, crate::workspace::creation_repos::RepoStatus>,
    /// Repositories that already have a section.
    pub pinned: &'a [String],
    /// The creation screen's notice (shown under the commit box).
    pub notice: Option<&'a str>,
    /// Base branches chosen per repository (member source path -> branch).
    pub member_bases: &'a HashMap<String, String>,
    /// The branches the base-branch menu offers, for the repository named.
    pub member_branches: Option<&'a (String, Option<Vec<String>>)>,
    /// The running workspace's repositories (batch menu).
    pub workspace_repos: &'a [crate::workspace::workspace_repos::WorkspaceRepo],
    /// Repositories left out of batch actions.
    pub batch_excluded: &'a std::collections::HashSet<String>,
    /// The batch action running, if one is.
    pub batch_busy: Option<crate::workspace::workspace_repos::BatchOp>,
}

/// A repository in the "Other repositories…" dropdown: folder glyph, the
/// folder name (the widest part), and its branch, muted, after it.
#[allow(clippy::too_many_arguments)]
pub(super) fn repository_menu_row(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    name: &str,
    branch: Option<&str>,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let name = name.to_string();
    let branch = branch.map(str::to_string);
    Hoverable::new(mouse_state(states, key), move |state| {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(AppIcon::FolderGit, theme.sub_text(), 13.0))
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(name.clone(), ui, crate::theme::type_scale::body())
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        if let Some(branch) = &branch {
            row = row.with_child(
                ConstrainedBox::new(
                    Text::new(branch.clone(), ui, crate::theme::type_scale::body())
                        .with_color(theme.disabled_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .with_max_width(96.0)
                .finish(),
            );
        }
        Container::new(row.finish())
            .with_background_color(if state.is_hovered() {
                theme.surface_3()
            } else {
                theme.surface_2()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

/// An unavailable menu entry, with the reason under it.
pub(super) fn disabled_menu_row(
    theme: &Theme,
    ui: FamilyId,
    icon: AppIcon,
    label: &str,
    reason: &str,
) -> Box<dyn Element> {
    Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(8.0)
            .with_child(render_icon(icon, theme.disabled_text(), 13.0))
            .with_child(
                Expanded::new(
                    1.0,
                    Flex::column()
                        .with_child(
                            Text::new(label.to_string(), ui, crate::theme::type_scale::body())
                                .with_color(theme.disabled_text())
                                .soft_wrap(false)
                                .finish(),
                        )
                        .with_child(
                            Text::new(reason.to_string(), ui, crate::theme::type_scale::small())
                                .with_color(theme.disabled_text())
                                .soft_wrap(false)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                        )
                        .finish(),
                )
                .finish(),
            )
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(6.0)
    .with_padding_bottom(6.0)
    .finish()
}

pub(crate) fn menu_caption(theme: &Theme, ui: FamilyId, text: &str) -> Box<dyn Element> {
    Container::new(
        Text::new(text.to_string(), ui, crate::theme::type_scale::small())
            .with_color(theme.disabled_text())
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(4.0)
    .with_padding_bottom(2.0)
    .finish()
}

pub(crate) fn agent_image(
    agent: PromptAgent,
    theme: &Theme,
    size: f32,
    opacity: f32,
) -> Box<dyn Element> {
    let Some(path) = agent.image_path(theme.is_dark) else {
        return render_icon(AppIcon::Agent, theme.sub_text(), size);
    };
    let image = ConstrainedBox::new(
        Image::new(AssetSource::Bundled { path }, CacheOption::BySize)
            .contain()
            .with_opacity(opacity)
            .finish(),
    )
    .with_width(size)
    .with_height(size)
    .finish();
    image
}

#[allow(clippy::too_many_arguments)]
/// The team menu's tick box: filled with the accent and a tick when the
/// agent is in the team, an empty outline when not. The lead's can't be
/// unticked, so it's drawn a little quieter.
pub(super) fn team_checkbox(theme: &Theme, checked: bool, editable: bool) -> Box<dyn Element> {
    let side = 15.0;
    let inner: Box<dyn Element> = if checked {
        Align::new(render_icon(AppIcon::Check, theme.background, 11.0)).finish()
    } else {
        warpui::elements::Empty::new().finish()
    };
    let mut boxed = Container::new(
        ConstrainedBox::new(inner)
            .with_width(side)
            .with_height(side)
            .finish(),
    )
    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)));
    boxed = if checked {
        let accent = theme.accent;
        let fill = if editable {
            accent
        } else {
            warpui::color::ColorU::new(accent.r, accent.g, accent.b, 150)
        };
        // The same width of edge as an empty box, so the rows line up.
        boxed
            .with_background_color(fill)
            .with_border(warpui_core::scene::Border::all(1.5).with_border_color(fill))
    } else {
        boxed.with_border(warpui_core::scene::Border::all(1.5).with_border_color(theme.outline()))
    };
    boxed.finish()
}

pub(super) fn agent_menu_row(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    agent: PromptAgent,
    checked: bool,
    installed: bool,
    // A muted word after the name ("leads").
    note: Option<&'static str>,
    pick: AgentPick,
) -> Box<dyn Element> {
    picker_agent_row(
        theme,
        ui,
        mouse_state(states, key),
        agent_image(agent, theme, 16.0, if installed { 1.0 } else { 0.45 }),
        agent.label().to_string(),
        None,
        note,
        installed,
        checked,
        false,
        Rc::new(move |event_ctx| pick(event_ctx, agent, installed)),
    )
}

/// One row of an agent menu: artwork, name (and a second line when there is
/// one), then a check when chosen or "Install" when the agent is missing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn picker_agent_row(
    theme: &Theme,
    ui: FamilyId,
    mouse: MouseStateHandle,
    icon: Box<dyn Element>,
    title: String,
    detail: Option<String>,
    note: Option<&'static str>,
    available: bool,
    checked: bool,
    highlighted: bool,
    on_click: Rc<dyn Fn(&mut EventContext)>,
) -> Box<dyn Element> {
    let theme = *theme;
    Hoverable::new(mouse, move |state| {
        let mut name = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(
                Shrinkable::new(
                    1.0,
                    Text::new(title, ui, crate::theme::type_scale::body())
                        .with_color(if available {
                            theme.main_text()
                        } else {
                            theme.disabled_text()
                        })
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        if let Some(note) = note {
            name = name.with_child(
                Text::new(note.to_string(), ui, crate::theme::type_scale::small())
                    .with_color(theme.disabled_text())
                    .finish(),
            );
        }
        let mut words = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(1.0)
            .with_child(name.finish());
        if let Some(detail) = detail {
            words = words.with_child(
                Text::new(detail, ui, crate::theme::type_scale::small())
                    .with_color(theme.sub_text())
                    .soft_wrap(false)
                    .with_clip(ClipConfig::ellipsis())
                    .finish(),
            );
        }
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(icon)
                .with_child(Expanded::new(1.0, words.finish()).finish())
                .with_child(if !available {
                    Text::new(crate::i18n::translate("workspace.project_prompt.install", "Install"), ui, crate::theme::type_scale::small())
                        .with_color(theme.accent_ink())
                        .finish()
                } else if checked {
                    render_icon(AppIcon::Check, theme.main_text(), 13.0)
                } else {
                    ConstrainedBox::new(warpui::elements::Empty::new().finish())
                        .with_width(13.0)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(if highlighted || state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| on_click(event_ctx))
    .finish()
}

/// Something feedback can go to: an agent session already running in this
/// workspace, or an installed agent to start. Diff comments and browser
/// design notes both choose from these, in the same menu.
#[derive(Clone, Debug)]
pub(crate) struct AgentTarget {
    /// `existing:<pane uuid>` or `new:<agent id>`; comments on lines can also
    /// go to `chat:<pane uuid>` or `new-chat:<agent id>`.
    pub key: String,
    /// The agent's name, e.g. "Claude Code".
    pub name: String,
    /// What the menu shows first: the session's tab title, or the agent name.
    pub title: String,
    /// The line under it: which agent and what it's doing, or "New session".
    pub detail: String,
    pub agent: String,
    pub existing: bool,
    pub image: Option<crate::workspace::AgentImage>,
}

impl AgentTarget {
    /// It opens a new chat, not a session in a terminal.
    fn starts_chat(&self) -> bool {
        crate::workspace::line_comments::new_chat_of(&self.key).is_some()
    }

    pub(crate) fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.name, &self.title, &self.detail, &self.agent]
                .iter()
                .any(|text| text.to_lowercase().contains(query))
    }

    /// What a chip shows once this is chosen: the session, or "New Codex".
    pub(crate) fn chip_label(&self) -> String {
        if self.existing {
            self.title.clone()
        } else if self.starts_chat() {
            crate::i18n::translate_fmt("workspace.project_prompt.new-agent-chat", "New {name} chat", &[("name", self.name.as_str())])
        } else {
            crate::i18n::translate_fmt("workspace.project_prompt.new-agent-session", "New {name}", &[("name", self.name.as_str())])
        }
    }
}

/// The targets matching `search`, in menu order: what is running first, then
/// new chats, then new sessions.
pub(crate) fn visible_agent_targets<'a>(
    targets: &'a [AgentTarget],
    search: &str,
) -> Vec<&'a AgentTarget> {
    let query = search.trim().to_lowercase();
    let (running, new): (Vec<_>, Vec<_>) = targets
        .iter()
        .filter(|target| target.matches(&query))
        .partition(|target| target.existing);
    let (chats, sessions): (Vec<_>, Vec<_>) = new.into_iter().partition(|target| target.starts_chat());
    running.into_iter().chain(chats).chain(sessions).collect()
}

/// The chosen target when the menu opens: the session last chosen, else the
/// most recently active one, else the agent last started, else the first.
pub(crate) fn default_agent_target(
    targets: &[AgentTarget],
    settings: &crate::setup::UiSettings,
) -> Option<String> {
    let listed = |key: &&String| targets.iter().any(|target| target.key == **key);
    settings
        .diff_comment_terminal
        .as_ref()
        .filter(listed)
        .cloned()
        .or_else(|| targets.iter().find(|t| t.existing).map(|t| t.key.clone()))
        .or_else(|| settings.diff_comment_agent.as_ref().filter(listed).cloned())
        .or_else(|| targets.first().map(|t| t.key.clone()))
}

/// Remember a choice for the next comment or batch of notes.
pub(crate) fn remember_agent_target(key: &str) {
    let mut settings = crate::setup::UiSettings::load();
    if key.starts_with("new:") || crate::workspace::line_comments::new_chat_of(key).is_some() {
        settings.diff_comment_agent = Some(key.to_string());
    } else {
        settings.diff_comment_terminal = Some(key.to_string());
    }
    settings.save();
}

/// A target's artwork, or the terminal glyph when it has none.
pub(crate) fn agent_target_image(
    target: Option<&AgentTarget>,
    theme: &Theme,
    size: f32,
) -> Box<dyn Element> {
    let source = match target.and_then(|t| t.image.as_ref()) {
        Some(crate::workspace::AgentImage::Bundled(path)) => Some(AssetSource::Bundled { path }),
        Some(crate::workspace::AgentImage::File(path)) => {
            Some(AssetSource::LocalFile { path: path.clone() })
        }
        None => None,
    };
    let icon = match source {
        Some(source) => Image::new(source, CacheOption::BySize).contain().finish(),
        None if target.is_some() => render_icon(AppIcon::Terminal, theme.sub_text(), size),
        None => render_icon(AppIcon::Agent, theme.sub_text(), size),
    };
    ConstrainedBox::new(icon)
        .with_width(size)
        .with_height(size)
        .finish()
}

/// Everything the session-aware agent menu needs.
pub(crate) struct AgentTargetMenuProps<'a> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub scroll: &'a ClippedScrollStateHandle,
    pub search_editor: &'a warpui::ViewHandle<crate::workspace::InputEditor>,
    pub search: &'a str,
    pub targets: &'a [AgentTarget],
    pub selected: Option<&'a str>,
    /// The row the arrow keys are on, for menus that take keys.
    pub active: Option<usize>,
    pub pick: Rc<dyn Fn(&mut EventContext, String)>,
    pub clear_search: Rc<dyn Fn(&mut EventContext)>,
}

/// The agent menu with sessions: the prompt screen's menu (search field,
/// captions, rows with artwork) listing the sessions running in this
/// workspace, then the installed agents that would start a new one.
pub(crate) fn render_agent_target_menu(props: AgentTargetMenuProps<'_>) -> Box<dyn Element> {
    let AgentTargetMenuProps {
        theme,
        ui,
        states,
        scroll,
        search_editor,
        search,
        targets,
        selected,
        active,
        pick,
        clear_search,
    } = props;
    let visible = visible_agent_targets(targets, search);
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    if visible.is_empty() {
        col = col.with_child(menu_caption(
            theme,
            ui,
            if targets.is_empty() {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.no-agents-found-in-this-workspace", "No agents found in this workspace"))
            } else {
                crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.no-matching-agents", "No matching agents"))
            },
        ));
    }
    let mut running_caption = true;
    let mut chat_caption = true;
    let mut new_caption = true;
    for (index, target) in visible.into_iter().enumerate() {
        if target.existing && running_caption {
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.running-in-this-workspace", "RUNNING IN THIS WORKSPACE")));
            running_caption = false;
        }
        if target.starts_chat() && chat_caption {
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.start-a-new-chat", "START A NEW CHAT")));
            chat_caption = false;
        }
        if !target.existing && !target.starts_chat() && new_caption {
            col = col.with_child(menu_caption(theme, ui, &crate::i18n::translate("workspace.project_prompt.start-a-new-session", "START A NEW SESSION")));
            new_caption = false;
        }
        let key = target.key.clone();
        let pick = pick.clone();
        col = col.with_child(picker_agent_row(
            theme,
            ui,
            mouse_state(states, format!("agent_target_{}", target.key)),
            agent_target_image(Some(target), theme, 16.0),
            target.title.clone(),
            // A session titled after its agent needs no second "Codex" line.
            target
                .existing
                .then(|| target.detail.clone())
                .filter(|detail| *detail != target.title),
            None,
            true,
            selected == Some(target.key.as_str()),
            active == Some(index),
            Rc::new(move |event_ctx| pick(event_ctx, key.clone())),
        ));
    }
    let search = agent_search_field(theme, states, search_editor, search, clear_search);
    let contents = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(search)
        .with_child(menu_list(theme, scroll, col.finish(), 300.0))
        .finish();
    menu_card(theme, contents, 280.0)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_row<A: warpui::Action + Clone + 'static>(
    workspace_view_id: EntityId,
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    icon: AppIcon,
    label: &str,
    checked: bool,
    action: A,
) -> Box<dyn Element> {
    let label_owned = label.to_string();
    Hoverable::new(mouse_state(states, key), move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(8.0)
                .with_child(render_icon(icon, theme.main_text(), 13.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(label_owned.clone(), ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .soft_wrap(false)
                            .with_clip(ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(if checked {
                    render_icon(AppIcon::Check, theme.main_text(), 13.0)
                } else {
                    ConstrainedBox::new(warpui::elements::Empty::new().finish())
                        .with_width(13.0)
                        .finish()
                })
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(5.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(workspace_view_id, action.clone());
    })
    .finish()
}

#[cfg(test)]
mod agent_target_tests {
    use crate::workspace::*;

    fn target(key: &str, title: &str, existing: bool) -> AgentTarget {
        AgentTarget {
            key: key.into(),
            name: title.into(),
            title: title.into(),
            detail: if existing {
                "Claude Code".into()
            } else {
                "Start a new session".into()
            },
            agent: "claude".into(),
            existing,
            image: None,
        }
    }

    #[test]
    fn running_sessions_come_first_and_search_narrows() {
        let targets = [
            target("new:claude", "Claude Code", false),
            target("existing:a", "Fix login", true),
            target("new:codex", "Codex", false),
        ];
        let keys = |search| {
            visible_agent_targets(&targets, search)
                .iter()
                .map(|t| t.key.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(""), ["existing:a", "new:claude", "new:codex"]);
        assert_eq!(keys("codex"), ["new:codex"]);
        let with_chat = [target("new:codex", "Codex", false), target("new-chat:codex", "Codex", false)];
        let order: Vec<_> = visible_agent_targets(&with_chat, "").iter().map(|t| t.key.clone()).collect();
        assert_eq!(order, ["new-chat:codex", "new:codex"]);
        assert_eq!(with_chat[1].chip_label(), "New Codex chat");
        assert_eq!(
            target("new:codex", "Codex", false).chip_label(),
            "New Codex"
        );
        assert_eq!(
            target("existing:a", "Fix login", true).chip_label(),
            "Fix login"
        );
    }

    #[test]
    fn the_default_is_the_last_session_then_a_running_one_then_the_last_agent() {
        let targets = [
            target("existing:a", "A", true),
            target("existing:b", "B", true),
            target("new:codex", "Codex", false),
        ];
        let mut settings = crate::setup::UiSettings::default();
        assert_eq!(
            default_agent_target(&targets, &settings).as_deref(),
            Some("existing:a")
        );
        settings.diff_comment_terminal = Some("existing:b".into());
        assert_eq!(
            default_agent_target(&targets, &settings).as_deref(),
            Some("existing:b")
        );
        // A session that has ended falls back to one still running.
        settings.diff_comment_terminal = Some("existing:gone".into());
        assert_eq!(
            default_agent_target(&targets, &settings).as_deref(),
            Some("existing:a")
        );
        settings.diff_comment_agent = Some("new:codex".into());
        assert_eq!(
            default_agent_target(&targets[2..], &settings).as_deref(),
            Some("new:codex")
        );
    }
}
