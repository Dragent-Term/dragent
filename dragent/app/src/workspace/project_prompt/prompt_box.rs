use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn prompt_box(
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    editor: &warpui::ViewHandle<crate::workspace::InputEditor>,
    agent: PromptAgent,
    (team_on, team_agents): (bool, &[PromptAgent]),
    lead_model: Option<&str>,
    prompt_effort: Option<&str>,
    prompt_empty: bool,
    busy: bool,
    voice_ui: crate::voice::VoiceUiState,
    voice_spin: usize,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    context_left: Vec<Box<dyn Element>>,
    context_right: Vec<Box<dyn Element>>,
    access: Option<crate::terminal::view::agent_launch_choices::Access>,
) -> Box<dyn Element> {
    let editor_view = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Start)
        .with_child(
            Container::new(
                ConstrainedBox::new(
                    Align::new(render_icon(
                        AppIcon::ChevronRight,
                        theme.ansi_green(),
                        crate::theme::scaled(crate::theme::INPUT_FONT_SIZE),
                    ))
                    .finish(),
                )
                .with_width(crate::theme::scaled(crate::theme::INPUT_FONT_SIZE))
                .with_height(crate::console::input_layout::line_height_with_spacing(
                    crate::theme::scaled(crate::theme::INPUT_FONT_SIZE),
                ))
                .finish(),
            )
            .with_padding_right(4.0)
            .finish(),
        )
        .with_child(Expanded::new(1.0, ChildView::new(editor).finish()).finish())
        .finish();
    let editor_id = editor.id();
    let editor_view = EventHandler::new(
        Container::new(editor_view)
            .with_padding_bottom(20.0)
            .finish(),
    )
    .on_left_mouse_down(move |ctx, _app, position| {
        ctx.dispatch_typed_action_for(
            editor_id,
            crate::workspace::InputEditorAction::ClickAt(position),
        );
        DispatchEventResult::StopPropagation
    })
    // Enter sends; Shift+Enter is the editor's newline.
    .on_keydown(move |ctx, _app, key| {
        if key.key == "enter" && !key.shift && !key.alt {
            if !prompt_empty {
                ctx.dispatch_typed_action_for(id, WorkspaceAction::SubmitPrompt);
            }
            DispatchEventResult::StopPropagation
        } else {
            DispatchEventResult::PropagateToParent
        }
    })
    .finish();

    // The chip names the model (and the effort, when one is picked); the
    // agent itself is the icon, so its name never takes the room.
    let agent_chip = labelled_agent_chip(
        theme,
        mono,
        agent_image(agent, theme, 16.0, 1.0),
        lead_model.unwrap_or("Default").to_string(),
        prompt_effort
            .filter(|level| !level.is_empty())
            .map(crate::workspace::agent_launch_picker::effort_stop_label),
        Some(theme.main_text()),
        mouse_state(states, "prompt_agent_chip"),
        move |event_ctx| {
            event_ctx.dispatch_typed_action_for(
                id,
                WorkspaceAction::OpenPromptMenu {
                    menu: PromptMenu::Agent,
                },
            );
        },
    );
    let agent_chip = SavePosition::new(agent_chip, "prompt_agent_chip").finish();
    // With a team on, the agent chosen here leads it: a crown says so.
    // Drawn on the chip's corner, so it takes no room in the toolbar.
    let agent_chip: Box<dyn Element> = if team_on {
        use warpui::elements::{
            ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
        };
        let crown = Container::new(render_icon(
            AppIcon::Crown,
            crate::workspace::worktree_status::WORKING_AMBER,
            9.0,
        ))
        .with_background_color(theme.surface_1())
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(7.0)))
        .with_padding_left(2.0)
        .with_padding_right(2.0)
        .with_padding_top(1.0)
        .with_padding_bottom(1.0)
        .finish();
        let mut stack = Stack::new().with_child(agent_chip);
        stack.add_positioned_overlay_child(
            crown,
            OffsetPositioning::offset_from_parent(
                warpui::geometry::vector::vec2f(-5.0, -6.0),
                ParentOffsetBounds::Unbounded,
                ParentAnchor::TopLeft,
                ChildAnchor::TopLeft,
            ),
        );
        stack.finish()
    } else {
        agent_chip
    };
    let team_chip = coordination_chip(
        theme,
        mono,
        id,
        team_on,
        busy,
        agent,
        team_agents,
        mouse_state(states, "prompt_team_chip"),
    );

    let submit = Hoverable::new(mouse_state(states, "prompt_submit"), move |state| {
        let ink = theme.solid_button_background();
        let ink_text = theme.solid_button_text();
        let bg = if busy {
            ink
        } else if prompt_empty {
            theme.surface_2()
        } else if state.is_hovered() {
            theme.solid_button_hover()
        } else {
            ink
        };
        let glyph = if busy {
            // Match the terminal agent's filled square, keeping the idle
            // button's dimensions so the controls don't move on submission.
            ConstrainedBox::new(
                Align::new(
                    ConstrainedBox::new(
                        Container::new(warpui::elements::Empty::new().finish())
                            .with_background_color(ink_text)
                            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(2.0)))
                            .finish(),
                    )
                    .with_width(12.0)
                    .with_height(12.0)
                    .finish(),
                )
                .finish(),
            )
            .with_width(16.0)
            .with_height(16.0)
            .finish()
        } else if team_on {
            // A team starts rather than sends: say so on the button.
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(
                    Text::new(
                        "Start team",
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::body(),
                    )
                    .with_color(ink_text)
                    .with_style(Properties::default().weight(Weight::Semibold))
                    .finish(),
                )
                .with_child(render_icon(AppIcon::ArrowUp, ink_text, 13.0))
                .finish()
        } else {
            render_icon(
                AppIcon::ArrowUp,
                if prompt_empty && !busy {
                    theme.sub_text()
                } else {
                    ink_text
                },
                15.0,
            )
        };
        if team_on && !busy {
            Container::new(glyph)
                .with_background_color(bg)
                .with_corner_radius(CornerRadius::with_all(Radius::Pixels(16.0)))
                .with_padding_left(10.0)
                .with_padding_right(10.0)
                .with_padding_top(7.0)
                .with_padding_bottom(7.0)
                .finish()
        } else {
            ConstrainedBox::new(
                Container::new(Align::new(glyph).finish())
                    .with_background_color(bg)
                    .with_corner_radius(CornerRadius::with_all(Radius::Percentage(50.0)))
                    .finish(),
            )
            .with_width(32.0)
            .with_height(32.0)
            .finish()
        }
    })
    .with_cursor(if prompt_empty || busy {
        Cursor::Arrow
    } else {
        Cursor::PointingHand
    })
    .on_click(move |event_ctx, _app, _pos| {
        if !prompt_empty && !busy {
            event_ctx.dispatch_typed_action_for(id, WorkspaceAction::SubmitPrompt);
        }
    })
    .finish();

    let submit = SavePosition::new(submit, "prompt_submit").finish();

    let upload = Hoverable::new(mouse_state(states, "prompt_upload"), move |state| {
        Container::new(render_icon(
            AppIcon::Plus,
            if state.is_hovered() {
                theme.main_text()
            } else {
                theme.sub_text()
            },
            15.0,
        ))
        .with_padding_left(5.0)
        .with_padding_right(5.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            warpui::color::ColorU::transparent_black()
        })
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            id,
            WorkspaceAction::OpenPromptMenu {
                menu: PromptMenu::Add,
            },
        );
    })
    .finish();
    let upload = SavePosition::new(upload, "prompt_add").finish();

    let microphone = if crate::voice::supported() {
        Some(
            Hoverable::new(mouse_state(states, "prompt_microphone"), move |state| {
                let color = match voice_ui {
                    crate::voice::VoiceUiState::Idle => {
                        if state.is_hovered() {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        }
                    }
                    crate::voice::VoiceUiState::Connecting => theme.accent,
                    crate::voice::VoiceUiState::Recording => theme.ui_red(),
                };
                let icon = if voice_ui == crate::voice::VoiceUiState::Connecting {
                    crate::icons::render_spinner(voice_spin, color, 15.0)
                } else {
                    render_icon(AppIcon::Microphone, color, 15.0)
                };
                Container::new(icon)
                    .with_padding_left(5.0)
                    .with_padding_right(5.0)
                    .with_padding_top(4.0)
                    .with_padding_bottom(4.0)
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(4.0)))
                    .with_background_color(if state.is_hovered() {
                        theme.surface_2()
                    } else {
                        warpui::color::ColorU::transparent_black()
                    })
                    .finish()
            })
            .with_cursor(Cursor::PointingHand)
            .on_click(move |event_ctx, _app, _pos| {
                event_ctx.dispatch_typed_action_for(id, WorkspaceAction::TogglePromptVoiceInput);
            })
            .finish(),
        )
    } else {
        None
    };

    // Reserve the trailing actions before laying out selectors. Long names
    // ellipsize within a chip, and the chips wrap inside the remaining width.
    let access_label = access
        .map(|level| level.label().to_string())
        .unwrap_or_else(|| "Full access".to_string());
    let access_chip = Hoverable::new(mouse_state(states, "prompt_access_chip"), move |state| {
        let fg = if access.is_none() {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(render_icon(AppIcon::Lock, fg, 12.0))
                .with_child(
                    Text::new(
                        access_label.clone(),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::small(),
                    )
                    .with_color(fg)
                    .with_style(Properties::default().weight(Weight::Medium))
                    .finish(),
                )
                .with_child(render_icon(
                    AppIcon::ChevronDown,
                    theme.disabled_text(),
                    11.0,
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            ColorU::transparent_black()
        })
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(
            id,
            WorkspaceAction::OpenPromptMenu {
                menu: PromptMenu::Access,
            },
        );
    })
    .finish();
    let access_chip = SavePosition::new(access_chip, "prompt_access_chip").finish();

    let selectors = Wrap::row()
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(6.0)
        .with_run_spacing(6.0)
        .with_child(upload)
        .with_child(access_chip)
        .with_child(team_chip);
    let mut footer = Flex::row()
        .with_cross_axis_alignment(CrossAxisAlignment::End)
        .with_main_axis_size(MainAxisSize::Max)
        .with_spacing(6.0)
        .with_child(Expanded::new(1.0, selectors.finish()).finish())
        .with_child(agent_chip);
    if let Some(microphone) = microphone {
        footer = footer.with_child(microphone);
    }
    let footer = footer.with_child(submit).finish();

    let context_row = {
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_main_axis_size(MainAxisSize::Max)
            .with_spacing(4.0);
        for chip in context_left {
            row = row.with_child(chip);
        }
        row = row.with_child(Expanded::new(1.0, Empty::new().finish()).finish());
        for chip in context_right {
            row = row.with_child(chip);
        }
        Container::new(row.finish())
            .with_border(Border::bottom(1.0).with_border_color(theme.outline()))
            .with_padding_bottom(8.0)
            .with_margin_bottom(2.0)
            .finish()
    };
    let mut content = Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(8.0)
        .with_child(context_row)
        .with_child(editor_view)
        .with_child(footer);
    if busy {
        content = content.with_child(
            Text::new(
                if team_on {
                    "Starting the lead…"
                } else {
                    "Creating workspace…"
                }
                .to_string(),
                crate::fonts::ui_role(mono),
                crate::theme::type_scale::caption(),
            )
            .with_color(theme.sub_text())
            .finish(),
        );
    }
    let content = content.finish();

    let content = Container::new(content)
        .with_background_color(theme.composer_background())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(20.0)))
        .with_padding_left(14.0)
        .with_padding_right(14.0)
        .with_padding_top(12.0)
        .with_padding_bottom(10.0)
        .finish();
    // While the work starts, with a team or not, a light laps the box's edge.
    let content: Box<dyn Element> = if busy {
        Box::new(crate::workspace::workspace_activity::EdgeLap::new(
            content,
            theme.accent,
            12.0,
        ))
    } else {
        content
    };
    let boxed = crate::workspace::composer_input::file_drop_target(content, id, |paths| {
        WorkspaceAction::AttachPromptFiles { paths }
    });
    if !team_on || busy {
        return boxed;
    }
    // One line under the box on what a team does with the request.
    // Counted as the team chip counts: the lead and each other agent once.
    let mut others: Vec<PromptAgent> = Vec::new();
    for helper in team_agents
        .iter()
        .copied()
        .filter(|h| *h != agent && crate::workspace::team_prompt::can_work(*h))
    {
        if !others.contains(&helper) {
            others.push(helper);
        }
    }
    let workers = others.len() + 1;
    let line = format!(
        "{} leads and splits the work across {} agent{}. You're asked only when it needs you.",
        agent.label(),
        workers,
        if workers == 1 { "" } else { "s" },
    );
    Flex::column()
        .with_cross_axis_alignment(CrossAxisAlignment::Stretch)
        .with_spacing(12.0)
        .with_child(boxed)
        .with_child(
            Align::new(
                Text::new(
                    line,
                    crate::fonts::ui_role(mono),
                    crate::theme::type_scale::small(),
                )
                .with_color(theme.disabled_text())
                .finish(),
            )
            .finish(),
        )
        .finish()
}

