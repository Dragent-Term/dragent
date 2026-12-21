use super::*;

/// The agent menu: a search field over the installed agents (Dragent is
/// always there), then the catalog the user can install.
/// The effort slider at the agent menu's foot: centred accent level
/// name, reset-to-default arrow, and a stepped pill track.
pub(super) fn prompt_effort_slider(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    view_id: EntityId,
    stops: &[String],
    current: Option<&str>,
) -> Box<dyn Element> {
    use warpui::elements::Stack;
    let theme_owned = *theme;
    let want = current.unwrap_or("");
    let at = stops.iter().position(|level| level == want).unwrap_or(0);
    let label = crate::workspace::agent_launch_picker::effort_stop_label(&stops[at]);
    let count = stops.len();
    let can_reset = current.is_some();

    let reset = Hoverable::new(mouse_state(states, "prompt_effort_reset"), move |state| {
        Container::new(render_icon(
            AppIcon::RotateCcw,
            if !can_reset {
                theme_owned.disabled_text()
            } else if state.is_hovered() {
                theme_owned.main_text()
            } else {
                theme_owned.sub_text()
            },
            13.0,
        ))
        .with_padding_left(5.0)
        .with_padding_right(5.0)
        .with_padding_top(5.0)
        .with_padding_bottom(5.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ResetPromptEffort);
    })
    .finish();

    const TRACK_H: f32 = 28.0;
    let corner = |left: bool, right: bool| {
        let mut corners =
            CornerRadius::with_left(Radius::Pixels(if left { TRACK_H / 2.0 } else { 0.0 }));
        corners.merge(CornerRadius::with_right(Radius::Pixels(if right {
            TRACK_H / 2.0
        } else {
            0.0
        })));
        corners
    };
    let filled = Expanded::new(
        at as f32 + 0.5,
        Container::new(
            ConstrainedBox::new(warpui::elements::Empty::new().finish())
                .with_height(TRACK_H)
                .finish(),
        )
        .with_background_color(theme.accent)
        .with_corner_radius(corner(true, at + 1 == count))
        .finish(),
    )
    .finish();
    let empty = Expanded::new(
        (count - 1 - at) as f32 + 0.5,
        Container::new(
            ConstrainedBox::new(warpui::elements::Empty::new().finish())
                .with_height(TRACK_H)
                .finish(),
        )
        .with_background_color(theme.slider_track())
        .with_corner_radius(corner(at == 0, true))
        .finish(),
    )
    .finish();
    let pill = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_main_axis_size(MainAxisSize::Max)
        .with_child(filled)
        .with_child(empty)
        .finish();

    let mut stops_row = Flex::row().with_cross_axis_alignment(CrossAxisAlignment::Center);
    for index in 0..count {
        let mark: Box<dyn Element> = if at == index {
            Container::new(
                ConstrainedBox::new(warpui::elements::Empty::new().finish())
                    .with_width(30.0)
                    .with_height(30.0)
                    .finish(),
            )
            .with_background_color(theme.control_knob())
            // A faint ring keeps the white knob visible on light surfaces.
            .with_border(Border::all(1.0).with_border_color(theme.outline()))
            .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
            .finish()
        } else {
            let dot = if index < at {
                {
                    let k = theme.control_knob();
                    ColorU::new(k.r, k.g, k.b, 190)
                }
            } else {
                theme.disabled_text()
            };
            Container::new(
                ConstrainedBox::new(warpui::elements::Empty::new().finish())
                    .with_width(4.0)
                    .with_height(4.0)
                    .finish(),
            )
            .with_background_color(dot)
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
            .finish()
        };
        stops_row = stops_row.with_child(
            Expanded::new(
                1.0,
                ConstrainedBox::new(Align::new(mark).finish())
                    .with_height(TRACK_H)
                    .finish(),
            )
            .finish(),
        );
    }
    let stops_row = SavePosition::new(stops_row.finish(), "prompt-effort-track").finish();
    let track = Stack::new().with_child(pill).with_child(stops_row).finish();
    let pointer = move |event_ctx: &mut EventContext,
                        _: &warpui::AppContext,
                        position: warpui::geometry::vector::Vector2F| {
        event_ctx.dispatch_typed_action_for(
            view_id,
            WorkspaceAction::PromptEffortPointer { x: position.x() },
        );
        DispatchEventResult::StopPropagation
    };
    let track = EventHandler::new(track)
        .on_left_mouse_down(pointer.clone())
        .on_mouse_dragged(pointer)
        .finish();

    Container::new(
        Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_child(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_main_axis_size(MainAxisSize::Max)
                    .with_child(
                        ConstrainedBox::new(warpui::elements::Empty::new().finish())
                            .with_width(26.0)
                            .with_height(26.0)
                            .finish(),
                    )
                    .with_child(
                        Expanded::new(
                            1.0,
                            Align::new(
                                Text::new(label, ui, crate::theme::type_scale::heading())
                                    .with_color(theme.accent)
                                    .with_style(Properties::default().weight(Weight::Semibold))
                                    .finish(),
                            )
                            .finish(),
                        )
                        .finish(),
                    )
                    .with_child(reset)
                    .finish(),
            )
            .with_child(
                Container::new(track)
                    .with_padding_left(14.0)
                    .with_padding_right(14.0)
                    .with_padding_top(6.0)
                    .with_padding_bottom(7.0)
                    .finish(),
            )
            .finish(),
    )
    .with_margin_top(4.0)
    .finish()
}

