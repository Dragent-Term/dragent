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
    let editor_id = editor.id();
    let editor_view = EventHandler::new(prompt_field(theme, editor))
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
        lead_model.map_or_else(|| agent.label().to_string(), |m| m.to_string()),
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

    let submit = prompt_submit(
        theme,
        mono,
        if busy {
            Submit::Busy
        } else if prompt_empty {
            Submit::Empty
        } else {
            Submit::Ready
        },
        team_on,
        mouse_state(states, "prompt_submit"),
        (!prompt_empty && !busy).then(|| -> Box<dyn Fn(&mut EventContext)> {
            Box::new(move |event_ctx| {
                event_ctx.dispatch_typed_action_for(id, WorkspaceAction::SubmitPrompt)
            })
        }),
    );
    let submit = SavePosition::new(submit, "prompt_submit").finish();

    let upload = prompt_plus(theme, mouse_state(states, "prompt_upload"), move |event_ctx| {
        event_ctx.dispatch_typed_action_for(
            id,
            WorkspaceAction::OpenPromptMenu {
                menu: PromptMenu::Add,
            },
        );
    });
    let upload = SavePosition::new(upload, "prompt_add").finish();

    let microphone = crate::voice::supported().then(|| {
        prompt_microphone(
            theme,
            voice_ui,
            voice_spin,
            mouse_state(states, "prompt_microphone"),
            move |event_ctx| {
                event_ctx.dispatch_typed_action_for(id, WorkspaceAction::TogglePromptVoiceInput)
            },
        )
    });

    // Reserve the trailing actions before laying out selectors. Long names
    // ellipsize within a chip, and the chips wrap inside the remaining width.
    let access_label = access
        .map(|level| level.label().to_string())
        .unwrap_or_else(|| crate::i18n::translate("workspace.share_sheet.full-access", "Full access").to_string());
    let access_chip = prompt_access_chip(
        theme,
        mono,
        access_label,
        access.is_none(),
        mouse_state(states, "prompt_access_chip"),
        move |event_ctx| {
            event_ctx.dispatch_typed_action_for(
                id,
                WorkspaceAction::OpenPromptMenu {
                    menu: PromptMenu::Access,
                },
            );
        },
    );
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

    let context_row = prompt_context_row(theme, context_left, context_right);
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
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.starting-the-lead", "Starting the lead…"))
                } else {
                    crate::i18n::intern_label(crate::i18n::translate("workspace.project_prompt.creating-workspace", "Creating workspace…"))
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

    let content = prompt_card(theme, content);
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
    let content = crate::voice::place(id, content);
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
    let line = if workers == 1 {
        crate::i18n::translate_fmt("workspace.project_prompt.leads-work-one", "{agent} leads and splits the work across {count} agent. You're asked only when it needs you.", &[("agent", agent.label()), ("count", &workers.to_string())])
    } else {
        crate::i18n::translate_fmt("workspace.project_prompt.leads-work-other", "{agent} leads and splits the work across {count} agents. You're asked only when it needs you.", &[("agent", agent.label()), ("count", &workers.to_string())])
    };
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
                        crate::i18n::translate_fmt("workspace.project_prompt.agents-count", "{count} agents", &[("count", &(agents.len() + 1).to_string())])
                    } else {
                        crate::i18n::translate("workspace.project_prompt.coordinate", "Coordinate")
                    },
                    crate::fonts::ui_role(mono),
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
    let theme = *theme;
    let trigger = Hoverable::new(mouse_state(states, key_owned.clone()), move |state| {
        prompt_context_label(&theme, ui, icon, &label_owned, true, state.is_hovered())
    })
    .with_cursor(Cursor::PointingHand)
    .on_click(move |event_ctx, _app, _pos| {
        event_ctx.dispatch_typed_action_for(id, WorkspaceAction::OpenPromptMenu { menu });
    })
    .finish();
    SavePosition::new(trigger, &key_owned).finish()
}