/// A compact coordination control: only helper artwork, with a bounded stack.
pub(super) fn coordination_chip(
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    on: bool,
    busy: bool,
    lead: PromptAgent,
    helpers: &[PromptAgent],
    mouse: MouseStateHandle,
) -> Box<dyn Element> {
    let mut agents = Vec::new();
    for agent in helpers
        .iter()
        .copied()
        .filter(|agent| *agent != lead && crate::workspace::team_prompt::can_work(*agent))
    {
        if !agents.contains(&agent) {
            agents.push(agent);
        }
    }
    let chip = Hoverable::new(mouse, move |state| {
        let color = if on {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        let mut row = Flex::row()
            .with_cross_axis_alignment(CrossAxisAlignment::Center)
            .with_spacing(6.0)
            .with_child(render_icon(AppIcon::Layers, color, 14.0))
            .with_child(
                Text::new(
                    // On, it counts the team (the lead too); off, it offers one.
                    if on && !agents.is_empty() {
                        format!("{} agents", agents.len() + 1)
                    } else {
                        "Coordinate".to_string()
                    },
                    mono,
                    crate::theme::type_scale::small(),
                )
                .with_color(color)
                .finish(),
            );
        if on && !agents.is_empty() {
            use warpui::elements::{
                ChildAnchor, OffsetPositioning, ParentAnchor, ParentOffsetBounds, Stack,
            };
            let shown = agents.len().min(4);
            let mut stack = Stack::new();
            for (index, agent) in agents.iter().take(shown).enumerate() {
                let icon = Container::new(agent_image(*agent, theme, 16.0, 1.0))
                    .with_padding_left(3.0)
                    .with_padding_right(3.0)
                    .with_padding_top(3.0)
                    .with_padding_bottom(3.0)
                    .with_background_color(theme.surface_2())
                    .with_corner_radius(CornerRadius::with_all(Radius::Pixels(11.0)))
                    .finish();
                // While the team starts, each face glows in turn.
                let icon: Box<dyn Element> = if busy {
                    Box::new(crate::workspace::workspace_activity::FacePulse::new(
                        icon,
                        index,
                        shown,
                        theme.accent,
                    ))
                } else {
                    icon
                };
                stack = stack.with_positioned_overlay_child(
                    icon,
                    OffsetPositioning::offset_from_parent(
                        warpui::geometry::vector::vec2f(index as f32 * 14.0, 0.0),
                        ParentOffsetBounds::Unbounded,
                        ParentAnchor::TopLeft,
                        ChildAnchor::TopLeft,
                    ),
                );
            }
            row = row.with_child(
                ConstrainedBox::new(stack.finish())
                    .with_width(22.0 + (shown - 1) as f32 * 14.0)
                    .with_height(22.0)
                    .finish(),
            );
            if agents.len() > shown {
                row = row.with_child(
                    Text::new(
                        format!("+{}", agents.len() - shown),
                        crate::fonts::ui_role(mono),
                        crate::theme::type_scale::caption(),
                    )
                    .with_color(color)
                    .finish(),
                );
            }
        }
        // On, the faces say it opens; the arrow would only cost room.
        let row = if on && !agents.is_empty() {
            row
        } else {
            row.with_child(render_icon(AppIcon::ChevronDown, theme.sub_text(), 12.0))
        };
        Container::new(row.finish())
            .with_background_color(if on || state.is_hovered() {
                warpui::color::ColorU::new(
                    theme.accent.r,
                    theme.accent.g,
                    theme.accent.b,
                    if on { 34 } else { 20 },
                )
            } else {
                warpui::color::ColorU::transparent_black()
            })
            .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
            .with_padding_left(8.0)
            .with_padding_right(7.0)
            .with_padding_top(3.0)
            .with_padding_bottom(3.0)
            .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |ctx, _, _| {
        ctx.dispatch_typed_action_for(
            id,
            WorkspaceAction::OpenPromptMenu {
                menu: PromptMenu::Team,
            },
        );
    })
    .finish();
    SavePosition::new(chip, "prompt_team_chip").finish()
}

/// Whether the request goes to a team, and who's on it.
pub(super) fn selector_chip(
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    on: bool,
    label: &str,
    mouse: MouseStateHandle,
    menu: PromptMenu,
    agent: PromptAgent,
) -> Box<dyn Element> {
    let label = label.to_string();
    let chip = Hoverable::new(mouse, move |state| {
        let color = if on {
            theme.accent
        } else if state.is_hovered() {
            theme.main_text()
        } else {
            theme.sub_text()
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(6.0)
                .with_child(agent_image(agent, theme, 14.0, 1.0))
                .with_child(
                    Shrinkable::new(
                        1.0,
                        Text::new(
                            label.clone(),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::small(),
                        )
                        .with_color(color)
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                    )
                    .finish(),
                )
                .with_child(render_icon(AppIcon::ChevronDown, theme.sub_text(), 12.0))
                .finish(),
        )
        .with_background_color(if on || state.is_hovered() {
            warpui::color::ColorU::new(
                theme.accent.r,
                theme.accent.g,
                theme.accent.b,
                if on { 34 } else { 20 },
            )
        } else {
            warpui::color::ColorU::transparent_black()
        })
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_padding_left(8.0)
        .with_padding_right(7.0)
        .with_padding_top(3.0)
        .with_padding_bottom(3.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(id, WorkspaceAction::OpenPromptMenu { menu });
    })
    .finish();
    SavePosition::new(
        ConstrainedBox::new(chip).with_width(180.0).finish(),
        if menu == PromptMenu::Team {
            "prompt_team_chip"
        } else {
            "prompt_lead_model"
        },
    )
    .finish()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn attachment_strip(
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    attachment_names: &[String],
    attachment_images: &[Option<PathBuf>],
    linked_items: &[PromptLink],
    task: Option<&(String, String)>,
    scroll: &ClippedScrollStateHandle,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
) -> Box<dyn Element> {
    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Min)
        .with_cross_axis_alignment(CrossAxisAlignment::Center)
        .with_spacing(8.0);
    if let Some((key, title)) = task {
        row = row.with_child(attachment_chip(
            theme,
            mono,
            id,
            states,
            "prompt_task",
            AppIcon::TaskList,
            None,
            &format!("{key}  {title}"),
            WorkspaceAction::ClearPromptTask,
        ));
    }
    for (index, name) in attachment_names.iter().enumerate() {
        row = row.with_child(attachment_chip(
            theme,
            mono,
            id,
            states,
            &format!("prompt_attachment_{index}"),
            AppIcon::File,
            attachment_images.get(index).and_then(Option::as_ref),
            name,
            WorkspaceAction::RemovePromptAttachment { index },
        ));
    }
    for (index, link) in linked_items.iter().enumerate() {
        let icon = link_icon(link.kind);
        row = row.with_child(attachment_chip(
            theme,
            mono,
            id,
            states,
            &format!("prompt_link_{index}"),
            icon,
            None,
            &format!("{}  {}", link.identifier, link.title),
            WorkspaceAction::RemovePromptLink { index },
        ));
    }
    let clear = warpui::color::ColorU::transparent_black();
    let scroller = ClippedScrollable::horizontal(
        scroll.clone(),
        row.finish(),
        ScrollbarWidth::None,
        clear.into(),
        clear.into(),
        clear.into(),
    )
    .with_padding_start(0.0)
    .with_padding_end(0.0)
    .finish();
    Container::new(scroller)
        .with_background_color(theme.surface_1())
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(10.0)))
        .with_padding_left(10.0)
        .with_padding_right(10.0)
        .with_padding_top(7.0)
        .with_padding_bottom(7.0)
        .finish()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn attachment_chip(
    theme: &Theme,
    mono: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    icon: AppIcon,
    image_path: Option<&PathBuf>,
    label: &str,
    action: WorkspaceAction,
) -> Box<dyn Element> {
    let label = label.to_string();
    let image_path = image_path.map(|path| path.to_string_lossy().into_owned());
    Hoverable::new(mouse_state(states, key), move |state| {
        let leading: Box<dyn Element> = if let Some(path) = &image_path {
            ConstrainedBox::new(
                Image::new(
                    AssetSource::LocalFile { path: path.clone() },
                    CacheOption::Original,
                )
                .contain()
                .finish(),
            )
            .with_width(28.0)
            .with_height(28.0)
            .finish()
        } else {
            render_icon(icon, theme.sub_text(), 12.0)
        };
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(leading)
                .with_child(
                    ConstrainedBox::new(
                        Text::new(
                            label.clone(),
                            crate::fonts::ui_role(mono),
                            crate::theme::type_scale::small(),
                        )
                        .with_color(theme.main_text())
                        .soft_wrap(false)
                        .with_clip(ClipConfig::ellipsis())
                        .finish(),
                    )
                    .with_max_width(220.0)
                    .finish(),
                )
                .with_child(render_icon(AppIcon::XClose, theme.sub_text(), 11.0))
                .finish(),
        )
        .with_background_color(if state.is_hovered() {
            theme.surface_3()
        } else {
            theme.surface_2()
        })
        .with_border(Border::all(1.0).with_border_color(theme.outline()))
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(8.0)))
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(4.0)
        .with_padding_bottom(4.0)
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(id, action.clone());
    })
    .finish()
}