pub(crate) fn render_agent_menu(props: AgentMenuProps<'_>) -> Box<dyn Element> {
    let AgentMenuProps {
        theme,
        ui,
        states,
        scroll,
        search_editor,
        search,
        selected,
        installed,
        checking,
        installed_only,
        with_dragent,
        pick,
        clear_search,
        view_id,
        agent,
        accounts,
        selected_account,
        models,
        selected_model,
        favorites,
        effort_stops,
        current_effort,
        mode_chat,
        strip_scroll,
        close_on_model,
    } = props;
    let query = search.trim().to_lowercase();
    let matches_query =
        |listed: PromptAgent| query.is_empty() || listed.label().to_lowercase().contains(&query);
    // Disabled agents (Settings → Agent → General) stay out of the menu.
    let autonomy = crate::settings::AppSettings::global().agent.clone();
    let enabled = |listed: PromptAgent| !autonomy.is_agent_disabled(listed.command_key());
    let installed_rows: Vec<PromptAgent> = PromptAgent::ALL
        .into_iter()
        .filter(|listed| {
            (if *listed == PromptAgent::Dragent {
                with_dragent
            } else {
                installed.contains(listed)
            }) && enabled(*listed)
                && matches_query(*listed)
        })
        .collect();
    let missing_rows: Vec<PromptAgent> = PromptAgent::ALL
        .into_iter()
        .filter(|listed| {
            !installed_only
                && *listed != PromptAgent::Dragent
                && !installed.contains(listed)
                && enabled(*listed)
                && matches_query(*listed)
        })
        .collect();
    // Left pane: the agents as a strip of icon tiles (installed first, the
    // catalog dimmed below a rule). Middle pane: the picked agent's models.
    let mut agent_strip = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(4.0);
    let any_agents = !installed_rows.is_empty() || !missing_rows.is_empty();
    for listed in installed_rows {
        agent_strip = agent_strip.with_child(agent_tile(
            theme,
            ui,
            states,
            listed,
            Some(listed) == selected,
            true,
            pick.clone(),
        ));
    }
    // The catalog (agents not installed yet) only joins the strip while
    // searching, so the strip stays as short as the agents you have.
    if !missing_rows.is_empty() && !query.is_empty() {
        agent_strip = agent_strip.with_child(
            Container::new(
                ConstrainedBox::new(Empty::new().finish())
                    .with_width(20.0)
                    .with_height(1.0)
                    .finish(),
            )
            .with_background_color(theme.outline())
            .with_margin_top(2.0)
            .with_margin_bottom(2.0)
            .finish(),
        );
        for listed in missing_rows {
            agent_strip = agent_strip.with_child(agent_tile(
                theme,
                ui,
                states,
                listed,
                false,
                false,
                pick.clone(),
            ));
        }
    }
    let _ = checking;
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0);
    if !any_agents {
        col = col.with_child(menu_caption(theme, ui, "No matching agents"));
    } else if models.is_empty() {
        col = col.with_child(menu_caption(theme, ui, "This agent picks its own model"));
    }

    // Models for the picked agent: default first, then its catalog,
    // favorites floated to the top (the caller already search-filtered
    // and sorted them).
    if !models.is_empty() {
        let favorite_key = agent.command_key();
        let query_empty = query.is_empty();
        for (index, (model_id, label)) in models.iter().enumerate() {
            let is_selected = model_id.as_deref() == selected_model
                || (model_id.is_none() && selected_model.is_none());
            let favorited = model_id.as_ref().is_some_and(|id| {
                favorites
                    .iter()
                    .any(|fav| fav.agent == favorite_key && &fav.model == id)
            });
            let theme_owned = *theme;
            let label_owned = label.clone();
            let id_owned = model_id.clone();
            let star_data = model_id.as_ref().map(|id| {
                (
                    mouse_state(states, &format!("prompt_model_star_{id}")),
                    crate::settings::AgentModelFavorite {
                        agent: favorite_key.to_string(),
                        model: id.clone(),
                        label: label.clone(),
                    },
                )
            });
            let row_mouse = mouse_state(states, &format!("prompt_model_{index}"));
            col = col.with_child(
                Hoverable::new(row_mouse, move |state| {
                    let theme = theme_owned;
                    let mut line = Flex::row()
                        .with_cross_axis_alignment(CrossAxisAlignment::Center)
                        .with_main_axis_size(MainAxisSize::Max)
                        .with_spacing(6.0)
                        .with_child(
                            Expanded::new(
                                1.0,
                                Text::new(
                                    label_owned.clone(),
                                    ui,
                                    crate::theme::type_scale::body(),
                                )
                                .with_color(theme.main_text())
                                .with_style(Properties::default().weight(if is_selected {
                                    Weight::Semibold
                                } else {
                                    Weight::Normal
                                }))
                                .soft_wrap(false)
                                .with_clip(ClipConfig::ellipsis())
                                .finish(),
                            )
                            .finish(),
                        );
                    if query_empty && index < 9 {
                        line = line.with_child(
                            Container::new(
                                Text::new(
                                    format!(
                                        "{}{}",
                                        if cfg!(target_os = "macos") {
                                            "⌘"
                                        } else {
                                            "Ctrl "
                                        },
                                        index + 1
                                    ),
                                    ui,
                                    crate::theme::type_scale::caption(),
                                )
                                .with_color(theme.sub_text())
                                .finish(),
                            )
                            .with_background_color(theme.surface_2())
                            .with_padding_left(3.0)
                            .with_padding_right(3.0)
                            .with_padding_top(1.0)
                            .with_padding_bottom(1.0)
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(3.0)))
                            .finish(),
                        );
                    }
                    if let Some((star_mouse, favorite)) = &star_data {
                        let star_mouse = star_mouse.clone();
                        let favorite = favorite.clone();
                        let star = EventHandler::new(
                            Hoverable::new(star_mouse, move |state| {
                                ConstrainedBox::new(
                                    Align::new(render_icon(
                                        if favorited {
                                            AppIcon::Asset("icons/star-filled.svg")
                                        } else {
                                            AppIcon::Star
                                        },
                                        if favorited {
                                            theme.ui_yellow()
                                        } else if state.is_hovered() {
                                            theme.main_text()
                                        } else {
                                            theme.disabled_text()
                                        },
                                        13.0,
                                    ))
                                    .finish(),
                                )
                                .with_width(24.0)
                                .with_height(22.0)
                                .finish()
                            })
                            .with_cursor(Cursor::PointingHand)
                            .finish(),
                        )
                        .on_left_mouse_down(move |event_ctx, _app, _pos| {
                            event_ctx.dispatch_typed_action_for(
                                view_id,
                                WorkspaceAction::TogglePromptModelFavorite {
                                    favorite: favorite.clone(),
                                },
                            );
                            DispatchEventResult::StopPropagation
                        })
                        .finish();
                        line = line.with_child(star);
                    }
                    line = line.with_child(
                        ConstrainedBox::new(if is_selected {
                            render_icon(AppIcon::Check, theme.main_text(), 13.0)
                        } else {
                            Empty::new().finish()
                        })
                        .with_width(18.0)
                        .finish(),
                    );
                    Container::new(line.finish())
                        .with_padding_left(10.0)
                        .with_padding_right(6.0)
                        .with_padding_top(5.0)
                        .with_padding_bottom(5.0)
                        .with_background_color(if is_selected {
                            theme.surface_2()
                        } else if state.is_hovered() {
                            theme.surface_1()
                        } else {
                            ColorU::transparent_black()
                        })
                        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
                        .finish()
                })
                .with_cursor(Cursor::PointingHand)
                .on_click(move |event_ctx, _app, _pos| {
                    event_ctx.dispatch_typed_action_for(
                        view_id,
                        WorkspaceAction::SetPromptModel {
                            model: id_owned.clone(),
                        },
                    );
                    if close_on_model {
                        event_ctx
                            .dispatch_typed_action_for(view_id, WorkspaceAction::ClosePromptMenus);
                    }
                })
                .finish(),
            );
        }
    }

    // Right pane, first section: the agent's accounts, when there is a
    // choice beyond the system login.
    let accounts_section: Option<Box<dyn Element>> = (accounts.len() > 1).then(|| {
        let mut list = Flex::column()
            .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
            .with_spacing(2.0)
            .with_child(menu_caption(theme, ui, "ACCOUNT"));
        for account in accounts {
            let is_selected = account.selection == *selected_account
                || (matches!(
                    selected_account,
                    dragent_host::agent_accounts::Selection::Inherit
                ) && matches!(
                    account.selection,
                    dragent_host::agent_accounts::Selection::System
                ));
            list = list.with_child(account_row(
                theme,
                ui,
                states,
                view_id,
                &account.label,
                account.accent,
                account.selection.clone(),
                is_selected,
            ));
        }
        list.finish()
    });

    // Mode row: how the prompt starts — in the agent's chat or terminal.
    let mode_row: Box<dyn Element> = Container::new(
        Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(10.0)
            .with_child(
                Text::new("Mode", ui, crate::theme::type_scale::body())
                    .with_color(theme.sub_text())
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
            )
            .with_child(Expanded::new(1.0, Empty::new().finish()).finish())
            .with_child(crate::machine_ui::segmented(
                theme,
                ui,
                view_id,
                vec![
                    crate::machine_ui::Segment {
                        hover: mouse_state(states, "prompt_mode_terminal"),
                        icon: None,
                        label: "Terminal".to_string(),
                        selected: !mode_chat,
                        action: WorkspaceAction::SetPromptModeChat { chat: false },
                    },
                    crate::machine_ui::Segment {
                        hover: mouse_state(states, "prompt_mode_chat"),
                        icon: None,
                        label: "Chat".to_string(),
                        selected: mode_chat,
                        action: WorkspaceAction::SetPromptModeChat { chat: true },
                    },
                ],
                false,
            ))
            .finish(),
    )
    .with_padding_left(10.0)
    .with_padding_right(10.0)
    .with_padding_top(8.0)
    .with_padding_bottom(8.0)
    .finish();

    let mut right = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(6.0);
    let mut sections: Vec<Box<dyn Element>> = Vec::new();
    if let Some(accounts) = accounts_section {
        sections.push(accounts);
    }
    if effort_stops.len() > 1 {
        sections.push(
            Flex::column()
                .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
                .with_child(menu_caption(theme, ui, "EFFORT"))
                .with_child(prompt_effort_slider(
                    theme,
                    ui,
                    states,
                    view_id,
                    effort_stops,
                    current_effort,
                ))
                .finish(),
        );
    }
    sections.push(mode_row);
    let count = sections.len();
    for (index, section) in sections.into_iter().enumerate() {
        right = right.with_child(section);
        if index + 1 < count {
            right = right.with_child(
                Container::new(Empty::new().finish())
                    .with_border(Border::top(1.0).with_border_color(theme.outline()))
                    .finish(),
            );
        }
    }

    let pane = |child: Box<dyn Element>| -> Box<dyn Element> {
        Container::new(child)
            .with_background_color(theme.menu_pane())
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
            .with_uniform_padding(4.0)
            .finish()
    };
    let body = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_spacing(6.0)
        .with_child(
            ConstrainedBox::new(menu_list(theme, strip_scroll, agent_strip.finish(), 300.0))
                .with_width(44.0)
                .finish(),
        )
        .with_child(
            Expanded::new(1.0, pane(menu_list(theme, scroll, col.finish(), 300.0))).finish(),
        )
        .with_child(
            ConstrainedBox::new(pane(right.finish()))
                .with_width(236.0)
                .finish(),
        )
        .finish();

    let search = agent_search_field(theme, states, search_editor, search, clear_search);
    let contents = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(search)
        .with_child(body)
        .finish();
    menu_card(theme, contents, 640.0)
}

