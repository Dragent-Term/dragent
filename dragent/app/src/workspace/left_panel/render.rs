//! Sidebar setup-card and Scripts-section rendering (moved from `left_panel`).

use super::*;

// ────────────────────────────────────────────────────────────────────────────
// Render helpers

/// A status lane's heading inside a project: chevron, name and count.
/// Clicking folds or unfolds the lane.
pub(super) fn render_status_lane_header(
    ui: FamilyId,
    theme: &Theme,
    project_key: &str,
    lane: super::super::sidebar_order::StatusLane,
    count: usize,
    folded: bool,
    sidebar_mouse_states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    use super::super::sidebar_order::StatusLane;
    let theme = *theme;
    // The lane that asks for the person carries the accent.
    let label_color = if lane == StatusLane::NeedsYou {
        theme.accent
    } else {
        theme.sub_text()
    };
    let mouse = sidebar_mouse(
        sidebar_mouse_states,
        format!("status-lane-{project_key}-{}", lane.key()),
    );
    let project_key = project_key.to_string();
    Hoverable::new(mouse, move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(
                    if folded {
                        AppIcon::ChevronRight
                    } else {
                        AppIcon::ChevronDown
                    },
                    theme.disabled_text(),
                    9.0,
                ))
                .with_child(
                    Text::new(
                        lane.label().to_string(),
                        ui,
                        crate::theme::type_scale::small(),
                    )
                    .with_color(label_color)
                    .with_style(
                        warpui::fonts::Properties::default().weight(warpui::fonts::Weight::Medium),
                    )
                    .finish(),
                )
                .with_child(
                    Text::new(count.to_string(), ui, crate::theme::type_scale::small())
                        .with_color(theme.disabled_text())
                        .finish(),
                )
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.sidebar_row_hover()
        } else {
            ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .with_margin_top(2.0)
        // One tree level under the project heading.
        .with_margin_left(12.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action(LeftPanelAction::ToggleStatusLane {
            project_key: project_key.clone(),
            lane,
        });
    })
    .finish()
}

pub(super) fn with_opacity(color: ColorU, opacity: f32) -> ColorU {
    ColorU::new(
        color.r,
        color.g,
        color.b,
        (f32::from(color.a) * opacity).round() as u8,
    )
}