#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub(super) fn context_chip(
    theme: &Theme,
    ui: FamilyId,
    id: EntityId,
    states: &RefCell<HashMap<String, MouseStateHandle>>,
    key: &str,
    icon: AppIcon,
    label: &str,
    menu: PromptMenu,
) -> Box<dyn Element> {
    let label_owned = label.to_string();
    let key_owned = key.to_string();
    let trigger = Hoverable::new(mouse_state(states, key_owned.clone()), move |state| {
        Container::new(
            Flex::row()
                .with_cross_axis_alignment(CrossAxisAlignment::Center)
                .with_spacing(5.0)
                .with_child(render_icon(icon, theme.sub_text(), 12.0))
                .with_child(
                    Text::new(label_owned.clone(), ui, crate::theme::type_scale::small())
                        .with_color(if state.is_hovered() {
                            theme.main_text()
                        } else {
                            theme.sub_text()
                        })
                        .finish(),
                )
                .with_child(render_icon(
                    AppIcon::ChevronDown,
                    theme.disabled_text(),
                    11.0,
                ))
                .finish(),
        )
        .with_padding_left(8.0)
        .with_padding_right(8.0)
        .with_padding_top(6.0)
        .with_padding_bottom(6.0)
        .with_corner_radius(CornerRadius::with_all(Radius::Pixels(6.0)))
        .with_background_color(if state.is_hovered() {
            theme.surface_2()
        } else {
            warpui::color::ColorU::transparent_black()
        })
        .finish()
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(id, WorkspaceAction::OpenPromptMenu { menu });
    })
    .finish();
    SavePosition::new(trigger, &key_owned).finish()
}