/// One agent in the picker's left strip: its artwork on a rounded tile,
/// lifted when chosen or hovered, dimmed when not installed; the name
/// shows as a tooltip.
pub(super) fn agent_tile(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    agent: PromptAgent,
    checked: bool,
    installed: bool,
    pick: AgentPick,
) -> Box<dyn Element> {
    let key = format!("prompt_agent_tile_{agent:?}");
    let mouse = mouse_state(states, &key);
    let hovered = mouse.lock().ok().is_some_and(|state| state.is_hovered());
    let theme_owned = *theme;
    let tile = Hoverable::new(mouse, move |state| {
        let theme = theme_owned;
        Container::new(
            ConstrainedBox::new(
                Align::new(agent_image(
                    agent,
                    &theme,
                    20.0,
                    if installed { 1.0 } else { 0.45 },
                ))
                .finish(),
            )
            .with_width(36.0)
            .with_height(36.0)
            .finish(),
        )
        .with_background_color(if checked || state.is_hovered() {
            theme.menu_pane()
        } else {
            ColorU::transparent_black()
        })
        .with_border(Border::all(1.0).with_border_color(if checked {
            theme.outline()
        } else {
            ColorU::transparent_black()
        }))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(9.0)))
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| pick(event_ctx, agent, installed))
    .finish();
    let label = if installed {
        agent.label().to_string()
    } else {
        format!("{} · not installed", agent.label())
    };
    crate::machine_ui::with_tooltip(theme, ui, tile, hovered, &label)
}