/// The sidebar setup-script card: one card for the active workspace's
/// `.dragent/workspace.json` scripts, with the decision that state
/// needs — review an untrusted script, run a trusted one, or see the
/// last failure. Dismissing remembers this exact content only.
pub(super) fn render_setup_card(
    props: &LeftPanelProps<'_>,
    card: &super::super::workspace_setup::SetupCardState,
) -> Box<dyn Element> {
    use super::super::workspace_setup::SetupCardState as Card;
    let theme = props.theme;
    let ui = props.ui_font;
    let view_id = props.workspace_view_id;
    // Not set up yet: a compact standing entry, not a full card.
    if let Card::NotSet { root } = card {
        let mouse = sidebar_mouse(props.sidebar_mouse_states, "setup-card-not-set".to_string());
        let click_root = root.clone();
        let row = Hoverable::new(mouse, move |state| {
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(AppIcon::Server, theme.accent, 13.0))
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.left_panel.setup-script", "Setup script"),
                            ui,
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.main_text())
                        .with_style(
                            warpui::fonts::Properties::default()
                                .weight(warpui::fonts::Weight::Semibold),
                        )
                        .finish(),
                    )
                    .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
                    .with_child(
                        Text::new(
                            crate::i18n::translate("workspace.left_panel.not-set-up", "Not set up"),
                            ui,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.sub_text())
                        .finish(),
                    )
                    .with_child(render_icon(AppIcon::ChevronRight, theme.sub_text(), 12.0))
                    .finish(),
            )
            .with_background_color(if state.is_hovered() {
                theme.surface_2()
            } else {
                theme.surface_1()
            })
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_padding_left(10.0)
            .with_padding_right(10.0)
            .with_padding_top(8.0)
            .with_padding_bottom(8.0)
            .finish()
        })
        .with_cursor(Cursor::PointingHand)
        .on_click(move |event_ctx, _app, _pos| {
            event_ctx.dispatch_typed_action_for(
                view_id,
                super::super::action::WorkspaceAction::ReviewSetup {
                    root: click_root.clone(),
                },
            );
        })
        .finish();
        return Container::new(row)
            .with_margin_left(8.0)
            .with_margin_right(8.0)
            .with_margin_top(6.0)
            .with_margin_bottom(8.0)
            .finish();
    }
    let hover = |key: &str| sidebar_mouse(props.sidebar_mouse_states, key.to_string());
    let action_button = |key: &str,
                         label: &str,
                         variant: crate::machine_ui::Variant,
                         action: super::super::action::WorkspaceAction| {
        crate::machine_ui::button(
            theme,
            ui,
            view_id,
            hover(key),
            None,
            label,
            variant,
            crate::machine_ui::Size::Xs,
            true,
            action,
        )
    };
    let steps = |count: usize| {
        if count == 1 {
            crate::i18n::translate("workspace.left_panel.step-one", "1 step")
        } else {
            crate::i18n::translate_fmt("workspace.left_panel.steps-other", "{count} steps", &[("count", &count.to_string())])
        }
    };
    let (body, buttons): (String, Vec<Box<dyn Element>>) = match card {
        // Handled by the compact-row early return above.
        Card::NotSet { .. } => (String::new(), Vec::new()),
        Card::Detected { root, setup, source_label } => {
            let shown = setup.lines().next().unwrap_or_default();
            let shown = if setup.lines().count() > 1 {
                format!("{shown} …")
            } else {
                shown.to_string()
            };
            (
                crate::i18n::translate_fmt("workspace.left_panel.detected-from", "Detected from {source}: {shown}", &[("source", source_label.as_str()), ("shown", shown.as_str())]),
                vec![
                    action_button("setup-card-review", &crate::i18n::translate("workspace.left_panel.use-this-setup", "Use this setup"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::ReviewSetup { root: root.clone() }),
                    action_button("setup-card-dismiss", &crate::i18n::translate("workspace.left_panel.dismiss", "Dismiss"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::DismissSetupCard { root: root.clone() }),
                ],
            )
        }
        Card::CreationAsk { root, init_steps, .. } => (
            crate::i18n::translate_fmt("workspace.left_panel.creation-ask", "New workspace: this project defines {steps} in .dragent/workspace.json. Run setup now, or skip it?", &[("steps", &steps(*init_steps))]),
            vec![
                action_button("setup-card-run", &crate::i18n::translate("workspace.left_panel.run-setup", "Run setup"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::RunSetup { root: root.clone() }),
                action_button("setup-card-dismiss", &crate::i18n::translate("workspace.left_panel.skip", "Skip"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::DismissSetupCard { root: root.clone() }),
            ],
        ),
        Card::NeedsReview { root, init_steps, .. } => (
            crate::i18n::translate_fmt("workspace.left_panel.needs-review", "This project defines {steps} in .dragent/workspace.json. Review them before they run in a new workspace.", &[("steps", &steps(*init_steps))]),
            vec![
                action_button("setup-card-review", &crate::i18n::translate("workspace.left_panel.review-setup", "Review setup"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::ReviewSetup { root: root.clone() }),
                action_button("setup-card-dismiss", &crate::i18n::translate("workspace.left_panel.dismiss", "Dismiss"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::DismissSetupCard { root: root.clone() }),
            ],
        ),
        Card::ReadyToRun { root, init_steps } => (
            crate::i18n::translate_fmt("workspace.left_panel.ready-to-run", "Trusted setup script ready — {steps} to prepare this workspace.", &[("steps", &steps(*init_steps))]),
            vec![action_button("setup-card-run", &crate::i18n::translate("workspace.left_panel.run-setup", "Run setup"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::RunSetup { root: root.clone() })],
        ),
        Card::Running { root } => (
            crate::i18n::translate("workspace.left_panel.running-setup", "Running setup…"),
            vec![action_button("setup-card-review", &crate::i18n::translate("workspace.left_panel.review-setup", "Review setup"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::ReviewSetup { root: root.clone() })],
        ),
        Card::Failed { root, init_steps, detail } => (
            crate::i18n::translate_fmt("workspace.left_panel.setup-failed", "Setup failed after {steps}: {detail}", &[("steps", &steps(*init_steps)), ("detail", detail.as_str())]),
            vec![
                action_button("setup-card-review", &crate::i18n::translate("workspace.left_panel.review-setup", "Review setup"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::ReviewSetup { root: root.clone() }),
                action_button("setup-card-run", &crate::i18n::translate("workspace.left_panel.run-again", "Run again"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::RunSetup { root: root.clone() }),
            ],
        ),
        Card::RemoteRecipeNotice { root, recipe, init_steps } => (
            if *init_steps > 0 {
                crate::i18n::translate_fmt("workspace.left_panel.remote-recipe-steps", "Environment recipe “{recipe}” runs in a terminal on this machine, with {steps} — it can't run automatically here.", &[("recipe", recipe.as_str()), ("steps", &steps(*init_steps))])
            } else {
                crate::i18n::translate_fmt("workspace.left_panel.remote-recipe", "Environment recipe “{recipe}” runs in a terminal on this machine — it can't run automatically here.", &[("recipe", recipe.as_str())])
            },
            vec![
                action_button("setup-card-review", &crate::i18n::translate("workspace.left_panel.review-setup", "Review setup"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::ReviewSetup { root: root.clone() }),
                action_button("setup-card-run", &crate::i18n::translate("workspace.left_panel.run-in-terminal", "Run in terminal"), crate::machine_ui::Variant::Primary, super::super::action::WorkspaceAction::RunSetup { root: root.clone() }),
                action_button("setup-card-dismiss", &crate::i18n::translate("workspace.left_panel.dismiss", "Dismiss"), crate::machine_ui::Variant::Secondary, super::super::action::WorkspaceAction::DismissSetupCard { root: root.clone() }),
            ],
        ),
    };
    let mut title = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_child(render_icon(AppIcon::Server, theme.accent, 13.0))
        .with_child(
            Text::new(
                crate::i18n::translate("workspace.left_panel.setup-script", "Setup script"),
                ui,
                crate::theme::type_scale::body(),
            )
            .with_color(theme.main_text())
            .with_style(
                warpui::fonts::Properties::default()
                    .weight(warpui::fonts::Weight::Semibold),
            )
            .finish(),
        );
    if let Some(tab_id) = props.setup_terminal {
        title = title
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(crate::machine_ui::button(
                theme,
                ui,
                view_id,
                hover("setup-card-terminal"),
                Some(AppIcon::Terminal),
                "",
                crate::machine_ui::Variant::Ghost,
                crate::machine_ui::Size::Xs,
                true,
                super::super::action::WorkspaceAction::SelectTab { tab_id },
            ));
    }
    let mut column = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(6.0)
        .with_child(title.finish())
        .with_child(
            Text::new(body, ui, crate::theme::type_scale::small())
                .with_color(theme.sub_text())
                .finish(),
        );
    if !buttons.is_empty() {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0);
        for button in buttons {
            row = row.with_child(button);
        }
        column = column.with_child(row.finish());
    }
    Container::new(column.finish())
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(10.0)
        .with_padding_bottom(10.0)
        .with_margin_left(8.0)
        .with_margin_right(8.0)
        .with_margin_top(8.0)
        .with_margin_bottom(4.0)
        .finish()
}

/// The active workspace's named launch profiles as start/stop rows
/// (the sidebar Scripts section, under the setup card).
pub(super) fn render_launch_profiles(props: &LeftPanelProps<'_>) -> Box<dyn Element> {
    let theme = props.theme;
    let ui = props.ui_font;
    let view_id = props.workspace_view_id;
    let collapsed = props.scripts_collapsed;
    let theme_owned = *theme;
    let header = Hoverable::new(
        sidebar_mouse(props.sidebar_mouse_states, "scripts-toggle"),
        move |state| {
            let ink = if state.is_hovered() {
                theme_owned.main_text()
            } else {
                theme_owned.sub_text()
            };
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(4.0)
                .with_child(render_icon(
                    if collapsed {
                        AppIcon::ChevronRight
                    } else {
                        AppIcon::ChevronDown
                    },
                    ink,
                    11.0,
                ))
                .with_child(
                    Text::new(
                        "SCRIPTS".to_string(),
                        ui,
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(ink)
                    .with_style(
                        warpui::fonts::Properties::default()
                            .weight(warpui::fonts::Weight::Semibold),
                    )
                    .finish(),
                )
                .finish()
        },
    )
    .with_cursor(warpui_core::platform::Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(
            view_id,
            super::super::action::WorkspaceAction::ToggleScripts,
        );
    })
    .finish();
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(4.0)
        .with_child(header);
    if collapsed {
        return scripts_card(theme, col.finish());
    }
    for profile in props.launch_profiles {
        let (label, variant, action) = if profile.running {
            (
                "Stop",
                crate::machine_ui::Variant::Secondary,
                super::super::action::WorkspaceAction::StopLaunchProfile {
                    root: profile.root.clone(),
                    profile: profile.name.clone(),
                },
            )
        } else {
            (
                "Start",
                crate::machine_ui::Variant::Primary,
                super::super::action::WorkspaceAction::StartLaunchProfile {
                    root: profile.root.clone(),
                    profile: profile.name.clone(),
                },
            )
        };
        col = col.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(AppIcon::Server, theme.sub_text(), 12.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(profile.name.clone(), ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .soft_wrap(false)
                            .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(crate::machine_ui::button(
                    theme,
                    ui,
                    view_id,
                    sidebar_mouse(
                        props.sidebar_mouse_states,
                        format!("launch-profile-{}-{label}", profile.name),
                    ),
                    None,
                    if profile.running { crate::i18n::intern_label(crate::i18n::translate("workspace.common.stop", "Stop")) } else { crate::i18n::intern_label(crate::i18n::translate("workspace.left_panel.start", "Start")) },
                    variant,
                    crate::machine_ui::Size::Xs,
                    true,
                    action,
                ))
                .finish(),
        );
    }
    // Named actions share the Scripts section: run/stop like profiles,
    // plus a preview button when the action names a page.
    for action in props.project_actions {
        use super::super::workspace_setup::ProjectActionState as ActionState;
        let (label, variant, run_action) = if action.running {
            (
                "Stop",
                crate::machine_ui::Variant::Secondary,
                super::super::action::WorkspaceAction::StopProjectAction {
                    root: action.root.clone(),
                    id: action.id.clone(),
                },
            )
        } else {
            (
                "Run",
                crate::machine_ui::Variant::Primary,
                super::super::action::WorkspaceAction::RunProjectAction {
                    root: action.root.clone(),
                    id: action.id.clone(),
                },
            )
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(
                project_action_icon(&action.icon),
                theme.sub_text(),
                12.0,
            ))
            .with_child(
                Expanded::new(
                    1.0,
                    Text::new(action.name.clone(), ui, crate::theme::type_scale::body())
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
                        .finish(),
                )
                .finish(),
            );
        // Live run state: a spinner while the command runs; the last
        // exit mark once finished (its tab stays open, so Run below
        // re-runs in that same tab).
        match action.state {
            ActionState::Running => {
                row = row.with_child(crate::icons::render_spinner(
                    props.script_spin_frame,
                    theme.accent,
                    12.0,
                ));
            }
            ActionState::Finished { exit_code: Some(0) } => {
                row = row.with_child(render_icon(AppIcon::CircleCheck, theme.ui_green(), 12.0));
            }
            ActionState::Finished {
                exit_code: Some(code),
            } => {
                row = row
                    .with_child(render_icon(AppIcon::CircleX, theme.ui_red(), 12.0))
                    .with_child(
                        Text::new(
                            crate::i18n::translate_fmt("workspace.left_panel.exit-code", "exit {code}", &[("code", &code.to_string())]),
                            ui,
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.ui_red())
                        .finish(),
                    );
            }
            ActionState::Finished { exit_code: None } => {
                row = row
                    .with_child(render_icon(AppIcon::CircleX, theme.ui_red(), 12.0))
                    .with_child(
                        Text::new(crate::i18n::translate("workspace.left_panel.failed", "Failed"), ui, crate::theme::type_scale::small())
                            .with_color(theme.ui_red())
                            .finish(),
                    );
            }
            ActionState::Idle => {}
        }
        if let Some(tab_id) = action.terminal {
            row = row.with_child(crate::machine_ui::button(
                theme,
                ui,
                view_id,
                sidebar_mouse(
                    props.sidebar_mouse_states,
                    format!("project-action-terminal-{}", action.id),
                ),
                Some(AppIcon::Terminal),
                "",
                crate::machine_ui::Variant::Ghost,
                crate::machine_ui::Size::Xs,
                true,
                super::super::action::WorkspaceAction::SelectTab { tab_id },
            ));
        }
        if action.preview_url.is_some() {
            row = row.with_child(crate::machine_ui::button(
                theme,
                ui,
                view_id,
                sidebar_mouse(
                    props.sidebar_mouse_states,
                    format!("project-action-preview-{}", action.id),
                ),
                Some(AppIcon::Globe),
                "",
                crate::machine_ui::Variant::Ghost,
                crate::machine_ui::Size::Xs,
                true,
                super::super::action::WorkspaceAction::OpenProjectActionPreview {
                    root: action.root.clone(),
                    id: action.id.clone(),
                },
            ));
        }
        row = row.with_child(crate::machine_ui::button(
            theme,
            ui,
            view_id,
            sidebar_mouse(
                props.sidebar_mouse_states,
                format!("project-action-{}-{label}", action.id),
            ),
            None,
            if action.running { crate::i18n::intern_label(crate::i18n::translate("workspace.common.stop", "Stop")) } else { crate::i18n::intern_label(crate::i18n::translate("workspace.left_panel.run", "Run")) },
            variant,
            crate::machine_ui::Size::Xs,
            true,
            run_action,
        ));
        col = col.with_child(row.finish());
    }
    // No saved profiles/actions yet: offer the project's own dev
    // script, saved as the `dev` action on click and then run.
    if let Some(suggestion) = props.dev_script_fallback {
        col = col.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(
                    project_action_icon("play"),
                    theme.sub_text(),
                    12.0,
                ))
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(crate::i18n::translate("workspace.left_panel.run-dev", "Run dev"), ui, crate::theme::type_scale::body())
                            .with_color(theme.main_text())
                            .soft_wrap(false)
                            .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
                            .finish(),
                    )
                    .finish(),
                )
                .with_child(crate::machine_ui::button(
                    theme,
                    ui,
                    view_id,
                    sidebar_mouse(props.sidebar_mouse_states, "dev-script-fallback-run"),
                    None,
                    &crate::i18n::translate("workspace.left_panel.run", "Run"),
                    crate::machine_ui::Variant::Primary,
                    crate::machine_ui::Size::Xs,
                    true,
                    super::super::action::WorkspaceAction::RunSuggestedDevScript {
                        root: suggestion.root.clone(),
                        command: suggestion.command.clone(),
                    },
                ))
                .finish(),
        );
    }
    // Add a script of your own: opens the project's action form in
    // Settings → Projects, with the new-action form already open.
    if let Some(root) = props.scripts_root {
        col = col.with_child(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(render_icon(AppIcon::Plus, theme.sub_text(), 12.0))
                .with_child(
                    Expanded::new(
                        1.0,
                        Text::new(
                            crate::i18n::translate("workspace.left_panel.add-script", "Add script"),
                            ui,
                            crate::theme::type_scale::body(),
                        )
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .with_clip(warpui_core::text_layout::ClipConfig::ellipsis())
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(crate::machine_ui::button(
                    theme,
                    ui,
                    view_id,
                    sidebar_mouse(props.sidebar_mouse_states, "project-action-add"),
                    Some(AppIcon::Plus),
                    &crate::i18n::translate("workspace.left_panel.add", "Add"),
                    crate::machine_ui::Variant::Ghost,
                    crate::machine_ui::Size::Xs,
                    true,
                    super::super::action::WorkspaceAction::OpenNewProjectAction {
                        root: root.to_path_buf(),
                    },
                ))
                .finish(),
        );
    }
    // A dismissed setup card can be brought back from here.
    if props.setup_card.is_none() {
        if let Some(root) = props.scripts_root {
            col = col.with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(6.0)
                    .with_child(render_icon(AppIcon::Server, theme.sub_text(), 12.0))
                    .with_child(
                        Expanded::new(
                            1.0,
                            Text::new(
                                crate::i18n::translate("workspace.left_panel.setup-script", "Setup script"),
                                ui,
                                crate::theme::type_scale::body(),
                            )
                            .with_color(theme.sub_text())
                            .soft_wrap(false)
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_child(crate::machine_ui::button(
                        theme,
                        ui,
                        view_id,
                        sidebar_mouse(props.sidebar_mouse_states, "setup-card-restore"),
                        None,
                        &crate::i18n::translate("teams.details.show", "Show"),
                        crate::machine_ui::Variant::Ghost,
                        crate::machine_ui::Size::Xs,
                        true,
                        super::super::action::WorkspaceAction::RestoreSetupCard {
                            root: root.to_path_buf(),
                        },
                    ))
                    .finish(),
            );
        }
    }
    scripts_card(theme, col.finish())
}

/// The Scripts section as a card, like the setup card above it.
fn scripts_card(theme: &Theme, content: Box<dyn Element>) -> Box<dyn Element> {
    Container::new(content)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(8.0)
        .with_padding_bottom(10.0)
        .with_margin_left(8.0)
        .with_margin_right(8.0)
        .with_margin_top(6.0)
        .with_margin_bottom(8.0)
        .finish()
}

/// The glyph for a named action's config icon name.
fn project_action_icon(icon: &str) -> AppIcon {
    match icon {
        "test" => AppIcon::CircleCheck,
        "lint" => AppIcon::Check,
        "configure" => AppIcon::Sliders,
        "build" => AppIcon::Code,
        "debug" => AppIcon::Terminal,
        _ => AppIcon::Play,
    }
}