/// One account in the picker's right pane: its colour dot (muted for the
/// system login), its name, and a check when it is the one in use.
#[allow(clippy::too_many_arguments)]
pub(super) fn account_row(
    theme: &Theme,
    ui: FamilyId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    view_id: EntityId,
    label: &str,
    accent: Option<ColorU>,
    selection: dragent_host::agent_accounts::Selection,
    is_selected: bool,
) -> Box<dyn Element> {
    let theme_owned = *theme;
    let label_owned = label.to_string();
    let dot_color = accent.unwrap_or(theme.sub_text());
    Hoverable::new(
        mouse_state(states, &format!("prompt_account_row_{label}")),
        move |state| {
            let theme = theme_owned;
            Container::new(
                Flex::row()
                    .with_cross_axis_alignment(CrossAxisAlignment::Center)
                    .with_spacing(8.0)
                    .with_child(
                        Container::new(
                            ConstrainedBox::new(Empty::new().finish())
                                .with_width(8.0)
                                .with_height(8.0)
                                .finish(),
                        )
                        .with_background_color(dot_color)
                        .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
                        .finish(),
                    )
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
                    .with_child(
                        ConstrainedBox::new(if is_selected {
                            render_icon(AppIcon::Check, theme.main_text(), 13.0)
                        } else {
                            Empty::new().finish()
                        })
                        .with_width(16.0)
                        .finish(),
                    )
                    .finish(),
            )
            .with_padding_left(10.0)
            .with_padding_right(6.0)
            .with_padding_top(6.0)
            .with_padding_bottom(6.0)
            .with_background_color(if is_selected {
                theme.surface_2()
            } else if state.is_hovered() {
                theme.surface_2()
            } else {
                ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .finish()
        },
    )
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            view_id,
            WorkspaceAction::SetPromptAgentAccount {
                account: selection.clone(),
            },
        );
    })
    .finish()
}

/// The search field the agent menus open with. Settings-sidebar style:
/// search icon + centered editor with an inline clear button.
/// `shared_input` keeps the caret and the text on one vertical midpoint.
pub(crate) fn agent_search_field(
    theme: &Theme,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    search_editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    search: &str,
    clear_search: Rc<dyn Fn(&mut EventContext)>,
) -> Box<dyn Element> {
    let theme = *theme;
    let trailing: Option<Box<dyn Element>> = if !search.is_empty() {
        Some(Box::new(
            Hoverable::new(
                mouse_state(states, "prompt_agent_search_clear"),
                move |state| {
                    let icon_color = if state.is_hovered() {
                        theme.main_text()
                    } else {
                        theme.disabled_text()
                    };
                    Container::new(render_icon(AppIcon::XClose, icon_color, 11.0))
                        .with_padding_left(4.0)
                        .with_padding_right(2.0)
                        .finish()
                },
            )
            .on_click(move |ctx, _, _| clear_search(ctx)),
        ))
    } else {
        None
    };
    crate::shared_input::shared_input(
        &theme,
        search_editor,
        crate::shared_input::SharedInputOpts {
            leading_icon: Some(crate::shared_input::SharedInputIcon {
                icon: AppIcon::Search,
                size: 12.0,
            }),
            trailing,
            width: crate::shared_input::SharedInputWidth::Fill,
            ..Default::default()
        },
    )
}

/// Everything the Coordinate menu needs.
pub(crate) struct TeamMenuProps<'a> {
    pub theme: &'a Theme,
    pub ui: FamilyId,
    pub view_id: EntityId,
    pub states: &'a RefCell<HashMap<String, MouseStateHandle>>,
    pub scroll: &'a ClippedScrollStateHandle,
    pub search_editor: &'a warpui::ViewHandle<crate::workspace::InputEditor>,
    pub search: &'a str,
    /// The agent picked on the screen: it leads.
    pub lead: PromptAgent,
    pub on: bool,
    pub helpers: &'a [PromptAgent],
    pub cost: dragent_host::team::Cost,
    pub installed: &'a HashSet<PromptAgent>,
    pub checking: bool,
}

/// The Coordinate menu, built like the agent menu: a search field, then the
/// switch, the agents the lead may give work to (with their marks), and how
/// to weigh models.
pub(crate) fn render_team_menu(props: TeamMenuProps<'_>) -> Box<dyn Element> {
    use dragent_host::team::Cost;
    let TeamMenuProps {
        theme,
        ui,
        view_id,
        states,
        scroll,
        search_editor,
        search,
        lead,
        on,
        helpers,
        cost,
        installed,
        checking,
    } = props;
    let query = search.trim().to_lowercase();
    let mut col = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(2.0)
        .with_child(menu_row(
            view_id,
            theme,
            ui,
            states,
            "prompt_team_on",
            AppIcon::Layers,
            "Coordinate agents",
            on,
            WorkspaceAction::TogglePromptTeam,
        ));
    // The lead first: it's always among them.
    let mut workers: Vec<PromptAgent> = PromptAgent::ALL
        .into_iter()
        .filter(|candidate| crate::workspace::team_prompt::can_work(*candidate))
        .filter(|candidate| *candidate == lead || installed.contains(candidate))
        .filter(|candidate| query.is_empty() || candidate.label().to_lowercase().contains(&query))
        .collect();
    workers.sort_by_key(|candidate| *candidate != lead);
    col = col.with_child(menu_caption(theme, ui, "AGENTS IT CAN USE"));
    if workers.is_empty() {
        col = col.with_child(menu_caption(
            theme,
            ui,
            if checking {
                "Looking for agents on this computer…"
            } else {
                "No matching agents"
            },
        ));
    }
    let pick: AgentPick = Rc::new(move |event_ctx, agent, _| {
        event_ctx.dispatch_typed_action_for(
            view_id,
            // The lead is always one of them.
            if agent == lead {
                WorkspaceAction::ClosePromptMenus
            } else {
                WorkspaceAction::TogglePromptTeamAgent { agent }
            },
        );
    });
    for candidate in workers {
        let leads = candidate == lead;
        let chosen = leads || helpers.contains(&candidate);
        // A box to tick before each agent; the lead's is always ticked.
        let icon = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(9.0)
            .with_child(team_checkbox(theme, chosen, !leads))
            .with_child(agent_image(candidate, theme, 16.0, 1.0))
            .finish();
        let pick = pick.clone();
        col = col.with_child(picker_agent_row(
            theme,
            ui,
            mouse_state(
                states,
                &format!("prompt_team_agent_{}", candidate.command_key()),
            ),
            icon,
            candidate.label().to_string(),
            None,
            leads.then_some("leads"),
            true,
            false,
            false,
            Rc::new(move |event_ctx| pick(event_ctx, candidate, true)),
        ));
    }
    if query.is_empty() {
        col = col.with_child(menu_caption(theme, ui, "MODELS"));
        for (choice, key, icon, text) in [
            (
                Cost::Cheapest,
                "cheapest",
                AppIcon::Bolt,
                "Cheapest that can do it",
            ),
            (Cost::Balanced, "balanced", AppIcon::Sliders, "Balanced"),
            (Cost::Best, "best", AppIcon::Sparkle, "Strongest"),
        ] {
            col = col.with_child(menu_row(
                view_id,
                theme,
                ui,
                states,
                &format!("prompt_team_cost_{key}"),
                icon,
                text,
                cost == choice,
                WorkspaceAction::SetPromptTeamCost { cost: choice },
            ));
        }
    }
    let clear_search: Rc<dyn Fn(&mut EventContext)> = Rc::new(move |event_ctx| {
        event_ctx.dispatch_typed_action_for(view_id, WorkspaceAction::ClearPromptAgentSearch);
    });
    let contents = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_child(agent_search_field(
            theme,
            states,
            search_editor,
            search,
            clear_search,
        ))
        .with_child(menu_list(theme, scroll, col.finish(), 280.0))
        .finish();
    menu_card(theme, contents, 250.0)
}
